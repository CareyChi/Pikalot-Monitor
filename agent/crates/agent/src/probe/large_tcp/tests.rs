use std::future::pending;

use super::*;

fn exchange(size: u16) -> Exchange {
    Exchange {
        local: "192.0.2.1:34567".parse().unwrap(),
        remote: "198.51.100.2:443".parse().unwrap(),
        sequence: u32::MAX,
        size,
    }
}

fn frame(bytes: &[u8], outgoing: bool) -> Frame {
    let mut header = [0; 120];
    let captured = bytes.len().min(header.len());
    header[..captured].copy_from_slice(&bytes[..captured]);
    Frame {
        header,
        len: bytes.len(),
        outgoing,
        timestamp: Duration::ZERO,
    }
}

fn reply(probe: &Exchange, flags: u8, ack: u32) -> Frame {
    let reverse = Exchange {
        local: probe.remote,
        remote: probe.local,
        sequence: 25,
        size: 40,
    };
    let mut bytes = reverse.syn();
    bytes[28..32].copy_from_slice(&ack.to_be_bytes());
    bytes[33] = flags;
    frame(&bytes, false)
}

#[test]
fn syn_has_fixed_headers_exact_ip_length_and_valid_checksums() {
    assert_eq!(
        checksum(&[&[0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7]]),
        0x220d
    );
    assert_eq!(checksum(&[&[0x12, 0x34, 0x56]]), 0x97cb);
    for size in 40..=1400 {
        let probe = exchange(size);
        let packet = probe.syn();
        assert_eq!(packet.len(), usize::from(size));
        assert_eq!(word(&packet[2..4]), size);
        assert_eq!(
            (packet[0], packet[9], packet[32], packet[33]),
            (0x45, 6, 0x50, SYN)
        );
        assert_eq!(&packet[12..20], &[192, 0, 2, 1, 198, 51, 100, 2]);
        assert_eq!(word(&packet[20..]), 34567);
        assert_eq!(word(&packet[22..]), 443);
        assert!(packet[40..].iter().all(|byte| *byte == 0));
        assert_eq!(checksum(&[&packet[..20]]), 0);
        let [high, low] = (size - 20).to_be_bytes();
        assert_eq!(
            checksum(&[&packet[12..20], &[0, 6, high, low], &packet[20..]]),
            0
        );
        assert_eq!(probe.classify(&frame(&packet, true)), Some(Event::Sent));
    }
}

#[test]
fn filters_direction_addresses_ports_sequence_and_packet_headers() {
    let probe = exchange(1200);
    let syn = probe.syn();
    assert_eq!(probe.classify(&frame(&syn, false)), None);
    let mut wrong_seq = frame(&syn, true);
    wrong_seq.header[24] ^= 1;
    assert_eq!(probe.classify(&wrong_seq), None);
    for offset in [0, 9, 12, 16, 20, 22, 28, 32] {
        let mut invalid = reply(&probe, SYN_ACK, 0);
        invalid.header[offset] ^= 0x40;
        assert_eq!(probe.classify(&invalid), None, "字段偏移 {offset}");
    }
    assert_eq!(probe.classify(&reply(&probe, SYN, 0)), None);
    assert_eq!(probe.classify(&reply(&probe, ACK, 0)), None);
    assert_eq!(probe.classify(&reply(&probe, SYN_ACK, 1)), None);
    assert_eq!(probe.classify(&reply(&probe, RST_ACK, 1)), None);
    assert_eq!(
        probe.classify(&reply(&probe, SYN_ACK, 0)),
        Some(Event::SynAck)
    );
    assert_eq!(
        probe.classify(&reply(&probe, SYN_ACK, 1160)),
        Some(Event::SynAck)
    );
    assert_eq!(
        probe.classify(&reply(&probe, RST_ACK, 0)),
        Some(Event::Reset)
    );
    assert_eq!(
        probe.classify(&frame(&syn[..1199], true)),
        Some(Event::WrongLength)
    );
}

struct Frames(std::vec::IntoIter<Frame>);

impl AsyncReceive for Frames {
    async fn frame(&mut self) -> io::Result<Frame> {
        match self.0.next() {
            Some(frame) => Ok(frame),
            None => pending().await,
        }
    }
}

#[tokio::test(start_paused = true)]
async fn outcome_requires_capture_and_reply_and_reports_error_causes() {
    let probe = exchange(1200);
    let syn = probe.syn();
    let sent = || frame(&syn, true);
    let syn_ack = || reply(&probe, SYN_ACK, 0);
    let run = |frames: Vec<Frame>| probe.response(Instant::now(), Frames(frames.into_iter()));

    let mut outbound = sent();
    outbound.timestamp = Duration::from_secs(10);
    let mut inbound = syn_ack();
    inbound.timestamp = outbound.timestamp + Duration::from_millis(39);
    assert_eq!(
        run(vec![inbound, outbound]).await.unwrap(),
        Duration::from_millis(39)
    );
    let mut late = syn_ack();
    late.timestamp = TIMEOUT + Duration::from_millis(1);
    assert_eq!(
        run(vec![sent(), late]).await.unwrap_err().to_string(),
        TIMEOUT_ERROR
    );
    let mut outbound = sent();
    outbound.timestamp = Duration::from_secs(10);
    assert!(run(vec![outbound, syn_ack()]).await.is_err());
    for incomplete in [vec![sent()], vec![syn_ack()]] {
        let start = Instant::now();
        assert_eq!(
            run(incomplete).await.unwrap_err().to_string(),
            TIMEOUT_ERROR
        );
        assert!(start.elapsed() >= TIMEOUT);
    }
    assert_eq!(
        run(vec![sent(), reply(&probe, RST_ACK, 0)])
            .await
            .unwrap_err()
            .to_string(),
        "大包 TCPing 收到 RST"
    );
    let mut wrong_length = sent();
    wrong_length.header[3] ^= 1;
    assert_eq!(
        run(vec![wrong_length, syn_ack()])
            .await
            .unwrap_err()
            .to_string(),
        "大包 TCPing 发出报文长度不符"
    );
    assert!(permission_error(io::ErrorKind::PermissionDenied.into())
        .to_string()
        .contains("需要 CAP_NET_RAW"));
    assert!(!permission_error(io::ErrorKind::AddrNotAvailable.into())
        .to_string()
        .contains("CAP_NET_RAW"));
}
