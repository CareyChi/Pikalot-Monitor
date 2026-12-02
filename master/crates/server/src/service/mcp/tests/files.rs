use super::*;
use crate::service::relay;
use axum::{body::Bytes, extract::FromRequestParts};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::SinkExt;
use pikalot_protocol::{StreamError, StreamErrorCode, StreamKind};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{
    connect_async, tungstenite::Message as Wire, MaybeTlsStream, WebSocketStream,
};

const LIMIT: Duration = Duration::from_secs(4);
const CHUNK: usize = 1024 * 1024;
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct NodeServer {
    port: u16,
    stop: CancellationToken,
    task: JoinHandle<()>,
}
impl NodeServer {
    async fn start(router: Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = CancellationToken::new();
        let ended = stop.clone();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(ended.cancelled_owned())
            .await
            .unwrap();
        });
        Self { port, stop, task }
    }
    async fn open(&self, peer: &mut TaskTestPeer) -> Socket {
        let request = peer.next_stream().await;
        assert_eq!(request.kind, StreamKind::File as i32);
        connect_async(format!(
            "ws://127.0.0.1:{}/agent/v1/stream/{}",
            self.port, request.token
        ))
        .await
        .unwrap()
        .0
    }
    async fn close(self) {
        self.stop.cancel();
        timeout(LIMIT, self.task).await.unwrap().unwrap();
    }
}

