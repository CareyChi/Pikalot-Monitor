use super::*;
use crate::service::{
    account::{self as web_account, Clock},
    agent::{self, AgentConfig},
    http::{self, ClientIps, IpSource},
    listeners::Listeners,
    node_removal::{self, NodeRemovalService},
    presence::Presence,
    waf_management,
};
use axum::http::StatusCode;
use pikalot_core::{
    account::{login, CreatedSession, Role, SessionInfo, SessionUser},
    storage::{initialize, migrations, Database, InitOptions},
};
use pikalot_protocol::{envelope::Payload, Envelope, Hello};
use prost::Message as _;
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Error, Message as Wire},
    MaybeTlsStream, WebSocketStream,
};

const PASSWORD: &str = "test-password";
const NOW: i64 = 1_700_000_000_000;
const WEB_IP: &str = "192.0.2.10";
const OTHER_IP: &str = "192.0.2.11";
const NODE_IP: &str = "192.0.2.20";
const DATA_IP: &str = "192.0.2.21";
const LIMIT: Duration = Duration::from_secs(4);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[test]
fn same_origin_checks_scheme_and_default_ports() {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, "example.com".parse().unwrap());
    headers.insert(header::ORIGIN, "https://example.com".parse().unwrap());
    assert!(same_origin(&headers, IsHttps(true)));
    assert!(!same_origin(&headers, IsHttps(false)));

    headers.insert(header::HOST, "example.com:443".parse().unwrap());
    assert!(same_origin(&headers, IsHttps(true)));
    headers.insert(header::ORIGIN, "http://example.com:443".parse().unwrap());
    assert!(!same_origin(&headers, IsHttps(true)));

    headers.insert(header::HOST, "example.com".parse().unwrap());
    headers.insert(header::ORIGIN, "http://example.com".parse().unwrap());
    assert!(same_origin(&headers, IsHttps(false)));
}

struct App {
    _dir: tempfile::TempDir,
    database: Arc<Database>,
    hub: AgentHub,
    removal: NodeRemovalService,
    listeners: Listeners,
    clock: Arc<AtomicI64>,
    port: u16,
    extra_port: u16,
    owner: CreatedSession,
    other: CreatedSession,
}

impl App {
    async fn start(relays: Relays) -> Self {
        Self::start_with_nat(relays, false).await
    }

    async fn start_nat(relays: Relays) -> Self {
        Self::start_with_nat(relays, true).await
    }

