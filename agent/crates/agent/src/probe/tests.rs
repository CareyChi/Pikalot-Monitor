use std::{
    future,
    io::{Read, Write},
};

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
        result = http(
            &url,
            &leaf,
            || panic!("HTTP 不应构造证书校验器"),
            Duration::from_millis(250),
        ) => result.unwrap_err(),
        _ = server => unreachable!(),
    };
    assert!(error.is::<tokio::time::error::Elapsed>());
}

#[test]
fn reads_leaf_certificate_fields() {
    let der = include_bytes!("localhost.der");
    let certificate = parse_certificate(der, false).unwrap();
    assert_eq!(certificate.verified, Some(false));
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
    let captured = leaf.lock().unwrap();
    let captured = captured.as_ref().unwrap();
    assert_eq!(captured.der.as_ref(), der.as_ref());
    assert!(!captured.verified);
}

#[tokio::test]
async fn http_does_not_initialize_the_platform_verifier() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!("http://{}/", listener.local_addr().unwrap());
    let mut result = ProbeResult::default();
    let called = std::cell::Cell::new(false);
    let server = async {
        let mut socket = get_request(listener).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
    };
    let request = http_probe_with_verifier(
        &target,
        &mut result,
        || {
            called.set(true);
            Err("模拟系统证书库不可用".into())
        },
        Duration::from_secs(2),
    );
    let (outcome, ()) = timeout(Duration::from_secs(3), async {
        tokio::join!(request, server)
    })
    .await
    .unwrap();
    assert!(outcome.is_ok(), "{outcome:?}");
    assert!(!called.get());
    assert!(result.certificate.is_none());
}

async fn https_result(
    trusted: bool,
    status: &'static str,
    version: &'static rustls::SupportedProtocolVersion,
    invalid_signature: bool,
) -> (Result<Duration, AgentError>, ProbeResult) {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let certificate = certified.cert.der().clone();
    let key = if invalid_signature {
        rcgen::KeyPair::generate().unwrap().serialize_der()
    } else {
        certified.signing_key.serialize_der()
    };
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key);
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let key = provider.key_provider.load_private_key(key.into()).unwrap();
    let certified_key = rustls::sign::CertifiedKey::new(vec![certificate.clone()], key);
    let server_config = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(
            certified_key,
        )));
    let verifier =
        Verifier::new_with_extra_roots(trusted.then_some(certificate.clone()), provider).unwrap();
    if trusted {
        verifier
            .verify_server_cert(
                &certificate,
                &[],
                &ServerName::try_from("localhost").unwrap(),
                &[],
                UnixTime::now(),
            )
            .unwrap();
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!(
        "https://localhost:{}/",
        listener.local_addr().unwrap().port()
    );
    let server = tokio::spawn(async move {
        let (socket, _) = timeout(Duration::from_secs(5), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let socket = socket.into_std().unwrap();
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        tokio::task::spawn_blocking(move || {
            let connection = rustls::ServerConnection::new(Arc::new(server_config)).unwrap();
            let mut stream = rustls::StreamOwned::new(connection, socket);
            let mut request = [0; 4096];
            let count = match stream.read(&mut request) {
                Ok(count) => count,
                Err(_) => return false,
            };
            assert!(std::str::from_utf8(&request[..count])
                .unwrap()
                .starts_with("GET / HTTP/1.1\r\n"));
            let response =
                format!("HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
            true
        })
        .await
        .unwrap()
    });
    let mut result = ProbeResult::default();
    let outcome = http_probe_with_verifier(
        &target,
        &mut result,
        || Ok(verifier),
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(server.await.unwrap(), trusted && !invalid_signature);
    (outcome, result)
}

#[tokio::test]
async fn https_trusted_certificate_reports_verified_true() {
    let (outcome, result) = https_result(true, "200 OK", &rustls::version::TLS13, false).await;
    assert!(outcome.is_ok(), "{outcome:?}");
    let certificate = result.certificate.unwrap();
    assert_eq!(certificate.verified, Some(true));
    assert_eq!(certificate.sha256.len(), 64);
    assert!(certificate.not_after > 0);
}

#[tokio::test]
async fn https_untrusted_certificate_reports_verified_false_with_metadata() {
    let (outcome, result) = https_result(false, "200 OK", &rustls::version::TLS13, false).await;
    assert!(outcome.is_err());
    let certificate = result.certificate.unwrap();
    assert_eq!(certificate.verified, Some(false));
    assert_eq!(certificate.sha256.len(), 64);
    assert!(certificate.not_after > 0);
}

#[tokio::test]
async fn https_http_failure_keeps_verified_true() {
    let (outcome, result) = https_result(
        true,
        "503 Service Unavailable",
        &rustls::version::TLS13,
        false,
    )
    .await;
    assert!(outcome
        .unwrap_err()
        .to_string()
        .contains("503 Service Unavailable"));
    assert_eq!(result.certificate.unwrap().verified, Some(true));
}

#[tokio::test]
async fn https_invalid_handshake_signature_never_reports_verified() {
    for version in [&rustls::version::TLS12, &rustls::version::TLS13] {
        let (outcome, result) = https_result(true, "200 OK", version, true).await;
        let error = error_message(outcome.unwrap_err().as_ref());
        assert!(error.contains("BadSignature"), "{version:?}: {error}");
        let certificate = result.certificate.unwrap();
        assert_eq!(certificate.verified, Some(false), "{version:?}");
        assert_eq!(certificate.sha256.len(), 64);
    }
}
