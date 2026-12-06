use super::*;
use crate::service::{
    agent::{self, AgentConfig},
    http::ClientIp,
    listeners::{LocalPort, PortClosing},
};
use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use futures_util::{SinkExt, StreamExt};
use pikalot_core::{
    account::{self, CreatedSession},
    storage::{initialize, migrations, Database, InitOptions, MAIN_DB_FILENAME},
};
use pikalot_protocol::{
    ConfigData, ConfigErrorCode, ConfigSetResult, ConfigViewData, Envelope, Hello,
};
use prost::Message;
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{net::TcpListener, task::JoinHandle, time::timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const IP: &str = "192.0.2.1";
const NOW: i64 = 1_000_000;
const SHORT_WAIT: Duration = Duration::from_secs(3);

struct TestServer {
    addr: SocketAddr,
    db: Arc<Database>,
    hub: AgentHub,
    router: Router,
    admin: CreatedSession,
    secret: String,
    closing: CancellationToken,
    task: JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl TestServer {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MAIN_DB_FILENAME);
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:8008",
                agent_tls: false,
                site_name: "测试站点",
                admin_user: "admin",
                password: Some("adminpass"),
            },
        )
        .unwrap();
        let db = Arc::new(Database::open(path).unwrap());
        let member_hash = account::hash_password("memberpass").unwrap();
        db.write(move |tx| {
            tx.execute(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (2, 'member', ?1, 'member', 'member-config-test-secret')",
                [member_hash],
            )?;
            tx.execute(
                "INSERT INTO nodes (id, uuid, owner_id, name)
                 VALUES (1, '550e8400-e29b-41d4-a716-446655440001', 1, '节点一'),
                        (2, '550e8400-e29b-41d4-a716-446655440002', 2, '节点二')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let secret = db
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT agent_secret FROM users WHERE id = 1", [], |row| {
                        row.get(0)
                    })?,
                )
            })
            .await
            .unwrap();
        let admin = account::login(&db, "admin", "adminpass", IP, NOW)
            .await
            .unwrap();
        assert!(account::login(&db, "member", "memberpass", IP, NOW)
            .await
            .is_err());
        let hub = AgentHub::with_config(
            db.clone(),
            AgentConfig {
                master_protocol_version: 2,
                config_view_timeout: Some(Duration::from_millis(300)),
                ..AgentConfig::default()
            },
            Arc::new(|| NOW),
        );
        hub.load_from_db().await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let closing = CancellationToken::new();
        let client_ip = ClientIp(IP.parse().unwrap());
        let ws = agent::mount(Router::new())
            .layer(Extension(hub.clone()))
            .layer(Extension(client_ip))
            .layer(Extension(LocalPort(addr.port())))
            .layer(Extension(PortClosing(closing.clone())));
        let task = tokio::spawn(async move { axum::serve(listener, ws).await.unwrap() });
        let router = mount(Router::new())
            .layer(Extension(hub.clone()))
            .layer(Extension(client_ip))
            .layer(Extension(AuthContext::with_clock(
                db.clone(),
                Arc::new(|| NOW),
            )));
        Self {
            addr,
            db,
            hub,
            router,
            admin,
            secret,
            closing,
            task,
            _dir: dir,
        }
    }

    async fn connect(&self, id: i64, version: u32) -> FakeAgent {
        let (ws, _) = connect_async(format!("ws://{}/agent/v1/ws", self.addr))
            .await
            .unwrap();
        let mut agent = FakeAgent(ws);
        agent
            .send(Payload::Hello(Hello {
                protocol_version: version,
                agent_version: "0.1.0".into(),
                os: "linux".into(),
                arch: "x86_64".into(),
                secret: if id == 2 {
                    "member-config-test-secret".into()
                } else {
                    self.secret.clone()
                },
                uuid: format!("550e8400-e29b-41d4-a716-44665544{id:04}"),
                server_address: "example.com:8008".into(),
                ..Hello::default()
            }))
            .await;
        assert!(matches!(agent.recv().await, Payload::Welcome(_)));
        agent
    }

    async fn request(
        &self,
        session: &CreatedSession,
        method: &str,
        path: &str,
        value: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("cookie", format!("pikalot_session={}", session.token))
            .header("x-csrf-token", &session.session.csrf_token)
            .header("content-type", "application/json")
            .body(Body::from(value.to_string()))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    async fn flags(&self, id: i64) -> (bool, bool) {
        let force = self
            .hub
            .node_report(id)
            .and_then(|report| report.force_update_disabled)
            == Some(true);
        let remote = self
            .db
            .read(move |conn| {
                Ok(conn.query_row(
                    "SELECT remote_uninstall_disabled FROM nodes WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        (force, remote)
    }

    async fn shutdown(self) {
        self.closing.cancel();
        self.hub.shutdown().await;
        self.task.abort();
    }
}

struct FakeAgent(
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
);

impl FakeAgent {
    async fn recv(&mut self) -> Payload {
        let frame = timeout(SHORT_WAIT, self.0.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let WsMessage::Binary(bytes) = frame else {
            panic!("预期二进制帧")
        };
        Envelope::decode(bytes.as_ref()).unwrap().payload.unwrap()
    }

    async fn send(&mut self, payload: Payload) {
        let bytes = Envelope {
            payload: Some(payload),
        }
        .encode_to_vec();
        self.0.send(WsMessage::Binary(bytes.into())).await.unwrap();
    }

    async fn config_get(&mut self) -> u64 {
        let Payload::ConfigGet(get) = self.recv().await else {
            panic!("预期 ConfigGet")
        };
        get.request_id
    }

    async fn config_set(&mut self) -> ConfigSet {
        let Payload::ConfigSet(set) = self.recv().await else {
            panic!("预期 ConfigSet")
        };
        set
    }

    async fn data(&mut self, request_id: u64, config: NodeConfig) {
        self.send(Payload::ConfigData(ConfigData {
            request_id,
            config: Some(config),
            ..ConfigData::default()
        }))
        .await;
    }

    async fn saved(&mut self, request_id: u64, error: Option<&str>) {
        self.send(Payload::ConfigSetResult(ConfigSetResult {
            request_id,
            success: error.is_none(),
            error: error.unwrap_or_default().into(),
        }))
        .await;
    }
}

fn config() -> NodeConfig {
    NodeConfig {
        report_interval_secs: 1,
        ip_report_period_secs: 30,
        disk_allowlist: vec!["/data".into()],
        nic_allowlist: [("eth0".into(), false)].into(),
        disable_command_execute: true,
        ..NodeConfig::default()
    }
}

const SINGLE: &str = "/api/v1/servers/1/config";
const BATCH: &str = "/api/v1/servers/batch-config";

#[tokio::test]
async fn config_view_returns_text_errors_and_timeout() {
    let server = TestServer::start().await;
    let path = "/api/v1/servers/1/config-view";
    let (status, body) = server
        .request(&server.admin, "GET", path, Value::Null)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "NODE_OFFLINE");

    let mut agent = server.connect(1, 2).await;
    let (response, ()) = tokio::join!(
        server.request(&server.admin, "GET", path, Value::Null),
        async {
            let Payload::ConfigView(view) = agent.recv().await else {
                panic!("预期 ConfigView")
            };
            agent
                .send(Payload::ConfigViewData(ConfigViewData {
                    request_id: view.request_id + 1,
                    text: "错误请求".into(),
                    error: String::new(),
                }))
                .await;
            agent
                .send(Payload::ConfigViewData(ConfigViewData {
                    request_id: view.request_id,
                    text: "secret = ******".into(),
                    error: String::new(),
                }))
                .await;
        },
    );
    assert_eq!(
        response,
        (StatusCode::OK, json!({"data":{"text":"secret = ******"}}))
    );

    let ((status, body), ()) = tokio::join!(
        server.request(&server.admin, "GET", path, Value::Null),
        async {
            let Payload::ConfigView(view) = agent.recv().await else {
                panic!("预期 ConfigView")
            };
            agent
                .send(Payload::ConfigViewData(ConfigViewData {
                    request_id: view.request_id,
                    text: String::new(),
                    error: "读取失败：权限不足".into(),
                }))
                .await;
        },
    );
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "UPSTREAM_FAILED");
    assert_eq!(body["error"]["detail"], "读取失败：权限不足");

    let ((status, body), ()) = tokio::join!(
        server.request(&server.admin, "GET", path, Value::Null),
        async {
            assert!(matches!(agent.recv().await, Payload::ConfigView(_)));
        },
    );
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(body["error"]["code"], "NODE_TIMEOUT");
    server.shutdown().await;
}

#[tokio::test]
async fn reads_and_writes_config_and_persists_flags_after_save() {
    let server = TestServer::start().await;
    let mut agent = server.connect(1, 2).await;
    let read_config = config();
    let (response, ()) = tokio::join!(
        server.request(&server.admin, "GET", SINGLE, Value::Null),
        async {
            let id = agent.config_get().await;
            agent.data(id, read_config.clone()).await;
        },
    );
    assert_eq!(
        response,
        (
            StatusCode::OK,
            json!({"data": {
                "report_interval_secs": 1, "ip_report_period_secs": 30,
                "disk_allowlist": ["/data"], "nic_allowlist": {"eth0": false},
                "disable_auto_update": false, "disable_command_execute": true,
                "disable_force_update": false, "disable_probe": false,
                "disable_remote_uninstall": false, "temperature": false,
                "skip_connection_count": false, "skip_process_count": false, "debug": false,
                "update_channel": "default", "default_update_channel": "stable"
            }})
        )
    );

    let target = NodeConfig {
        disable_force_update: true,
        disable_remote_uninstall: true,
        ..read_config
    };
    let (response, ()) = tokio::join!(
        server.request(&server.admin, "PUT", SINGLE, config_json(target.clone())),
        async {
            let set = agent.config_set().await;
            assert_eq!(set.config, Some(target));
            assert_eq!(server.flags(1).await, (false, false));
            agent.saved(set.request_id, None).await;
        },
    );
    assert_eq!(response, (StatusCode::NO_CONTENT, Value::Null));
    assert_eq!(server.flags(1).await, (true, true));
    server.shutdown().await;
}

#[tokio::test]
async fn accepts_different_protocol_versions_and_rejects_invalid_requests() {
    let server = TestServer::start().await;
    let (status, body) = server
        .request(&server.admin, "GET", SINGLE, Value::Null)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "NODE_OFFLINE");

    let mut agent = server.connect(1, 1).await;
    let (response, ()) = tokio::join!(
        server.request(&server.admin, "GET", SINGLE, Value::Null),
        async {
            let id = agent.config_get().await;
            agent.data(id, config()).await;
        }
    );
    assert_eq!(response.0, StatusCode::OK);

    let mut invalid = config_json(config());
    invalid["report_interval_secs"] = json!(5);
    invalid["ip_report_period_secs"] = json!(29);
    invalid["disk_allowlist"] = json!(["/data", false]);
    invalid["nic_allowlist"] = json!([]);
    let (status, body) = server.request(&server.admin, "PUT", SINGLE, invalid).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["fields"],
        json!({
            "report_interval_secs":"invalid", "ip_report_period_secs":"invalid",
            "disk_allowlist.1":"invalid", "nic_allowlist":"invalid"
        })
    );
    for (patch, expected) in [
        (json!({}), json!({"config":"required"})),
        (
            json!({"nic_allowlist":{"eth0":"true"}, "debug":null}),
            json!({
                "config.nic_allowlist.eth0":"invalid", "config.debug":"invalid"
            }),
        ),
    ] {
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                BATCH,
                json!({"ids":[1], "config":patch}),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["fields"], expected);
    }
    server.shutdown().await;
}