    async fn start_with_nat(relays: Relays, nat: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:8008",
                agent_tls: false,
                site_name: "测试面板",
                admin_user: "owner",
                password: Some(PASSWORD),
            },
        )
        .unwrap();
        let database = Arc::new(Database::open(path).unwrap());
        database
            .write(|tx| {
                tx.execute_batch(
                    "INSERT INTO users (username, password_hash, role, agent_secret)
                 SELECT 'other', password_hash, 'admin', 'test-other-secret-0123456789'
                 FROM users WHERE username = 'owner';
                 INSERT INTO users (username, password_hash, role, agent_secret)
                 SELECT 'member', password_hash, 'member', 'test-member-secret-0123456789'
                 FROM users WHERE username = 'owner';",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let owner = login(&database, "owner", PASSWORD, WEB_IP, NOW)
            .await
            .unwrap();
        let other = login(&database, "other", PASSWORD, OTHER_IP, NOW)
            .await
            .unwrap();
        let clock = Arc::new(AtomicI64::new(NOW));
        let clock_fn: Clock = {
            let clock = clock.clone();
            Arc::new(move || clock.load(Ordering::SeqCst))
        };
        let hub = AgentHub::with_config(database.clone(), AgentConfig::default(), clock_fn.clone())
            .with_relays(relays);
        let auth =
            AuthContext::with_clock(database.clone(), clock_fn).with_relays(hub.relays().clone());
        let removal = NodeRemovalService::new(database.clone(), hub.clone());
        hub.register_uninstall_handler(removal.handler());
        let proxy_ip = || IpSource::new(false, "x-real-ip".into()).unwrap();
        let ips = ClientIps::new(
            vec!["127.0.0.1/32".parse().unwrap()],
            proxy_ip(),
            if nat {
                IpSource::new(false, "x-agent-ip".into()).unwrap()
            } else {
                proxy_ip()
            },
        );
        let mut router = http::routes();
        for mount in [
            super::mount,
            crate::service::api_tokens::mount,
            web_account::mount,
            agent::mount,
            node_removal::mount,
            waf_management::mount,
        ] {
            router = mount(router);
        }
        if nat {
            router = crate::service::nat::mount(router);
        }
        let nat_proxy = crate::service::nat_proxy::NatProxy::new(auth.clone(), hub.clone());
        let mut router = http::finish(router, ips)
            .layer(Extension(hub.clone()))
            .layer(Extension(auth))
            .layer(Extension(removal.clone()))
            .layer(Extension(Presence::default()));
        if nat {
            router = router.layer(Extension(nat_proxy));
        }
        let listeners = Listeners::new();
        listeners.set_router(router);
        let port = open_port(&listeners);
        let extra_port = open_port(&listeners);
        Self {
            _dir: dir,
            database,
            hub,
            removal,
            listeners,
            clock,
            port,
            extra_port,
            owner,
            other,
        }
    }

    async fn shutdown(self) {
        self.listeners.shutdown().await.unwrap();
        self.hub.shutdown().await;
        self.removal.shutdown().await;
    }

    async fn connect(
        &self,
        port: u16,
        path: &str,
        ip: &str,
        session: Option<&CreatedSession>,
        origin: Option<&str>,
    ) -> Result<Socket, StatusCode> {
        let mut req = format!("ws://127.0.0.1:{port}{path}")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert("x-real-ip", ip.parse().unwrap());
        if let Some(session) = session {
            req.headers_mut().insert(
                header::COOKIE,
                format!("pikalot_session={}", session.token)
                    .parse()
                    .unwrap(),
            );
        }
        if let Some(origin) = origin {
            req.headers_mut()
                .insert(header::ORIGIN, origin.parse().unwrap());
        }
        match timeout(LIMIT, connect_async(req)).await.unwrap() {
            Ok((socket, _)) => Ok(socket),
            Err(Error::Http(response)) => Err(response.status()),
            Err(error) => panic!("握手未返回 HTTP 响应: {error}"),
        }
    }

    async fn data(&self, token: &str) -> Result<Socket, StatusCode> {
        self.connect(
            self.extra_port,
            &format!("/agent/v1/stream/{token}"),
            DATA_IP,
            None,
            None,
        )
        .await
    }

    async fn browser(
        &self,
        id: &str,
        kind: &str,
        login: &CreatedSession,
    ) -> Result<Socket, StatusCode> {
        self.connect(
            self.extra_port,
            &format!("/api/v1/{kind}/{id}/ws"),
            &login.session.ip,
            Some(login),
            Some(&format!("http://127.0.0.1:{}", self.extra_port)),
        )
        .await
    }

    async fn register(&self, username: &str, version: u32, terminal: bool) -> (i64, Socket) {
        let name = username.to_owned();
        let secret: String = self
            .database
            .read(move |db| {
                Ok(db.query_row(
                    "SELECT agent_secret FROM users WHERE username = ?1",
                    [name],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        let uuid = match username {
            "owner" => "00000000-0000-4000-8000-000000000001",
            "member" => "00000000-0000-4000-8000-000000000002",
            _ => "00000000-0000-4000-8000-000000000003",
        };
        let mut socket = self
            .connect(self.port, "/agent/v1/ws", NODE_IP, None, None)
            .await
            .unwrap();
        send_control(
            &mut socket,
            Payload::Hello(Hello {
                protocol_version: version,
                agent_version: "0.1.0".into(),
                os: "linux".into(),
                arch: "x86_64".into(),
                secret,
                uuid: uuid.into(),
                server_address: "example.com:8008".into(),
                ..Hello::default()
            }),
        )
        .await;
        assert!(matches!(
            recv_control(&mut socket).await,
            Payload::Welcome(_)
        ));
        let id = self
            .database
            .write(move |tx| {
                Ok(tx.query_row(
                    "UPDATE nodes SET supports_terminal = ?1 WHERE uuid = ?2 RETURNING id",
                    (terminal, uuid),
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        (id, socket)
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Value,
        login: &CreatedSession,
    ) -> (u16, Value) {
        let socket = request(self.port, method, path, body, Some(login)).await;
        response(socket).await
    }

    async fn create(&self, id: i64, kind: &str) -> TcpStream {
        request(
            self.port,
            "POST",
            &format!("/api/v1/servers/{id}/{kind}"),
            if kind == "terminal" {
                json!({"cols": 80, "rows": 24})
            } else {
                Value::Null
            },
            Some(&self.owner),
        )
        .await
    }

    async fn provision(&self, node_id: i64, control: &mut Socket, kind: &str) -> (String, Socket) {
        let post = self.create(node_id, kind).await;
        let open = recv_open(control).await;
        let node = self.data(&open.token).await.unwrap();
        let id = session_id(post).await;
        assert_ne!(id, open.token);
        (id, node)
    }
}

fn open_port(listeners: &Listeners) -> u16 {
    let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = addr.local_addr().unwrap().port();
    drop(addr);
    listeners.open_port(port).unwrap();
    port
}

async fn request(
    port: u16,
    method: &str,
    path: &str,
    body: Value,
    login: Option<&CreatedSession>,
) -> TcpStream {
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let mut headers = String::new();
    if let Some(login) = login {
        headers = format!(
            "Cookie: pikalot_session={}\r\nX-CSRF-Token: {}\r\n",
            login.token, login.session.csrf_token,
        );
    }
    let ip = login.map_or(WEB_IP, |session| session.session.ip.as_str());
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(
        format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Real-IP: {ip}\r\nConnection: close\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        ).as_bytes()
    ).await.unwrap();
    stream
}

async fn response(mut stream: TcpStream) -> (u16, Value) {
    let mut bytes = Vec::new();
    timeout(LIMIT, stream.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let reply = std::str::from_utf8(&bytes).unwrap();
    let (head, body) = reply.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(body).unwrap()
    };
    (status, body)
}

async fn session_id(post: TcpStream) -> String {
    let (status, body) = response(post).await;
    assert_eq!(status, 200, "{body}");
    body["data"]["session_id"].as_str().unwrap().to_owned()
}

async fn send_control(socket: &mut Socket, payload: Payload) {
    let encoded = Envelope {
        payload: Some(payload),
    }
    .encode_to_vec();
    socket.send(Wire::Binary(encoded.into())).await.unwrap();
}

async fn recv_control(socket: &mut Socket) -> Payload {
    let wire = frame(socket).await;
    let Wire::Binary(encoded) = wire else {
        panic!("控制连接收到非二进制帧")
    };
    Envelope::decode(encoded.as_ref()).unwrap().payload.unwrap()
}

async fn recv_open(socket: &mut Socket) -> OpenStream {
    let Payload::OpenStream(open) = recv_control(socket).await else {
        panic!("节点未收到 OpenStream")
    };
    assert!(!open.token.is_empty());
    assert!(open
        .token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    open
}

async fn frame(socket: &mut Socket) -> Wire {
    timeout(LIMIT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

async fn closed(socket: &mut Socket) {
    let result = timeout(LIMIT, socket.next()).await.expect("连接未关闭");
    assert!(matches!(
        result,
        Some(Ok(Wire::Close(_))) | Some(Err(_)) | None
    ));
}

#[tokio::test]
async fn terminal_and_files_forward_buffered_and_large_frames() {
    let app = App::start(Relays::default()).await;
    let (node_id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    for kind in ["terminal", "files"] {
        let pending = app.create(node_id, kind).await;
        let open = recv_open(&mut control).await;
        let terminal = kind == "terminal";
        assert_eq!(
            open.kind,
            if terminal {
                StreamKind::Terminal
            } else {
                StreamKind::File
            } as i32
        );
        assert_eq!(open.cols, terminal.then_some(80));
        assert_eq!(open.rows, terminal.then_some(24));
        let mut node = app.data(&open.token).await.unwrap();
        let id = session_id(pending).await;
        let early = Wire::Binary(Vec::from(b"early").into());
        node.send(early.clone()).await.unwrap();
        node.send(Wire::Text("early text".into())).await.unwrap();
        assert_eq!(
            app.data(&open.token).await.unwrap_err(),
            StatusCode::NOT_FOUND
        );
        let mut browser = app.browser(&id, kind, &app.owner).await.unwrap();
        assert_eq!(frame(&mut browser).await, early);
        assert_eq!(frame(&mut browser).await, Wire::Text("early text".into()));
        let text = Wire::Text("browser request".into());
        browser.send(text.clone()).await.unwrap();
        assert_eq!(frame(&mut node).await, text);
        if !terminal {
            let list = Wire::Text("x".repeat(FRAME_LIMIT + 1).into());
            node.send(list.clone()).await.unwrap();
            assert_eq!(frame(&mut browser).await, list);
            let chunk = Wire::Binary(vec![8; FRAME_LIMIT].into());
            for _ in 0..3 {
                browser.send(chunk.clone()).await.unwrap();
                assert_eq!(frame(&mut node).await, chunk);
                node.send(chunk.clone()).await.unwrap();
                assert_eq!(frame(&mut browser).await, chunk);
            }
            control.close(None).await.unwrap();
            closed(&mut control).await;
            browser.send(text.clone()).await.unwrap();
            assert_eq!(frame(&mut node).await, text);
            browser
                .send(Wire::Binary(vec![9; FRAME_LIMIT + 1].into()))
                .await
                .unwrap();
            closed(&mut node).await;
            closed(&mut browser).await;
        } else {
            node.close(None).await.unwrap();
            closed(&mut browser).await;
        }
        assert_eq!(
            app.browser(&id, kind, &app.owner).await.unwrap_err(),
            StatusCode::NOT_FOUND
        );
    }
    app.shutdown().await;
}

#[tokio::test]
async fn handshake_checks_permissions_origin_type_and_concurrent_claim() {
    let app = App::start(Relays::default()).await;
    let (node_id, mut control) = app
        .register("member", agent::master_protocol_version(), true)
        .await;
    let token = "legacy-member-relay-session";
    let csrf = "legacy-member-relay-csrf";
    let expires_at = NOW + 60_000;
    let member_id = app
        .database
        .write(move |tx| {
            let id = tx.query_row(
                "SELECT id FROM users WHERE username = 'member'",
                [],
                |row| row.get::<_, i64>(0),
            )?;
            tx.execute(
                "INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![account::hash_token(token), id, csrf, WEB_IP, expires_at],
            )?;
            Ok(id)
        })
        .await
        .unwrap();
    let legacy = CreatedSession {
        token: token.into(),
        session: SessionInfo {
            token_hash: account::hash_token(token),
            user: SessionUser {
                id: member_id,
                username: "member".into(),
                role: Role::Member,
            },
            csrf_token: csrf.into(),
            ip: WEB_IP.into(),
            expires_at,
        },
    };
    for kind in ["terminal", "files"] {
        let path = format!("/api/v1/servers/{node_id}/{kind}");
        let body = json!({"cols": 80, "rows": 24});
        let unauthed = request(app.port, "POST", &path, body.clone(), None).await;
        assert_eq!(response(unauthed).await.0, 401);
        assert_eq!(app.request("POST", &path, body, &legacy).await.0, 401);
        pikalot_core::waf::clear_token(&app.database, WEB_IP)
            .await
            .unwrap();
    }
    assert_eq!(
        app.data("wrong-token").await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    let (id, mut node) = app.provision(node_id, &mut control, "files").await;
    let url = format!("/api/v1/files/{id}/ws");
    let valid_origin = format!("http://127.0.0.1:{}", app.extra_port);
    for origin in [None, Some("http://example.com"), Some("http://127.0.0.1:1")] {
        let result = app
            .connect(app.extra_port, &url, WEB_IP, Some(&app.owner), origin)
            .await;
        assert_eq!(result.unwrap_err(), StatusCode::FORBIDDEN);
    }
    assert_eq!(
        app.connect(app.extra_port, &url, WEB_IP, None, Some(&valid_origin))
            .await
            .unwrap_err(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.browser(&id, "files", &legacy).await.unwrap_err(),
        StatusCode::UNAUTHORIZED
    );
    pikalot_core::waf::clear_token(&app.database, WEB_IP)
        .await
        .unwrap();
    assert_eq!(
        app.browser(&id, "files", &app.other).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.browser(&id, "terminal", &app.owner).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    let (a, b) = tokio::join!(
        app.browser(&id, "files", &app.owner),
        app.browser(&id, "files", &app.owner)
    );
    let mut browser = match (a, b) {
        (Ok(socket), Err(StatusCode::NOT_FOUND)) | (Err(StatusCode::NOT_FOUND), Ok(socket)) => {
            socket
        }
        result => panic!("应有且仅有一个握手成功: {result:?}"),
    };
    assert_eq!(
        app.browser(&id, "files", &app.owner).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    browser.close(None).await.unwrap();
    closed(&mut node).await;
    app.shutdown().await;
}

#[tokio::test]
async fn creation_errors_match_node_checks_and_stream_error() {
    let app = App::start(Relays::default()).await;
    let version = agent::master_protocol_version();
    let (mismatch, _control) = app.register("other", version + 1, true).await;
    let (status, body) = response(app.create(mismatch, "terminal").await).await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (409, Some("NODE_UNSUPPORTED"))
    );
    let (id, mut control) = app.register("owner", version, false).await;
    let (status, body) = response(app.create(id, "terminal").await).await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (409, Some("NODE_UNSUPPORTED"))
    );
    for (code, expected, status) in [
        (StreamErrorCode::StreamErrorDisabled, "NODE_DISABLED", 409),
        (
            StreamErrorCode::StreamErrorUnsupported,
            "NODE_UNSUPPORTED",
            409,
        ),
        (StreamErrorCode::StreamErrorFailed, "UPSTREAM_FAILED", 502),
    ] {
        let pending = app.create(id, "files").await;
        let open = recv_open(&mut control).await;
        send_control(
            &mut control,
            Payload::StreamError(StreamError {
                token: open.token.clone(),
                code: code.into(),
                detail: "模拟节点失败".into(),
            }),
        )
        .await;
        let (actual, body) = response(pending).await;
        assert_eq!(
            (actual, body["error"]["code"].as_str()),
            (status, Some(expected))
        );
        if code == StreamErrorCode::StreamErrorFailed {
            assert_eq!(body["error"]["detail"], "模拟节点失败");
        }
        assert_eq!(
            app.data(&open.token).await.unwrap_err(),
            StatusCode::NOT_FOUND
        );
    }
    control.close(None).await.unwrap();
    closed(&mut control).await;
    let (status, body) = response(app.create(id, "files").await).await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (409, Some("NODE_OFFLINE"))
    );
    app.shutdown().await;
}

#[tokio::test]
async fn token_and_pairing_deadlines_and_cancelled_post_reclaim_resources() {
    let defaults = Relays::default();
    assert_eq!(defaults.node_wait, Duration::from_secs(10));
    assert_eq!(defaults.browser_wait, Duration::from_secs(30));
    assert_eq!(defaults.token_ttl, Duration::from_secs(30));
    let app = App::start(Relays {
        node_wait: Duration::from_millis(500),
        token_ttl: Duration::from_millis(180),
        browser_wait: Duration::from_millis(180),
        ..defaults
    })
    .await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let pending = app.create(id, "files").await;
    let open = recv_open(&mut control).await;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    let (status, body) = response(pending).await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (504, Some("NODE_TIMEOUT"))
    );

    let (session, mut node) = app.provision(id, &mut control, "files").await;
    closed(&mut node).await;
    assert_eq!(
        app.browser(&session, "files", &app.owner)
            .await
            .unwrap_err(),
        StatusCode::NOT_FOUND
    );

    let pending = app.create(id, "files").await;
    let open = recv_open(&mut control).await;
    drop(pending);
    timeout(Duration::from_millis(175), async {
        while !app
            .hub
            .relays()
            .registry
            .lock()
            .unwrap()
            .sessions
            .is_empty()
        {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("HTTP 客户端断开后没有及时回收");
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

#[tokio::test]
async fn logout_reclaims_paired_unpaired_and_pending_creations() {
    let app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (paired, mut paired_node) = app.provision(id, &mut control, "files").await;
    let mut browser = app.browser(&paired, "files", &app.owner).await.unwrap();
    let (unpaired, mut unpaired_node) = app.provision(id, &mut control, "terminal").await;
    let post = app.create(id, "files").await;
    let open = recv_open(&mut control).await;

    assert_eq!(
        app.request("DELETE", "/api/v1/session", Value::Null, &app.owner)
            .await
            .0,
        204
    );
    let (status, reply) = response(post).await;
    assert_eq!(
        (status, reply["error"]["code"].as_str()),
        (401, Some("UNAUTHENTICATED"))
    );
    tokio::join!(
        closed(&mut paired_node),
        closed(&mut browser),
        closed(&mut unpaired_node)
    );
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    let renewed = login(&app.database, "owner", PASSWORD, WEB_IP, NOW)
        .await
        .unwrap();
    assert_eq!(
        app.browser(&unpaired, "terminal", &renewed)
            .await
            .unwrap_err(),
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

#[tokio::test]
async fn password_transaction_rollback_keeps_relay_and_commit_closes_it() {
    let app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (session, mut node) = app.provision(id, &mut control, "files").await;
    let mut browser = app.browser(&session, "files", &app.owner).await.unwrap();
    app.database
        .write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER abort_revocation BEFORE DELETE ON sessions
             BEGIN SELECT RAISE(ABORT, 'test rollback'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let change = json!({"old_password": PASSWORD, "new_password": "new-test-password"});
    assert_eq!(
        app.request("PATCH", "/api/v1/profile", change.clone(), &app.owner)
            .await
            .0,
        500
    );
    browser
        .send(Wire::Text("still active".into()))
        .await
        .unwrap();
    assert_eq!(frame(&mut node).await, Wire::Text("still active".into()));
    app.database
        .write(|tx| {
            tx.execute_batch("DROP TRIGGER abort_revocation")?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        app.request("PATCH", "/api/v1/profile", change, &app.owner)
            .await
            .0,
        204
    );
    tokio::join!(closed(&mut node), closed(&mut browser));
    app.shutdown().await;
}

#[tokio::test]
async fn direct_revocation_role_loss_user_deletion_and_expiry_close_relays() {
    let mut app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("member", agent::master_protocol_version(), true)
        .await;
    for operation in ["revoke", "demote", "expire", "delete"] {
        let (session, mut node) = app.provision(id, &mut control, "files").await;
        let mut browser = app.browser(&session, "files", &app.owner).await.unwrap();
        match operation {
            "revoke" => account::delete_session(&app.database, &app.owner.session.token_hash)
                .await
                .unwrap(),
            "demote" => app
                .database
                .write(|tx| {
                    tx.execute(
                        "UPDATE users SET role = 'member' WHERE username = 'owner'",
                        [],
                    )?;
                    Ok(())
                })
                .await
                .unwrap(),
            "expire" => app
                .clock
                .store(app.owner.session.expires_at, Ordering::SeqCst),
            "delete" => app
                .database
                .write(|tx| {
                    tx.execute("DELETE FROM users WHERE username = 'owner'", [])?;
                    Ok(())
                })
                .await
                .unwrap(),
            _ => unreachable!(),
        }
        tokio::join!(closed(&mut node), closed(&mut browser));
        if operation == "demote" {
            app.database
                .write(|tx| {
                    tx.execute(
                        "UPDATE users SET role = 'admin' WHERE username = 'owner'",
                        [],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
        }
        if operation == "expire" {
            app.clock.store(NOW, Ordering::SeqCst);
        }
        if operation != "delete" {
            app.owner = login(&app.database, "owner", PASSWORD, WEB_IP, NOW)
                .await
                .unwrap();
        }
    }
    app.shutdown().await;
}

#[tokio::test]
async fn node_delete_rolls_back_or_reclaims_pending_and_paired_relays() {
    let app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (session, mut node) = app.provision(id, &mut control, "files").await;
    let mut browser = app.browser(&session, "files", &app.owner).await.unwrap();
    let path = "/api/v1/servers/batch-delete";
    assert_eq!(
        app.request("POST", path, json!({"ids":[id, id + 1000]}), &app.owner)
            .await
            .0,
        404
    );
    node.send(Wire::Text("retained".into())).await.unwrap();
    assert_eq!(frame(&mut browser).await, Wire::Text("retained".into()));

    let post = app.create(id, "terminal").await;
    let open = recv_open(&mut control).await;
    assert_eq!(
        app.request("POST", path, json!({"ids":[id]}), &app.owner)
            .await
            .0,
        204
    );
    let (status, reply) = response(post).await;
    assert_eq!(
        (status, reply["error"]["code"].as_str()),
        (409, Some("NODE_OFFLINE"))
    );
    tokio::join!(closed(&mut node), closed(&mut browser));
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

#[tokio::test]
async fn blocking_either_endpoint_reclaims_both_and_denies_new_handshakes() {
    let app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    for ip in [DATA_IP, WEB_IP] {
        let (session, mut node) = app.provision(id, &mut control, "terminal").await;
        let mut browser = app.browser(&session, "terminal", &app.owner).await.unwrap();
        assert_eq!(
            app.request(
                "POST",
                "/api/v1/online-users/batch-block",
                json!({"ips":[ip]}),
                &app.other
            )
            .await
            .0,
            204
        );
        tokio::join!(closed(&mut node), closed(&mut browser));
        if ip == DATA_IP {
            assert_eq!(
                app.data("blocked-token").await.unwrap_err(),
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                app.request(
                    "POST",
                    "/api/v1/waf/batch-unblock",
                    json!({"ips":[ip]}),
                    &app.other
                )
                .await
                .0,
                204
            );
        } else {
            assert_eq!(
                app.browser(&session, "terminal", &app.owner)
                    .await
                    .unwrap_err(),
                StatusCode::FORBIDDEN
            );
        }
    }
    app.shutdown().await;
}

#[tokio::test]
async fn closing_listening_port_and_shutdown_reclaim_relays() {
    let mut app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (session, mut node) = app.provision(id, &mut control, "files").await;
    let mut browser = app.browser(&session, "files", &app.owner).await.unwrap();
    // 确认已配对后，关闭创建请求及控制连接所在端口，数据连接继续转发。
    browser
        .send(Wire::Text("before close".into()))
        .await
        .unwrap();
    assert_eq!(frame(&mut node).await, Wire::Text("before close".into()));
    app.listeners.close_port(app.port).await.unwrap();
    closed(&mut control).await;
    browser
        .send(Wire::Text("after close".into()))
        .await
        .unwrap();
    assert_eq!(frame(&mut node).await, Wire::Text("after close".into()));

    app.listeners.close_port(app.extra_port).await.unwrap();
    tokio::join!(closed(&mut node), closed(&mut browser));

    app.port = open_port(&app.listeners);
    app.extra_port = open_port(&app.listeners);
    let (_, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (session, mut node) = app.provision(id, &mut control, "terminal").await;
    let mut browser = app.browser(&session, "terminal", &app.owner).await.unwrap();
    let (_, mut waiting) = app.provision(id, &mut control, "files").await;
    app.hub.disconnect_port(app.extra_port);
    tokio::join!(
        closed(&mut node),
        closed(&mut browser),
        closed(&mut waiting)
    );

    let (session, mut node) = app.provision(id, &mut control, "terminal").await;
    let mut browser = app.browser(&session, "terminal", &app.owner).await.unwrap();
    let post = app.create(id, "files").await;
    let open = recv_open(&mut control).await;
    timeout(LIMIT, app.hub.shutdown()).await.unwrap();
    assert_eq!(response(post).await.0, 409);
    tokio::join!(closed(&mut node), closed(&mut browser));
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

#[tokio::test]
async fn starting_uninstall_cancels_existing_and_pending_relays() {
    use pikalot_protocol::{UninstallResult, UninstallStatus};

    let app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (session, mut node) = app.provision(id, &mut control, "files").await;
    let mut browser = app.browser(&session, "files", &app.owner).await.unwrap();
    let post = app.create(id, "terminal").await;
    let open = recv_open(&mut control).await;
    let removal = request(
        app.port,
        "POST",
        "/api/v1/servers/batch-delete",
        json!({"ids":[id], "uninstall":true}),
        Some(&app.owner),
    )
    .await;
    let Payload::Uninstall(command) = recv_control(&mut control).await else {
        panic!("节点未收到 Uninstall")
    };
    tokio::join!(closed(&mut node), closed(&mut browser));
    assert_eq!(response(post).await.0, 409);
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );

    send_control(
        &mut control,
        Payload::UninstallResult(UninstallResult {
            request_id: command.request_id,
            status: UninstallStatus::Failed.into(),
            error: "模拟卸载失败".into(),
        }),
    )
    .await;
    assert_eq!(response(removal).await.0, 200);
    let (_, mut node) = app.provision(id, &mut control, "terminal").await;
    node.close(None).await.unwrap();
    app.shutdown().await;
}

#[tokio::test]
async fn concurrent_pairing_and_logout_cannot_leave_an_active_relay() {
    let app = App::start(Relays::default()).await;
    let (id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (session, mut node) = app.provision(id, &mut control, "files").await;
    let (socket, logout) = tokio::join!(
        app.browser(&session, "files", &app.owner),
        app.request("DELETE", "/api/v1/session", Value::Null, &app.owner)
    );
    assert_eq!(logout.0, 204);
    closed(&mut node).await;
    match socket {
        Ok(mut socket) => closed(&mut socket).await,
        Err(status) => assert!(matches!(
            status,
            StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND
        )),
    }
    assert!(app
        .hub
        .relays()
        .registry
        .lock()
        .unwrap()
        .sessions
        .is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn oversized_terminal_message_closes_relay() {
    oversized_node_message_closes_relay("terminal", Wire::Text("x".repeat(FRAME_LIMIT + 1).into()))
        .await;
}

#[tokio::test]
async fn oversized_file_binary_message_closes_relay() {
    oversized_node_message_closes_relay("files", Wire::Binary(vec![0; FRAME_LIMIT + 1].into()))
        .await;
}

async fn oversized_node_message_closes_relay(kind: &str, oversized: Wire) {
    let app = App::start(Relays::default()).await;
    let (node_id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    for paired in [false, true] {
        let (id, mut node) = app.provision(node_id, &mut control, kind).await;
        let mut browser = if paired {
            let mut browser = app.browser(&id, kind, &app.owner).await.unwrap();
            let ping = Wire::Text("ready".into());
            browser.send(ping.clone()).await.unwrap();
            assert_eq!(frame(&mut node).await, ping);
            Some(browser)
        } else {
            None
        };

        // 解码器可能在写完消息前关闭已超限的连接。
        let _ = node.send(oversized.clone()).await;
        closed(&mut node).await;
        if let Some(browser) = &mut browser {
            closed(browser).await;
        }
        assert_eq!(
            app.browser(&id, kind, &app.owner).await.unwrap_err(),
            StatusCode::NOT_FOUND
        );
    }
    app.shutdown().await;
}

mod p5_tokens;

mod p5_nat;