fn call(env: &Fixture, token: &str, name: &str, arguments: Value) -> JoinHandle<Value> {
    let router = env.router.clone();
    let request = request(
        token,
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}),
    );
    tokio::spawn(async move {
        let (status, result, _) = send(router, request).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        result
    })
}
async fn completed(task: JoinHandle<Value>) -> Value {
    let value = timeout(LIMIT, task).await.unwrap().unwrap();
    assert_eq!(value["result"]["isError"], false, "{value}");
    data(&value)
}
async fn receive(socket: &mut Socket) -> Wire {
    loop {
        match timeout(LIMIT, socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
        {
            Wire::Ping(_) | Wire::Pong(_) => (),
            message => return message,
        }
    }
}
async fn operation(socket: &mut Socket) -> Value {
    let Wire::Text(text) = receive(socket).await else {
        panic!("expected JSON operation")
    };
    serde_json::from_str(&text).unwrap()
}
async fn reply(socket: &mut Socket, value: Value) {
    socket
        .send(Wire::Text(value.to_string().into()))
        .await
        .unwrap();
}
async fn closed(socket: &mut Socket) {
    timeout(LIMIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Wire::Close(_))) | Some(Err(_)) | None => break,
                _ => (),
            }
        }
    })
    .await
    .unwrap();
}
fn transfer(method: &str, url: &str, length: Option<usize>, body: Body) -> HttpRequest<Body> {
    let url = reqwest::Url::parse(url).unwrap();
    let mut request = HttpRequest::builder()
        .method(method)
        .uri(url.path())
        .header("host", "localhost:8008")
        .extension(ConnectInfo("127.0.0.1:9002".parse::<SocketAddr>().unwrap()));
    if let Some(length) = length {
        request = request.header("content-length", length);
    }
    request.body(body).unwrap()
}
async fn ticket(env: &Fixture, token: &str, name: &str, path: &str) -> String {
    let value = env
        .call(token, name, json!({"server_id":1,"path":path}))
        .await;
    assert_eq!(value["result"]["isError"], false, "{value}");
    let value = data(&value);
    assert_eq!(
        value["expires_at"],
        env.clock.load(Ordering::SeqCst) + 300_000
    );
    value["url"].as_str().unwrap().to_owned()
}
async fn settings(env: &Fixture, enabled: bool) {
    let request = HttpRequest::builder()
        .method("PATCH")
        .uri("/api/v1/settings")
        .header("host", "localhost:8008")
        .header("content-type", "application/json")
        .header("cookie", "pikalot_session=fixture-session")
        .header("x-csrf-token", "csrf")
        .extension(ConnectInfo("127.0.0.1:9003".parse::<SocketAddr>().unwrap()))
        .body(Body::from(json!({"mcp_enabled":enabled}).to_string()))
        .unwrap();
    let (status, body, _) = send(env.router.clone(), request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["mcp_enabled"], enabled);
}
async fn revoke(env: &Fixture, id: i64) {
    let request = HttpRequest::builder()
        .method("DELETE")
        .uri(format!("/api/v1/api-tokens/{id}"))
        .header("host", "localhost:8008")
        .header("cookie", "pikalot_session=fixture-session")
        .header("x-csrf-token", "csrf")
        .extension(ConnectInfo("127.0.0.1:9003".parse::<SocketAddr>().unwrap()))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(env.router.clone(), request).await.0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn p5_mcp_file_tools_list_exact_scopes_and_reject_other_nodes_and_arguments() {
    let env = Fixture::new(true).await;
    for (scope, allowed) in [
        (
            "pikalot:server:read",
            vec!["fs.list", "fs.read", "fs.download_url"],
        ),
        ("pikalot:server:write", vec!["fs.write", "fs.upload_url"]),
        ("pikalot:server:delete", vec!["fs.delete"]),
    ] {
        let (_, token) = env.token(&[scope], &[1]).await;
        let (_, value, _) = env.post(&token, "tools/list", json!({})).await;
        let names: Vec<_> = value["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .filter(|name| name.starts_with("fs."))
            .collect();
        assert_eq!(names, allowed);
        let args = if allowed[0] == "fs.write" {
            json!({"server_id":2,"path":"/private","content":"x"})
        } else {
            json!({"server_id":2,"path":"/private"})
        };
        let value = env.call(&token, allowed[0], args).await;
        assert_eq!(data(&value)["code"], "FORBIDDEN");
        let denied = if scope == "pikalot:server:read" {
            "fs.delete"
        } else {
            "fs.read"
        };
        assert_eq!(
            data(
                &env.call(&token, denied, json!({"server_id":1,"path":"/"}))
                    .await
            )["code"],
            "FORBIDDEN"
        );
    }
    let (_, token) = env.token(&["pikalot:server:*"], &[1]).await;
    for (name, args) in [
        ("fs.read", json!({"server_id":1,"path":""})),
        ("fs.read", json!({"server_id":1,"path":"bad\u{0000}path"})),
        (
            "fs.write",
            json!({"server_id":1,"path":"/x","content":"!!!","encoding":"base64"}),
        ),
        (
            "fs.write",
            json!({"server_id":1,"path":"/x","content":"x","encoding":"hex"}),
        ),
        ("fs.read", json!({"server_id":1,"path":"/x","unknown":true})),
    ] {
        assert_eq!(
            data(&env.call(&token, name, args).await)["code"],
            "VALIDATION_FAILED"
        );
    }
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_file_list_and_delete_use_only_their_required_permission() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, read) = env.token(&["pikalot:server:read"], &[1]).await;
    let task = call(
        &env,
        &read,
        "fs.list",
        json!({"server_id":1,"path":"/fixture"}),
    );
    let mut socket = server.open(&mut peer).await;
    assert_eq!(
        operation(&mut socket).await,
        json!({"op":"list","path":"/fixture"})
    );
    let entries = json!([{"name":"folder","type":"dir"},{"name":"fake-file-secret","type":"file"}]);
    reply(
        &mut socket,
        json!({"type":"list","path":"/fixture","entries":entries}),
    )
    .await;
    assert_eq!(
        completed(task).await,
        json!({"path":"/fixture","entries":entries})
    );
    closed(&mut socket).await;
    let (_, delete) = env.token(&["pikalot:server:delete"], &[1]).await;
    let task = call(
        &env,
        &delete,
        "fs.delete",
        json!({"server_id":1,"path":"/private-delete"}),
    );
    let mut socket = server.open(&mut peer).await;
    assert_eq!(
        operation(&mut socket).await,
        json!({"op":"delete","path":"/private-delete"})
    );
    reply(&mut socket, json!({"type":"done"})).await;
    assert_eq!(completed(task).await, json!({}));
    closed(&mut socket).await;
    env.audit_count(2).await;
    env.db.read(|db| {
        let rows:String=db.query_row("SELECT group_concat(args_summary || COALESCE(error_message,''),' ') FROM mcp_audit",[],|row|row.get(0))?;
        assert!(!rows.contains("fake-file-secret")); assert!(!rows.contains("private-delete"));
        Ok(())
    }).await.unwrap();
    drop(peer);
    server.close().await;
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_file_read_caps_prefix_preserves_bytes_and_closes_large_upstream() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, token) = env.token(&["pikalot:server:read"], &[1]).await;
    for (bytes, size, encoding) in [
        (
            "你好fixture".as_bytes().to_vec(),
            "你好fixture".len() as u64,
            "utf8",
        ),
        (vec![0xff, 0, 0xfe], 3, "base64"),
        (vec![], 0, "utf8"),
        (vec![b'x'; CHUNK], CHUNK as u64 + 9, "utf8"),
    ] {
        let task = call(
            &env,
            &token,
            "fs.read",
            json!({"server_id":1,"path":"/data"}),
        );
        let mut socket = server.open(&mut peer).await;
        assert_eq!(
            operation(&mut socket).await,
            json!({"op":"download","path":"/data"})
        );
        reply(&mut socket, json!({"type":"download_begin","size":size})).await;
        if !bytes.is_empty() {
            socket
                .send(Wire::Binary(bytes.clone().into()))
                .await
                .unwrap();
        }
        if size <= CHUNK as u64 {
            reply(&mut socket, json!({"type":"done"})).await;
        }
        let value = completed(task).await;
        assert_eq!(value["encoding"], encoding);
        let actual = if encoding == "base64" {
            STANDARD.decode(value["content"].as_str().unwrap()).unwrap()
        } else {
            value["content"].as_str().unwrap().as_bytes().to_vec()
        };
        assert_eq!(actual, bytes);
        assert_eq!(value["truncated"], size > CHUNK as u64);
        closed(&mut socket).await;
    }
    assert_eq!(env.mcp.0.file_slots.available_permits(), 32);
    drop(peer);
    server.close().await;
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_file_write_chunks_utf8_base64_and_empty_content() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, token) = env.token(&["pikalot:server:write"], &[1]).await;
    for (bytes, encoding) in [
        (vec![b'z'; CHUNK + 37], "utf8"),
        (vec![0xff; CHUNK + 59], "base64"),
        (vec![], "utf8"),
    ] {
        let content = if encoding == "base64" {
            STANDARD.encode(&bytes)
        } else {
            String::from_utf8(bytes.clone()).unwrap()
        };
        let mut args = json!({"server_id":1,"path":"/write","content":content});
        if encoding == "base64" {
            args["encoding"] = json!(encoding);
        }
        let task = call(&env, &token, "fs.write", args);
        let mut socket = server.open(&mut peer).await;
        assert_eq!(
            operation(&mut socket).await,
            json!({"op":"upload","path":"/write","size":bytes.len()})
        );
        let mut received = Vec::new();
        while received.len() < bytes.len() {
            let Wire::Binary(chunk) = receive(&mut socket).await else {
                panic!("expected file chunk")
            };
            assert!(chunk.len() <= CHUNK);
            received.extend_from_slice(&chunk);
        }
        assert_eq!(received, bytes);
        reply(&mut socket, json!({"type":"done"})).await;
        assert_eq!(completed(task).await, json!({"size":bytes.len()}));
        closed(&mut socket).await;
    }
    assert_eq!(env.mcp.0.file_slots.available_permits(), 32);
    drop(peer);
    server.close().await;
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_file_failure_is_sanitized_and_disabled_command_mode_is_respected() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, token) = env.token(&["pikalot:server:read"], &[1]).await;
    let task = call(
        &env,
        &token,
        "fs.list",
        json!({"server_id":1,"path":"/secret"}),
    );
    let stream = peer.next_stream().await;
    peer.stream_error(StreamError {
        token: stream.token,
        code: StreamErrorCode::StreamErrorDisabled as i32,
        detail: "fake-node-secret".into(),
    });
    let value = timeout(LIMIT, task).await.unwrap().unwrap();
    assert_eq!(data(&value)["code"], "NODE_DISABLED");
    assert!(!value.to_string().contains("fake-node-secret"));
    for wrong in [
        json!({"type":"error","detail":"fake-file-secret"}),
        json!({"type":"list","path":"/x","entries":[{"name":"x","type":"device"}]}),
    ] {
        let task = call(&env, &token, "fs.list", json!({"server_id":1,"path":"/x"}));
        let mut socket = server.open(&mut peer).await;
        operation(&mut socket).await;
        reply(&mut socket, wrong).await;
        let value = timeout(LIMIT, task).await.unwrap().unwrap();
        assert_eq!(data(&value)["code"], "UPSTREAM_FAILED");
        assert!(!value.to_string().contains("fake-file-secret"));
        closed(&mut socket).await;
    }
    drop(peer);
    server.close().await;
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_tickets_stream_large_upload_download_once_without_json_limits() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, token) = env
        .token(&["pikalot:server:read", "pikalot:server:write"], &[1])
        .await;
    let bytes: Vec<u8> = (0..9 * CHUNK + 31).map(|n| (n % 251) as u8).collect();
    let upload = ticket(&env, &token, "fs.upload_url", "/large").await;
    let router = env.router.clone();
    let request = transfer(
        "POST",
        &upload,
        Some(bytes.len()),
        Body::from(bytes.clone()),
    );
    let task = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
    let mut socket = server.open(&mut peer).await;
    assert_eq!(
        operation(&mut socket).await,
        json!({"op":"upload","path":"/large","size":bytes.len()})
    );
    let mut received = Vec::new();
    while received.len() < bytes.len() {
        let Wire::Binary(chunk) = receive(&mut socket).await else {
            panic!("expected chunk")
        };
        assert!(chunk.len() <= CHUNK);
        received.extend_from_slice(&chunk);
    }
    assert_eq!(received, bytes);
    reply(&mut socket, json!({"type":"done"})).await;
    assert_eq!(
        timeout(LIMIT, task).await.unwrap().unwrap().status(),
        StatusCode::NO_CONTENT
    );
    closed(&mut socket).await;
    assert_eq!(
        send(
            env.router.clone(),
            transfer("POST", &upload, Some(0), Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let download = ticket(&env, &token, "fs.download_url", "/large").await;
    let router = env.router.clone();
    let request = transfer("GET", &download, None, Body::empty());
    let task = tokio::spawn(async move {
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/octet-stream"
        );
        let length = response.headers()[header::CONTENT_LENGTH]
            .to_str()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        (
            length,
            to_bytes(response.into_body(), 10 * CHUNK).await.unwrap(),
        )
    });
    let mut socket = server.open(&mut peer).await;
    assert_eq!(
        operation(&mut socket).await,
        json!({"op":"download","path":"/large"})
    );
    reply(
        &mut socket,
        json!({"type":"download_begin","size":bytes.len()}),
    )
    .await;
    for chunk in bytes.chunks(CHUNK) {
        socket
            .send(Wire::Binary(Bytes::copy_from_slice(chunk)))
            .await
            .unwrap();
    }
    reply(&mut socket, json!({"type":"done"})).await;
    let (length, received) = timeout(LIMIT, task).await.unwrap().unwrap();
    assert_eq!(length, bytes.len());
    assert_eq!(received.as_ref(), bytes);
    closed(&mut socket).await;
    assert_eq!(
        send(
            env.router.clone(),
            transfer("GET", &download, None, Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    drop(peer);
    server.close().await;
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_tickets_validate_length_direction_origin_and_capacity_without_consuming() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:server:*"], &[1]).await;
    let url = ticket(&env, &token, "fs.upload_url", "/upload").await;
    let (status, value, _) = send(
        env.router.clone(),
        transfer("POST", &url, None, Body::empty()),
    )
    .await;
    assert_eq!(status, StatusCode::LENGTH_REQUIRED);
    assert_eq!(value["error"]["code"], "LENGTH_REQUIRED");
    let mut invalid = transfer("POST", &url, None, Body::empty());
    invalid
        .headers_mut()
        .insert(header::CONTENT_LENGTH, "-1".parse().unwrap());
    assert_eq!(
        send(env.router.clone(), invalid).await.0,
        StatusCode::BAD_REQUEST
    );
    let wrong = url.replace("/upload/", "/download/");
    assert_eq!(
        send(
            env.router.clone(),
            transfer("GET", &wrong, None, Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let mut cross = transfer("POST", &url, Some(0), Body::empty());
    cross
        .headers_mut()
        .insert(header::ORIGIN, "http://unlisted.example".parse().unwrap());
    assert_eq!(
        send(env.router.clone(), cross).await.0,
        StatusCode::FORBIDDEN
    );
    let permits = env.mcp.0.file_slots.acquire_many(32).await.unwrap();
    assert_eq!(
        send(
            env.router.clone(),
            transfer("POST", &url, Some(0), Body::empty())
        )
        .await
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        data(
            &env.call(&token, "fs.read", json!({"server_id":1,"path":"/x"}))
                .await
        )["code"],
        "RATE_LIMITED"
    );
    drop(permits);
    assert_eq!(
        send(
            env.router.clone(),
            transfer("POST", &url, Some(0), Body::empty())
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            env.router.clone(),
            transfer("POST", &url, Some(0), Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_ticket_expiry_and_real_revoke_settings_endpoints_invalidate_pending_urls() {
    let env = Fixture::new(true).await;
    let (id, token) = env.token(&["pikalot:server:*"], &[1]).await;
    let expired = ticket(&env, &token, "fs.download_url", "/expired").await;
    env.clock.store(NOW + 300_000, Ordering::SeqCst);
    assert_eq!(
        send(
            env.router.clone(),
            transfer("GET", &expired, None, Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let disabled = ticket(&env, &token, "fs.download_url", "/disabled").await;
    settings(&env, false).await;
    assert_eq!(
        send(
            env.router.clone(),
            transfer("GET", &disabled, None, Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    settings(&env, true).await;
    assert_eq!(
        send(
            env.router.clone(),
            transfer("GET", &disabled, None, Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let revoked = ticket(&env, &token, "fs.upload_url", "/revoked").await;
    revoke(&env, id).await;
    assert_eq!(
        send(
            env.router.clone(),
            transfer("POST", &revoked, Some(0), Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (id, token) = env.token(&["pikalot:server:read"], &[1]).await;
    let expired_token = ticket(&env, &token, "fs.download_url", "/token-expired").await;
    env.db
        .write(move |tx| {
            tx.execute(
                "UPDATE api_tokens SET expires_at=?1 WHERE id=?2",
                (NOW + 300_000, id),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        send(
            env.router.clone(),
            transfer("GET", &expired_token, None, Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    env.close().await;
}

async fn handler(env: &Fixture, token: &str) -> Handler {
    let mut parts = HttpRequest::builder()
        .extension(env.mcp.0.auth.clone())
        .extension(env.hub.clone())
        .extension(ClientIp("127.0.0.1".parse().unwrap()))
        .extension(LocalPort(8008))
        .extension(PortClosing(env.stop.clone()))
        .body(())
        .unwrap()
        .into_parts()
        .0;
    Handler {
        context: env.mcp.clone(),
        token: api_token::authenticate(&env.db, token, env.clock.load(Ordering::SeqCst))
            .await
            .unwrap()
            .unwrap(),
        ip: "127.0.0.1".parse().unwrap(),
        base: "http://localhost:8008".into(),
        relay: relay::RequestContext::from_request_parts(&mut parts, &())
            .await
            .unwrap(),
        generation: env.mcp.0.state.lock().unwrap().generation.clone(),
        request_stop: CancellationToken::new(),
        _permit: Arc::new(env.mcp.0.slots.clone().try_acquire_owned().unwrap()),
    }
}

#[tokio::test]
async fn p5_mcp_ticket_storage_bounds_count_bytes_and_token_node_collections() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:server:read"], &[1]).await;
    let mut handler = handler(&env, &token).await;
    for _ in 0..1024 {
        super::super::tickets::issue(
            &handler,
            1,
            "/file".into(),
            super::super::tickets::Direction::Download,
        )
        .unwrap();
    }
    assert_eq!(
        super::super::tickets::issue(
            &handler,
            1,
            "/full".into(),
            super::super::tickets::Direction::Download
        )
        .unwrap_err()
        .code,
        "RATE_LIMITED"
    );
    env.clock.store(NOW + 300_000, Ordering::SeqCst);
    super::super::tickets::issue(
        &handler,
        1,
        "/new".into(),
        super::super::tickets::Direction::Download,
    )
    .unwrap();
    handler.token.nodes = api_token::NodeAccess::Only((1..=100_000).collect());
    assert_eq!(
        super::super::tickets::issue(
            &handler,
            1,
            "/nodes".into(),
            super::super::tickets::Direction::Download
        )
        .unwrap_err()
        .code,
        "RATE_LIMITED"
    );
    handler.token.nodes = api_token::NodeAccess::All;
    for _ in 0..3 {
        super::super::tickets::issue(
            &handler,
            1,
            "x".repeat(CHUNK),
            super::super::tickets::Direction::Download,
        )
        .unwrap();
    }
    assert_eq!(
        super::super::tickets::issue(
            &handler,
            1,
            "x".repeat(CHUNK),
            super::super::tickets::Direction::Download
        )
        .unwrap_err()
        .code,
        "RATE_LIMITED"
    );
    drop(handler);
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_download_backpressure_releases_node_on_every_lifecycle_invalidation() {
    for cause in [
        "disable", "revoke", "expire", "node", "replace", "delete", "ip", "port",
    ] {
        let env = Fixture::new(true).await;
        let server = NodeServer::start(env.router.clone()).await;
        let mut peer = TaskTestPeer::connect(&env.hub, 1);
        let (id, token) = env.token(&["pikalot:server:read"], &[1]).await;
        let url = ticket(&env, &token, "fs.download_url", "/slow").await;
        let router = env.router.clone();
        let request = transfer("GET", &url, None, Body::empty());
        let task = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
        let mut socket = server.open(&mut peer).await;
        operation(&mut socket).await;
        reply(&mut socket, json!({"type":"download_begin","size":4*CHUNK})).await;
        let response = timeout(LIMIT, task).await.unwrap().unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{cause}");
        socket
            .send(Wire::Binary(vec![1; CHUNK].into()))
            .await
            .unwrap();
        socket
            .send(Wire::Binary(vec![2; CHUNK].into()))
            .await
            .unwrap();
        socket
            .send(Wire::Binary(vec![3; CHUNK].into()))
            .await
            .unwrap();
        let mut replacement = None;
        match cause {
            "disable" => settings(&env, false).await,
            "revoke" => revoke(&env, id).await,
            "expire" => {
                env.clock.store(NOW + 86_400_000, Ordering::SeqCst);
            }
            "node" => peer.disconnect(),
            "replace" => {
                replacement = Some(TaskTestPeer::connect(&env.hub, 1));
                peer.disconnect();
            }
            "delete" => env.hub.remove_node(1),
            "ip" => env.hub.disconnect_ips(&["127.0.0.1".parse().unwrap()]),
            "port" => env.hub.relays().disconnect_port(8008),
            _ => unreachable!(),
        }
        closed(&mut socket).await;
        drop(response);
        assert_eq!(env.mcp.0.file_slots.available_permits(), 32, "{cause}");
        if let Some(mut replacement) = replacement {
            let task = call(
                &env,
                &token,
                "fs.list",
                json!({"server_id":1,"path":"/new"}),
            );
            let mut socket = server.open(&mut replacement).await;
            operation(&mut socket).await;
            reply(
                &mut socket,
                json!({"type":"list","path":"/new","entries":[]}),
            )
            .await;
            assert_eq!(completed(task).await, json!({"path":"/new","entries":[]}));
            closed(&mut socket).await;
        }
        drop(peer);
        server.close().await;
        env.close().await;
    }
}

#[tokio::test]
async fn p5_mcp_cancelled_tool_and_http_download_close_peer_without_full_file_buffering() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, token) = env.token(&["pikalot:server:read"], &[1]).await;
    let task = call(
        &env,
        &token,
        "fs.read",
        json!({"server_id":1,"path":"/cancel-tool"}),
    );
    let mut socket = server.open(&mut peer).await;
    operation(&mut socket).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    closed(&mut socket).await;
    env.audit_count(1).await;
    let url = ticket(&env, &token, "fs.download_url", "/cancel-http").await;
    let router = env.router.clone();
    let request = transfer("GET", &url, None, Body::empty());
    let task = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
    let mut socket = server.open(&mut peer).await;
    operation(&mut socket).await;
    reply(
        &mut socket,
        json!({"type":"download_begin","size":1_000_000_000_u64}),
    )
    .await;
    let response = timeout(LIMIT, task).await.unwrap().unwrap();
    drop(response);
    closed(&mut socket).await;
    assert_eq!(env.mcp.0.file_slots.available_permits(), 32);
    assert_eq!(
        send(
            env.router.clone(),
            transfer("GET", &url, None, Body::empty())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    drop(peer);
    server.close().await;
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_upload_rejects_length_mismatch_and_interrupts_both_directions() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, token) = env.token(&["pikalot:server:write"], &[1]).await;
    for cause in ["short", "long", "body-error", "node-close", "client-close"] {
        let url = ticket(&env, &token, "fs.upload_url", "/partial").await;
        let (release, ready) = tokio::sync::oneshot::channel::<()>();
        let body = Body::from_stream(futures_util::stream::once(async move {
            ready.await.unwrap();
            match cause {
                "short" => Ok(Bytes::from_static(b"ab")),
                "long" => Ok(Bytes::from_static(b"abcd")),
                "body-error" => Err(std::io::Error::other("fixture interrupted")),
                _ => futures_util::future::pending::<Result<Bytes, std::io::Error>>().await,
            }
        }));
        let router = env.router.clone();
        let request = transfer("POST", &url, Some(3), body);
        let task = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
        let mut socket = server.open(&mut peer).await;
        assert_eq!(
            operation(&mut socket).await,
            json!({"op":"upload","path":"/partial","size":3})
        );
        release.send(()).unwrap();
        match cause {
            "client-close" => {
                task.abort();
                assert!(task.await.unwrap_err().is_cancelled());
                closed(&mut socket).await;
            }
            "node-close" => {
                socket.close(None).await.unwrap();
                assert_eq!(
                    timeout(LIMIT, task).await.unwrap().unwrap().status(),
                    StatusCode::BAD_GATEWAY
                );
            }
            _ => {
                let response = timeout(LIMIT, task).await.unwrap().unwrap();
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{cause}");
                closed(&mut socket).await;
            }
        }
        assert_eq!(env.mcp.0.file_slots.available_permits(), 32, "{cause}");
        assert_eq!(
            send(
                env.router.clone(),
                transfer("POST", &url, Some(0), Body::empty())
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    drop(peer);
    server.close().await;
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_file_rejects_oversized_node_frames_and_truncated_downloads() {
    let env = Fixture::new(true).await;
    let server = NodeServer::start(env.router.clone()).await;
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    let (_, token) = env.token(&["pikalot:server:read"], &[1]).await;
    for oversized in [false, true] {
        let task = call(
            &env,
            &token,
            "fs.read",
            json!({"server_id":1,"path":"/invalid"}),
        );
        let mut socket = server.open(&mut peer).await;
        operation(&mut socket).await;
        reply(&mut socket, json!({"type":"download_begin","size":CHUNK+1})).await;
        if oversized {
            socket
                .send(Wire::Binary(vec![1; CHUNK + 1].into()))
                .await
                .unwrap();
        } else {
            socket.send(Wire::Binary(vec![1; 10].into())).await.unwrap();
            reply(&mut socket, json!({"type":"done"})).await;
        }
        let value = timeout(LIMIT, task).await.unwrap().unwrap();
        assert_eq!(data(&value)["code"], "UPSTREAM_FAILED");
        closed(&mut socket).await;
    }
    drop(peer);
    server.close().await;
    env.close().await;
}
