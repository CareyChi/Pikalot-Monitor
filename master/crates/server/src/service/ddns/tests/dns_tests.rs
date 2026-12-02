use super::*;
use tokio::net::UdpSocket;

#[derive(Clone, Copy)]
enum Mode {
    Walk,
    Negative,
    Failure,
}

struct DnsMock {
    address: String,
    stop: CancellationToken,
    received: mpsc::UnboundedReceiver<String>,
    task: JoinHandle<()>,
}

fn name(output: &mut Vec<u8>, value: &str) {
    for label in value.split('.') {
        output.push(label.len() as u8);
        output.extend_from_slice(label.as_bytes());
    }
    output.push(0);
}

fn response(query: &[u8], mode: Mode) -> (String, Vec<u8>) {
    let mut offset = 12;
    let mut labels = Vec::new();
    loop {
        let size = query[offset] as usize;
        offset += 1;
        if size == 0 {
            break;
        }
        labels.push(std::str::from_utf8(&query[offset..offset + size]).unwrap());
        offset += size;
    }
    assert_eq!(u16::from_be_bytes([query[offset], query[offset + 1]]), 6);
    offset += 4;
    let domain = labels.join(".");
    let negative = matches!(mode, Mode::Negative);
    let soa = negative || (matches!(mode, Mode::Walk) && domain == "example.com");
    let flags: u16 = if matches!(mode, Mode::Failure) {
        0x8182
    } else if negative {
        0x8183
    } else {
        0x8180
    };
    let mut output = Vec::new();
    output.extend_from_slice(&query[0..2]);
    output.extend_from_slice(&flags.to_be_bytes());
    output.extend_from_slice(&1_u16.to_be_bytes());
    output.extend_from_slice(&u16::from(soa && !negative).to_be_bytes());
    output.extend_from_slice(&u16::from(soa && negative).to_be_bytes());
    output.extend_from_slice(&0_u16.to_be_bytes());
    output.extend_from_slice(&query[12..offset]);
    if soa {
        name(&mut output, "example.com");
        output.extend_from_slice(&6_u16.to_be_bytes());
        output.extend_from_slice(&1_u16.to_be_bytes());
        output.extend_from_slice(&60_u32.to_be_bytes());
        let mut data = Vec::new();
        name(&mut data, "ns.example.com");
        name(&mut data, "hostmaster.example.com");
        for value in [1_u32, 60, 60, 3600, 60] {
            data.extend_from_slice(&value.to_be_bytes());
        }
        output.extend_from_slice(&(data.len() as u16).to_be_bytes());
        output.extend_from_slice(&data);
    }
    (domain, output)
}

impl DnsMock {
    async fn start(mode: Mode) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap().to_string();
        let stop = CancellationToken::new();
        let stopping = stop.clone();
        let (sent, received) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            let mut buffer = [0_u8; 4096];
            loop {
                tokio::select! {
                    biased;
                    () = stopping.cancelled() => break,
                    received = socket.recv_from(&mut buffer) => {
                        let (length, peer) = received.unwrap();
                        assert!(peer.ip().is_loopback());
                        let (domain, output) = response(&buffer[..length], mode);
                        sent.send(domain).unwrap();
                        socket.send_to(&output, peer).await.unwrap();
                    }
                }
            }
        });
        Self {
            address,
            stop,
            received,
            task,
        }
    }

    async fn shutdown(self) {
        self.stop.cancel();
        self.task.await.unwrap();
    }
}

#[tokio::test]
async fn custom_dns_finds_parent_soa_and_accepts_negative_authority_soa() {
    for mode in [Mode::Walk, Mode::Negative] {
        let mut mock = DnsMock::start(mode).await;
        let resolver = dns::ZoneResolver::new(&[mock.address.clone()]).unwrap();
        let zone = resolver.zone("app.deep.example.com").await;
        let mut names = Vec::new();
        while let Ok(name) = mock.received.try_recv() {
            names.push(name);
        }
        assert_eq!(zone, Ok("example.com".to_owned()), "queries: {names:?}");
        let expected = if matches!(mode, Mode::Walk) {
            vec!["app.deep.example.com", "deep.example.com", "example.com"]
        } else {
            vec!["app.deep.example.com"]
        };
        assert_eq!(names, expected);
        mock.shutdown().await;
    }
}

#[tokio::test]
async fn dns_transport_failure_stops_without_parent_or_public_fallback() {
    let mut mock = DnsMock::start(Mode::Failure).await;
    let resolver = dns::ZoneResolver::new(&[mock.address.clone()]).unwrap();
    assert_eq!(
        resolver.zone("app.example.com").await.unwrap_err(),
        Failure::Dns
    );
    let mut count = 0;
    while let Ok(name) = mock.received.try_recv() {
        assert_eq!(name, "app.example.com");
        count += 1;
    }
    assert!(count > 0);
    assert!(dns::ZoneResolver::new(&["invalid:server".into()]).is_err());
    mock.shutdown().await;
}
