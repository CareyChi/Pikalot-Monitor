use std::net::SocketAddr;

use uuid::Uuid;

use super::{payload, same_source, COUNT, PAYLOAD_LEN};

const HEADER_LEN: usize = 8;
pub(super) const PACKET_LEN: usize = HEADER_LEN + PAYLOAD_LEN;

pub(super) fn request(ipv4: bool, token: Uuid, sequence: usize) -> [u8; PACKET_LEN] {
    let mut packet = [0; PACKET_LEN];
    packet[0] = if ipv4 { 8 } else { 128 };
    packet[4..6].copy_from_slice(&token.as_bytes()[..2]);
    packet[6..8].copy_from_slice(&(sequence as u16).to_be_bytes());
    packet[8..].copy_from_slice(&payload(token, sequence));
    // Linux 为 ICMPv6 原始套接字计算含伪首部的校验和。
    if ipv4 {
        let sum = checksum(&packet);
        packet[2..4].copy_from_slice(&sum.to_be_bytes());
    }
    packet
}

fn checksum(packet: &[u8; PACKET_LEN]) -> u16 {
    let sum = packet
        .as_chunks::<2>()
        .0
        .iter()
        .fold(0u32, |sum, word| sum + u32::from(u16::from_be_bytes(*word)));
    let folded = (sum & 0xffff) + (sum >> 16);
    !((folded & 0xffff) + (folded >> 16)) as u16
}

pub(super) fn matching_reply(
    address: SocketAddr,
    source: SocketAddr,
    token: Uuid,
    packet: &[u8],
) -> Option<usize> {
    if !same_source(address, source) {
        return None;
    }
    let (echo_type, packet) = if address.is_ipv4() {
        let header_len = usize::from(packet.first()? & 0x0f) * 4;
        if header_len < 20 {
            return None;
        }
        (0, packet.get(header_len..)?)
    } else {
        (129, packet)
    };
    let packet: &[u8; PACKET_LEN] = packet.try_into().ok()?;
    let sequence = usize::from(u16::from_be_bytes([packet[6], packet[7]]));
    if packet[0] != echo_type
        || packet[1] != 0
        || packet[4..6] != token.as_bytes()[..2]
        || sequence >= COUNT
        || packet[8..] != payload(token, sequence)
        || (address.is_ipv4() && checksum(packet) != 0)
    {
        return None;
    }
    Some(sequence)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_echo_requests_with_network_order_and_ipv4_checksum() {
        let token = Uuid::from_bytes([0x12; 16]);
        let v4 = request(true, token, 3);
        assert_eq!(&v4[..8], &[8, 0, 85, 87, 18, 18, 0, 3]);
        assert_eq!(checksum(&v4), 0);
        let v6 = request(false, token, 3);
        assert_eq!(&v6[..8], &[128, 0, 0, 0, 18, 18, 0, 3]);
        assert_eq!(&v6[8..], &v4[8..]);
    }

    #[test]
    fn filters_ipv4_options_wrong_source_and_corruption() {
        let target = "192.0.2.1:0".parse().unwrap();
        let token = Uuid::from_bytes([7; 16]);
        let mut echo = request(true, token, 2);
        echo[..4].fill(0);
        let sum = checksum(&echo);
        echo[2..4].copy_from_slice(&sum.to_be_bytes());
        let mut packet = [0; 24 + PACKET_LEN];
        packet[0] = 0x46;
        packet[24..].copy_from_slice(&echo);
        assert_eq!(matching_reply(target, target, token, &packet), Some(2));
        let other = "192.0.2.2:0".parse().unwrap();
        assert_eq!(matching_reply(target, other, token, &packet), None);
        packet[26] ^= 1;
        assert_eq!(matching_reply(target, target, token, &packet), None);
        assert_eq!(matching_reply(target, target, token, &packet[..24]), None);
    }

    #[test]
    fn filters_ipv6_requests_and_other_tasks_even_with_same_identifier() {
        let target = "[2001:db8::1]:0".parse().unwrap();
        let token = Uuid::from_bytes([7; 16]);
        let mut packet = request(false, token, 4);
        assert_eq!(matching_reply(target, target, token, &packet), None);
        packet[0] = 129;
        assert_eq!(matching_reply(target, target, token, &packet), Some(4));
        let mut other = *token.as_bytes();
        other[15] ^= 1;
        assert_eq!(
            matching_reply(target, target, Uuid::from_bytes(other), &packet),
            None
        );
        packet[4] ^= 1;
        assert_eq!(matching_reply(target, target, token, &packet), None);
        packet[4] ^= 1;
        packet[7] = 3;
        assert_eq!(matching_reply(target, target, token, &packet), None);
    }
}
