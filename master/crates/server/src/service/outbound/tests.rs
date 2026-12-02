use super::*;
use reqwest::Method;
use std::{future, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};
use tokio_rustls::{
    rustls::{pki_types::PrivatePkcs8KeyDer, ServerConfig},
    TlsAcceptor,
};

fn request(url: &str) -> Request {
    Request::new(Method::GET, url.parse().unwrap())
}

async fn read_headers(socket: &mut (impl AsyncRead + Unpin)) {
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            return;
        }
    }
}

async fn server(response: Vec<u8>) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/?key=fixture-private-query",
        listener.local_addr().unwrap()
    );
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_headers(&mut socket).await;
        let _ = socket.write_all(&response).await;
    });
    (url, task)
}

#[tokio::test]
async fn returns_successful_response_headers_and_body() {
    let outbound = Outbound::new().unwrap();
    let (url, task) = server(
        b"HTTP/1.1 201 Created\r\nContent-Length: 5\r\nX-Fixture: present\r\nConnection: close\r\n\r\nhello".to_vec(),
    )
    .await;
    let response = outbound.execute(request(&url), true).await.unwrap();
    assert_eq!(response.status, StatusCode::CREATED);
    assert_eq!(response.headers["x-fixture"], "present");
    assert_eq!(response.body, b"hello");
    task.await.unwrap();
}

#[tokio::test]
async fn rejects_redirects_and_non_success_without_exposing_private_data() {
    let outbound = Outbound::new().unwrap();
    for (status, expected) in [
        ("302 Found", 302),
        ("400 Bad Request", 400),
        ("503 Service Unavailable", 503),
    ] {
        let private_body = "fixture-private-response";
        let (url, task) = server(
            format!(
                "HTTP/1.1 {status}\r\nLocation: /redirected\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{private_body}",
                private_body.len()
            )
            .into_bytes(),
        )
        .await;
        let error = outbound.execute(request(&url), true).await.err().unwrap();
        assert_eq!(error, OutboundError::Status(expected));
        let rendered = format!("{error:?}: {error}");
        assert!(!rendered.contains(private_body));
        assert!(!rendered.contains("fixture-private-query"));
        assert!(error.source().is_none());
        task.await.unwrap();
    }
}

#[tokio::test]
async fn accepts_one_mib_and_rejects_larger_declared_or_chunked_responses() {
    let outbound = Outbound::new().unwrap();
    let mut response =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {RESPONSE_LIMIT}\r\nConnection: close\r\n\r\n")
            .into_bytes();
    response.extend(std::iter::repeat_n(b'x', RESPONSE_LIMIT));
    let (url, task) = server(response).await;
    assert_eq!(
        outbound.execute(request(&url), true).await.unwrap().body,
        vec![b'x'; RESPONSE_LIMIT]
    );
    task.await.unwrap();

    let (url, task) = server(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            RESPONSE_LIMIT + 1
        )
        .into_bytes(),
    )
    .await;
    assert_eq!(
        outbound.execute(request(&url), true).await.err(),
        Some(OutboundError::ResponseTooLarge)
    );
    task.await.unwrap();

    let mut response =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
    for _ in 0..128 {
        response.extend_from_slice(b"2000\r\n");
        response.extend(std::iter::repeat_n(b'x', 8192));
        response.extend_from_slice(b"\r\n");
    }
    response.extend_from_slice(b"1\r\ny\r\n0\r\n\r\n");
    let (url, task) = server(response).await;
    assert_eq!(
        outbound.execute(request(&url), true).await.err(),
        Some(OutboundError::ResponseTooLarge)
    );
    task.await.unwrap();
}

#[tokio::test]
async fn timeout_covers_headers_and_the_entire_response_body() {
    let outbound = Outbound::with_timeout(Duration::from_millis(100)).unwrap();
    for send_headers in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_headers(&mut socket).await;
            if send_headers {
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\na")
                    .await
                    .unwrap();
            }
            future::pending::<()>().await;
        });
        let mut request = request(&url);
        *request.timeout_mut() = Some(Duration::from_secs(60));
        let outcome = timeout(Duration::from_secs(2), outbound.execute(request, true)).await;
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(
            outcome.expect("100ms 出站期限应在 2 秒内结束").err(),
            Some(OutboundError::Timeout)
        );
    }
}

async fn tls_server() -> (String, JoinHandle<()>) {
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.cert.der().clone()],
            PrivatePkcs8KeyDer::from(certificate.signing_key.serialize_der()).into(),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "https://127.0.0.1:{}/",
        listener.local_addr().unwrap().port()
    );
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let Ok(mut socket) = acceptor.accept(socket).await else {
            return;
        };
        read_headers(&mut socket).await;
        reply_tls(&mut socket).await;
    });
    (url, task)
}

async fn reply_tls(socket: &mut (impl AsyncWrite + Unpin)) {
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
        .await
        .unwrap();
    socket.shutdown().await.unwrap();
}

#[tokio::test]
async fn tls_verification_switch_is_applied_per_request() {
    let outbound = Outbound::new().unwrap();
    let (url, task) = tls_server().await;
    assert_eq!(
        outbound.execute(request(&url), true).await.err(),
        Some(OutboundError::Connection)
    );
    task.await.unwrap();
    let (url, task) = tls_server().await;
    assert_eq!(
        outbound.execute(request(&url), false).await.unwrap().body,
        b"ok"
    );
    task.await.unwrap();
}

#[tokio::test]
async fn connection_failures_do_not_expose_the_request_url() {
    let outbound = Outbound::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/?key=fixture-private-key",
        listener.local_addr().unwrap()
    );
    drop(listener);
    let error = outbound.execute(request(&url), true).await.err().unwrap();
    assert_eq!(error, OutboundError::Connection);
    assert!(!format!("{error:?} {error}").contains("fixture-private-key"));
    assert!(error.source().is_none());
}
