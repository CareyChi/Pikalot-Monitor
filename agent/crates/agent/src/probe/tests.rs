use std::future;

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

use super::*;

fn task(kind: ProbeType, target: String) -> ProbeTask {
    ProbeTask {
        task_id: 1,
        service_id: 2,
        r#type: kind as i32,
        target,
        ..Default::default()
    }
}

#[tokio::test]
#[cfg_attr(target_os = "linux", ignore = "真实原始套接字回环需要 CAP_NET_RAW")]
async fn icmp_reports_ipv4_loopback_with_concurrent_tasks() {
    check_icmp_loopback("127.0.0.1").await;
}

#[tokio::test]
#[cfg_attr(target_os = "linux", ignore = "真实原始套接字回环需要 CAP_NET_RAW")]
#[cfg_attr(windows, ignore = "需本机支持 ICMPv6 回环，开发机系统接口返回 11050")]
async fn icmp_reports_ipv6_loopback_with_concurrent_tasks() {
    check_icmp_loopback("::1").await;
}

async fn check_icmp_loopback(target: &str) {
    let first = task(ProbeType::Icmp, target.into());
    let mut second = first.clone();
    second.task_id = 3;
    let (first, second) = tokio::join!(execute(&first), execute(&second));
    for (result, task_id) in [(first, 1), (second, 3)] {
        assert_eq!((result.task_id, result.service_id), (task_id, 2));
        assert!(result.success, "{target}: {}", result.error);
        assert!(result.latency_ms.is_some_and(|delay| delay >= 0.0));
        assert!(result.error.is_empty());
        assert!(!result.large_packet_used);
    }
}

#[tokio::test]
async fn tcp_reports_latency_and_connection_refusal() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let request = task(ProbeType::Tcp, listener.local_addr().unwrap().to_string());
    let success = execute(&request).await;
    assert_eq!((success.task_id, success.service_id), (1, 2));
    assert!(success.success);
    assert!(success.latency_ms.is_some_and(|delay| delay >= 0.0));
    assert!(success.error.is_empty());
    assert!(!success.large_packet_used);

    drop(listener);
    let failure = execute(&request).await;
    assert!(!failure.success);
    assert_eq!(failure.latency_ms, None);
    assert!(!failure.error.is_empty());
}

#[tokio::test]
async fn tcp_large_uses_normal_connection_on_unsupported_address_or_platform() {
    let address = if cfg!(windows) {
        "127.0.0.1:0"
    } else {
        "[::1]:0"
    };
    let listener = TcpListener::bind(address).await.unwrap();
    let mut request = task(ProbeType::Tcp, listener.local_addr().unwrap().to_string());
    request.large_packet = true;
    request.packet_size = Some(1200);
    let result = execute(&request).await;
    assert!(result.success, "{}", result.error);
    assert!(!result.large_packet_used);
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "Linux AF_PACKET 抓包及原始套接字需要 CAP_NET_RAW"]
async fn tcp_large_captures_loopback_syn_and_matches_concurrent_replies() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut first = task(ProbeType::Tcp, listener.local_addr().unwrap().to_string());
    first.large_packet = true;
    first.packet_size = Some(1200);
    let mut second = first.clone();
    second.task_id = 3;
    second.packet_size = Some(1400);
    let (first, second) = tokio::join!(execute(&first), execute(&second));
    for (result, task_id) in [(first, 1), (second, 3)] {
        assert_eq!(result.task_id, task_id);
        assert!(result.success, "{}", result.error);
        assert!(result.large_packet_used);
        assert!(result
            .latency_ms
            .is_some_and(|delay| (0.0..2000.0).contains(&delay)));
    }
}

async fn get_request(listener: TcpListener) -> TcpStream {
    let (socket, _) = listener.accept().await.unwrap();
    let mut socket = BufReader::new(socket);
    let mut line = String::new();
    socket.read_line(&mut line).await.unwrap();
    assert_eq!(line, "GET / HTTP/1.1\r\n");
    loop {
        line.clear();
        assert_ne!(socket.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            return socket.into_inner();
        }
    }
}

#[tokio::test]
async fn http_accepts_2xx_and_3xx_and_reports_other_statuses() {
    for (status, success) in [
        ("200 OK", true),
        ("302 Found", true),
        ("404 Not Found", false),
        ("503 Service Unavailable", false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = async {
            let mut socket = get_request(listener).await;
            let response = format!(
                "HTTP/1.1 {status}\r\nLocation: /redirected\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        };
        let request = task(ProbeType::Http, url);
        let (result, ()) = tokio::join!(execute(&request), server);
        assert_eq!(result.success, success, "{}", result.error);
        assert_eq!(result.latency_ms.is_some(), success);
        if success {
            assert!(result.error.is_empty());
        } else {
            assert!(result.error.contains(status));
        }
    }
}

#[tokio::test]
async fn http_timeout_includes_reading_the_response_body() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = async {
        let mut socket = get_request(listener).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\no")
            .await
            .unwrap();
        future::pending::<()>().await;
    };
    let leaf = LeafCertificate::default();
    let error = tokio::select! {
        result = http(&url, &leaf, Duration::from_millis(250)) => result.unwrap_err(),
        _ = server => unreachable!(),
    };
    assert!(error.is::<tokio::time::error::Elapsed>());
}

#[test]
fn reads_leaf_certificate_fields() {
    let der = include_bytes!("localhost.der");
    let certificate = parse_certificate(der).unwrap();
    assert_eq!(certificate.not_after, 2_111_406_962_000);
    assert_eq!(certificate.issuer, "CN=localhost");
    assert_eq!(
        certificate.sha256,
        "bfb72761beb53bce4cb22f0f75fc8f39f8abefd0a2545ce3c65c5195faf2b08b"
    );
}

#[test]
fn captures_untrusted_leaf_without_accepting_it() {
    let leaf = LeafCertificate::default();
    let verifier = CaptureCertificate {
        platform: Verifier::new(Arc::new(rustls::crypto::aws_lc_rs::default_provider())).unwrap(),
        leaf: Arc::clone(&leaf),
    };
    let der = CertificateDer::from(include_bytes!("localhost.der").as_slice());
    let name = ServerName::try_from("localhost").unwrap();
    assert!(verifier
        .verify_server_cert(&der, &[], &name, &[], UnixTime::now())
        .is_err());
    assert_eq!(leaf.lock().unwrap().as_ref(), Some(&der));
}