#[tokio::test]
async fn returns_node_errors_verbatim_and_preserves_flags_on_save_failure() {
    let server = TestServer::start().await;
    let mut agent = server.connect(1, 2).await;
    let ((status, body), ()) = tokio::join!(
        server.request(&server.admin, "GET", SINGLE, Value::Null),
        async {
            let request_id = agent.config_get().await;
            agent
                .send(Payload::ConfigData(ConfigData {
                    request_id,
                    config: None,
                    error_code: Some(ConfigErrorCode::ConfigErrorFailed as i32),
                    error: Some("read: 权限不足".into()),
                }))
                .await;
        },
    );
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "UPSTREAM_FAILED");
    assert_eq!(body["error"]["detail"], "read: 权限不足");

    let mut value = config_json(config());
    value["disable_force_update"] = json!(true);
    value["disable_remote_uninstall"] = json!(true);
    let ((status, body), ()) =
        tokio::join!(server.request(&server.admin, "PUT", SINGLE, value), async {
            let set = agent.config_set().await;
            agent.saved(set.request_id, Some("save: 磁盘已满")).await;
        },);
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "UPSTREAM_FAILED");
    assert_eq!(body["error"]["detail"], "save: 磁盘已满");
    assert_eq!(server.flags(1).await, (false, false));
    server.shutdown().await;
}

