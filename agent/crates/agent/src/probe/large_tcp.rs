use std::{io, net::SocketAddrV4, time::Duration};

use tokio::time::{timeout_at, Instant};

use super::AgentError;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(super) use linux::run;

const HEADER_LEN: usize = 20;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const ACK: u8 = 0x10;
const TIMEOUT: Duration = Duration::from_secs(2);
const TIMEOUT_ERROR: &str = "大包 TCPing 超时";

struct Exchange {
    local: SocketAddrV4,
    remote: SocketAddrV4,
    sequence: u32,
    size: u16,
}

impl Exchange {
    fn syn(&self) -> Vec<u8> {
        let mut packet = vec![0; usize::from(self.size)];
        packet[0] = 0x45;
        packet[2..4].copy_from_slice(&self.size.to_be_bytes());
        packet[6] = 0x40; // 禁止分片
        packet[8] = 64;
        packet[9] = 6;
        packet[12..16].copy_from_slice(&self.local.ip().octets());
        packet[16..20].copy_from_slice(&self.remote.ip().octets());
        let ip_checksum = checksum(&[&packet[..HEADER_LEN]]);
        packet[10..12].copy_from_slice(&ip_checksum.to_be_bytes());

        let tcp = &mut packet[HEADER_LEN..];
        tcp[..2].copy_from_slice(&self.local.port().to_be_bytes());
        tcp[2..4].copy_from_slice(&self.remote.port().to_be_bytes());
        tcp[4..8].copy_from_slice(&self.sequence.to_be_bytes());
        tcp[12] = 0x50;
        tcp[13] = SYN;
        tcp[14..16].copy_from_slice(&u16::MAX.to_be_bytes());
        let tcp_len = (self.size - HEADER_LEN as u16).to_be_bytes();
        let tcp_checksum = checksum(&[
            &self.local.ip().octets(),
            &self.remote.ip().octets(),
            &[0, 6, tcp_len[0], tcp_len[1]],
            tcp,
        ]);
        tcp[16..18].copy_from_slice(&tcp_checksum.to_be_bytes());
        packet
    }

    async fn response(
        &self,
        sent: Instant,
        mut receive: impl AsyncReceive,
    ) -> Result<Duration, AgentError> {
        let deadline = sent + TIMEOUT;
        timeout_at(deadline, async {
            let mut captured_syn = None;
            let mut syn_ack = None;
            loop {
                let frame = receive.frame().await?;
                match self.classify(&frame) {
                    Some(Event::Sent) => {
                        captured_syn.get_or_insert(frame.timestamp);
                    }
                    Some(Event::SynAck) => {
                        syn_ack.get_or_insert(frame.timestamp);
                    }
                    Some(Event::Reset) => return Err("大包 TCPing 收到 RST".into()),
                    Some(Event::WrongLength) => return Err("大包 TCPing 发出报文长度不符".into()),
                    None => {}
                }
                if let (Some(sent), Some(received)) = (captured_syn, syn_ack) {
                    let delay = received.checked_sub(sent).ok_or("内核报文时间戳逆序")?;
                    if delay >= TIMEOUT {
                        return Err(TIMEOUT_ERROR.into());
                    }
                    return Ok(delay);
                }
            }
        })
        .await
        .map_err(|_| TIMEOUT_ERROR)?
    }

    fn classify(&self, frame: &Frame) -> Option<Event> {
        let bytes = &frame.header;
        let ip_len = usize::from(bytes[0] & 0x0f) * 4;
        if bytes[0] >> 4 != 4
            || ip_len < HEADER_LEN
            || bytes[9] != 6
            || word(&bytes[6..]) & 0x3fff != 0
            || frame.len < ip_len + HEADER_LEN
        {
            return None;
        }
        let tcp = &bytes[ip_len..];
        let tcp_len = usize::from(tcp[12] >> 4) * 4;
        if tcp_len < HEADER_LEN || frame.len < ip_len + tcp_len {
            return None;
        }
        let (source, destination) = if frame.outgoing {
            (self.local, self.remote)
        } else {
            (self.remote, self.local)
        };
        if bytes[12..16] != source.ip().octets()
            || bytes[16..20] != destination.ip().octets()
            || word(tcp) != source.port()
            || word(&tcp[2..]) != destination.port()
        {
            return None;
        }

        let flags = tcp[13];
        let ip_total = word(&bytes[2..]);
        if frame.outgoing {
            if flags != SYN || tcp[4..8] != self.sequence.to_be_bytes() {
                return None;
            }
            return Some(
                if self.size == ip_total && usize::from(ip_total) == frame.len {
                    Event::Sent
                } else {
                    Event::WrongLength
                },
            );
        }

        let ip_total = usize::from(ip_total);
        if ip_total < ip_len + tcp_len || ip_total > frame.len || flags & ACK == 0 {
            return None;
        }
        // 对端可以仅确认 SYN，也可以同时确认 SYN 携带的数据。
        let ack = u32::from_be_bytes(tcp[8..12].try_into().expect("TCP 确认序号占四字节"));
        let syn_ack = self.sequence.wrapping_add(1);
        let data_ack = syn_ack.wrapping_add(u32::from(self.size) - 40);
        if ack != syn_ack && ack != data_ack {
            return None;
        }
        match flags & 0x3f {
            RST_ACK => Some(Event::Reset),
            SYN_ACK => Some(Event::SynAck),
            _ => None,
        }
    }
}

const RST_ACK: u8 = RST | ACK;
const SYN_ACK: u8 = SYN | ACK;

// IPv4 与 TCP 头各最长 60 字节，抓包同时保留内核报告的原始长度。
struct Frame {
    header: [u8; 120],
    len: usize,
    outgoing: bool,
    timestamp: Duration,
}

trait AsyncReceive {
    async fn frame(&mut self) -> io::Result<Frame>;
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Sent,
    SynAck,
    Reset,
    WrongLength,
}

fn word(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

// IPv4 头与 TCP 伪首部均为偶数长度，只有末尾的数据可能需要补零。
fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum = 0u32;
    for part in parts {
        for chunk in part.chunks(2) {
            sum += u32::from(u16::from_be_bytes([
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
            ]));
        }
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn permission_error(error: io::Error) -> AgentError {
    if error.kind() == io::ErrorKind::PermissionDenied {
        format!("大包 TCPing 权限不足（需要 CAP_NET_RAW）：{error}").into()
    } else {
        error.into()
    }
}

#[cfg(test)]
mod tests;