#[tokio::test]
async fn batch_merges_concurrently_and_ignores_results_from_other_nodes_or_requests() {
    let server = TestServer::start().await;
    let mut stalled = server.connect(1, 2).await;
    let mut ready = server.connect(2, 2).await;
    let ((status, body), ()) = tokio::join!(
        server.request(&server.admin, "POST", BATCH, json!({
            "ids":[1,2,1],
            "config": {"disable_force_update":true, "disable_remote_uninstall":true, "disk_allowlist":[]}
        })),
        async {
            let stalled_id = stalled.config_get().await;
            let ready_id = ready.config_get().await;
            assert_ne!(stalled_id, ready_id);
            ready.data(stalled_id, config()).await;
            stalled.data(ready_id, config()).await;
            ready.data(ready_id, config()).await;
            let set = ready.config_set().await;
            assert_eq!(set.config, Some(NodeConfig {
                disable_force_update: true, disable_remote_uninstall: true,
                disk_allowlist: vec![], ..config()
            }));
            ready.saved(set.request_id, None).await;
            timeout(SHORT_WAIT, async {
                while server.flags(2).await != (true, true) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }).await.unwrap();
        },
    );
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["data"]["results"],
        json!([
            {"id":1,"ok":false,"code":"NODE_TIMEOUT"}, {"id":2,"ok":true}
        ])
    );
    assert_eq!(server.flags(1).await, (false, false));
    server.shutdown().await;
}
