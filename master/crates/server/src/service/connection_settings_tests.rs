use super::*;
use crate::service::{
    account::{self, AuthContext, Clock, SESSION_COOKIE_NAME},
    agent::{self, AgentConfig, AgentHub},
    http::{self, ClientIps, IpSource},
    listeners::Listeners,
    node_config,
    node_removal::{self, NodeRemovalService},
    server_management,
    snapshot::SnapshotStore,
};
use futures_util::{SinkExt, StreamExt};
use pikalot_core::{
    account as core_account, connection_migration as core_mig,
    storage::{initialize, migrations, Database, InitOptions, MAIN_DB_FILENAME},
};
use pikalot_protocol::{
    envelope::Payload, ConfigViewData, EndpointResult, Envelope, Hello, UninstallResult,
    UninstallStatus,
};
use prost::Message as _;
use serde_json::{json, Value};
use std::{
    net::{Ipv4Addr, TcpListener as StdTcpListener},
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_tungstenite::{
    connect_async, tungstenite::Message as WsMessage, MaybeTlsStream, WebSocketStream,
};

type WsClient = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn pick_free_port() -> u16 {
    let listener = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap().port()
}

struct TestInstance {
    db: Arc<Database>,
    hub: AgentHub,
    listeners: Listeners,
    migration: ConnectionMigrationService,
    removal: NodeRemovalService,
    clock: Arc<AtomicI64>,
    admin_cookie: String,
    admin_csrf: String,
    admin_secret: String,
}

impl TestInstance {
    async fn start(path: std::path::PathBuf, initial_now_ms: i64) -> Self {
        let db = Arc::new(Database::open(path).unwrap());
        let clock_val = Arc::new(AtomicI64::new(initial_now_ms));
        let clock: Clock = {
            let c = Arc::clone(&clock_val);
            Arc::new(move || c.load(Ordering::SeqCst))
        };
        let agent_cfg = AgentConfig {
            write_timeout: Duration::from_secs(2),
            endpoint_switch_timeout: Some(Duration::from_millis(750)),
            ..AgentConfig::default()
        };
        let hub = AgentHub::with_config(db.clone(), agent_cfg, Arc::clone(&clock));
        hub.load_from_db().await.unwrap();

        let listeners = Listeners::new();
        let migration = ConnectionMigrationService::new(db.clone(), hub.clone(), listeners.clone());
        hub.register_migration_handler(migration.handler());
        let removal = NodeRemovalService::new(db.clone(), hub.clone());
        hub.register_uninstall_handler(removal.handler());

        let router = http::finish(
            server_management::mount(node_config::mount(mount(node_removal::mount(
                agent::mount(account::mount(http::routes())),
            ))))
            .layer(Extension(SnapshotStore::new(db.clone(), hub.clone(), 3)))
            .layer(Extension(hub.clone()))
            .layer(Extension(migration.clone()))
            .layer(Extension(removal.clone())),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(AuthContext::with_clock(
            db.clone(),
            Arc::clone(&clock),
        )));
        listeners.set_router(router);

        let (panel_port, old_ports) = core_mig::load_startup_ports(&db).await.unwrap();
        listeners.open_port(panel_port).unwrap();
        for old_port in old_ports {
            listeners.open_port(old_port).unwrap();
        }

        let admin_login =
            core_account::login(&db, "admin", "adminpass", "127.0.0.1", initial_now_ms)
                .await
                .unwrap();
        assert!(
            core_account::login(&db, "member", "adminpass", "127.0.0.1", initial_now_ms)
                .await
                .is_err()
        );
        let admin_secret: String = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT agent_secret FROM users WHERE username = 'admin'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();

        Self {
            db,
            hub,
            listeners,
            migration,
            removal,
            clock: clock_val,
            admin_cookie: format!("{SESSION_COOKIE_NAME}={}", admin_login.token),
            admin_csrf: admin_login.session.csrf_token,
            admin_secret,
        }
    }

    async fn shutdown(self) {
        self.listeners.shutdown().await.unwrap();
        self.hub.shutdown().await;
        self.migration.shutdown().await;
        self.removal.shutdown().await;
        drop(self.listeners);
        drop(self.migration);
        drop(self.removal);
        drop(self.hub);
        Arc::into_inner(self.db)
            .expect("停机后不应有残留数据库引用")
            .close()
            .await
            .unwrap();
    }
}

async fn init_test_db(panel_port: u16) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(MAIN_DB_FILENAME);
    let addr = format!("127.0.0.1:{panel_port}");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port,
            agent_address: &addr,
            agent_tls: false,
            site_name: "Test",
            admin_user: "admin",
            password: Some("adminpass"),
        },
    )
    .unwrap();

    // 新增普通成员账号供权限测试（复用 admin 的密码哈希）
    let db = Database::open(path.clone()).unwrap();
    db.write(move |tx| {
        tx.execute(
            "INSERT INTO users (username, password_hash, role, agent_secret)
             SELECT 'member', password_hash, 'member', 'membersecret12345678901234567890'
             FROM users WHERE username = 'admin'",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    db.close().await.unwrap();
    (dir, path)
}

async fn http_request(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let body_bytes = body.unwrap_or("").as_bytes();
    let mut req =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).await.unwrap();
    }
    stream.flush().await.unwrap();

    let mut raw = Vec::new();
    timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
        .await
        .expect("读取 HTTP 响应超时")
        .unwrap();
    let text = String::from_utf8(raw).unwrap();
    let (head, body_part) = text.split_once("\r\n\r\n").expect("完整 HTTP 响应");
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    (status, body_part.to_owned())
}

async fn admin_json(
    inst: &TestInstance,
    port: u16,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let body_str = body.map(|v| v.to_string());
    let (status, text) = http_request(
        port,
        method,
        path,
        &[
            ("Cookie", &inst.admin_cookie),
            ("X-CSRF-Token", &inst.admin_csrf),
        ],
        body_str.as_deref(),
    )
    .await;
    let json = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    (status, json)
}

async fn assert_port_closed(port: u16) {
    let connected = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;
    assert!(connected.is_err(), "端口 {port} 应已关闭且不可连接");
}

async fn connect_agent(
    port: u16,
    secret: &str,
    uuid: &str,
    server_address: &str,
    tls: bool,
    probe: bool,
) -> WsClient {
    let url = format!("ws://127.0.0.1:{port}/agent/v1/ws");
    let (mut ws, _) = connect_async(&url).await.unwrap();
    let hello = Envelope {
        payload: Some(Payload::Hello(Hello {
            protocol_version: agent::master_protocol_version(),
            agent_version: "0.1.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            secret: secret.into(),
            uuid: uuid.into(),
            server_address: server_address.into(),
            tls,
            force_update_disabled: false,
            remote_uninstall_disabled: false,
            probe,
        })),
    };
    ws.send(WsMessage::Binary(hello.encode_to_vec().into()))
        .await
        .unwrap();
    let frame = timeout(Duration::from_secs(3), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let WsMessage::Binary(bytes) = frame else {
        panic!("期望 Welcome 二进制帧");
    };
    let env = Envelope::decode(bytes.as_ref()).unwrap();
    assert!(matches!(env.payload, Some(Payload::Welcome(_))));
    ws
}

async fn recv_switch_endpoint(ws: &mut WsClient) -> SwitchEndpoint {
    let frame = timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("等待 SwitchEndpoint 超时")
        .unwrap()
        .unwrap();
    let WsMessage::Binary(bytes) = frame else {
        panic!("期望 SwitchEndpoint 二进制帧");
    };
    let env = Envelope::decode(bytes.as_ref()).unwrap();
    match env.payload {
        Some(Payload::SwitchEndpoint(cmd)) => cmd,
        other => panic!("期望 SwitchEndpoint，实际收到: {other:?}"),
    }
}

async fn send_endpoint_result(ws: &mut WsClient, seq: u64, success: bool, error: &str) {
    send_switch_result(ws, seq, None, success, error).await;
}

async fn send_switch_result(
    ws: &mut WsClient,
    seq: u64,
    request_id: Option<u64>,
    success: bool,
    error: &str,
) {
    let env = Envelope {
        payload: Some(Payload::EndpointResult(EndpointResult {
            seq,
            success,
            error: error.into(),
            request_id,
        })),
    };
    ws.send(WsMessage::Binary(env.encode_to_vec().into()))
        .await
        .unwrap();
}

async fn wait_for_agent_pong(ws: &mut WsClient) {
    let probe = b"migration-check".to_vec();
    ws.send(WsMessage::Ping(probe.clone().into()))
        .await
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while let Some(message) = ws.next().await {
            if matches!(message.unwrap(), WsMessage::Pong(payload) if payload.as_ref() == probe) {
                return;
            }
        }
        panic!("节点连接在回复 Pong 前关闭");
    })
    .await
    .unwrap();
}

async fn wait_ws_closed(ws: &mut WsClient) {
    let closed = timeout(Duration::from_secs(3), async {
        while let Some(item) = ws.next().await {
            match item {
                Ok(WsMessage::Close(_)) | Err(_) => return true,
                Ok(_) => {}
            }
        }
        true
    })
    .await
    .unwrap_or(false);
    assert!(closed, "连接应在关闭端口后断开");
}

#[tokio::test]
async fn single_node_endpoint_switch_validates_correlates_and_saves_only_on_success() {
    let port = pick_free_port();
    let (_dir, path) = init_test_db(port).await;
    let inst = TestInstance::start(path, 1_000_000).await;
    let uuid = "00000000-0000-4000-8000-000000000031";
    let mut ws = connect_agent(
        port,
        &inst.admin_secret,
        uuid,
        "old.example.com:443",
        true,
        false,
    )
    .await;
    wait_for_agent_pong(&mut ws).await;
    let node_id: i64 = inst
        .db
        .read(move |conn| {
            Ok(
                conn.query_row("SELECT id FROM nodes WHERE uuid = ?1", [uuid], |row| {
                    row.get(0)
                })?,
            )
        })
        .await
        .unwrap();
    let path = format!("/api/v1/servers/{node_id}");
    let patch = |body| admin_json(&inst, port, "PATCH", &path, Some(body));
    let request = || json!({"master_address": "new.example.com:443", "weight": 42});
    let weight = || {
        inst.db.read(move |conn| {
            Ok(
                conn.query_row("SELECT weight FROM nodes WHERE id = ?1", [node_id], |row| {
                    row.get::<_, i64>(0)
                })?,
            )
        })
    };

    for body in [
        json!({"master_address": "example.com:0", "weight": 42}),
        json!({"master_address": "new.example.com:443", "weight": "invalid"}),
    ] {
        assert_eq!(patch(body).await.0, 422);
    }
    assert_eq!(weight().await.unwrap(), 0);
    let (status, unchanged_address) = patch(json!({
        "master_address": "OLD.example.com:0443", "weight": 7
    }))
    .await;
    assert_eq!(status, 200);
    assert_eq!(unchanged_address["data"]["weight"], 7);
    assert!(timeout(Duration::from_millis(30), ws.next()).await.is_err());

    inst.db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO endpoint_migration
             (id, seq, panel_port, agent_address, agent_tls, started_at)
             VALUES (1, 9, ?1, 'batch.example.com:443', 1, 1000000)",
                [port],
            )?;
            tx.execute(
                "INSERT INTO endpoint_migration_nodes (node_id, seq, dispatched_at)
             VALUES (?1, 9, 1000000)",
                [node_id],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let (failed, first_id) = tokio::join!(patch(request()), async {
        let command = recv_switch_endpoint(&mut ws).await;
        assert_eq!(command.seq, 9);
        assert_eq!(command.address, "new.example.com:443");
        assert!(command.tls);
        assert_eq!(command.timeout_secs, Some(3));
        let request_id = command.request_id.unwrap();
        assert_ne!(request_id, 0);
        let (status, body) = patch(request()).await;
        assert_eq!(status, 409);
        assert_eq!(body["error"]["code"], "CONFLICT");
        send_switch_result(
            &mut ws,
            command.seq,
            Some(request_id),
            false,
            "连接拒绝\n原文",
        )
        .await;
        request_id
    });
    assert_eq!(failed.0, 502);
    assert_eq!(failed.1["error"]["code"], "UPSTREAM_FAILED");
    assert_eq!(failed.1["error"]["detail"], "连接拒绝\n原文");
    assert_eq!(weight().await.unwrap(), 7);

    let ((status, body), timed_out) = tokio::join!(patch(request()), recv_switch_endpoint(&mut ws));
    assert_eq!(status, 504);
    assert_eq!(body["error"]["code"], "NODE_TIMEOUT");
    assert_eq!(weight().await.unwrap(), 7);
    assert_ne!(timed_out.request_id, Some(first_id));

    let ((status, body), ()) = tokio::join!(patch(request()), async {
        let command = recv_switch_endpoint(&mut ws).await;
        assert_ne!(command.request_id, timed_out.request_id);
        send_switch_result(
            &mut ws,
            timed_out.seq,
            timed_out.request_id,
            false,
            "迟到结果",
        )
        .await;
        wait_for_agent_pong(&mut ws).await;
        let migration = core_mig::load_status(&inst.db, inst.hub.now_ms())
            .await
            .unwrap()
            .migration
            .unwrap();
        assert!(migration.pending.is_empty());
        send_endpoint_result(&mut ws, command.seq, false, "批量结果").await;
        wait_for_agent_pong(&mut ws).await;
        let migration = core_mig::load_status(&inst.db, inst.hub.now_ms())
            .await
            .unwrap()
            .migration
            .unwrap();
        assert_eq!(migration.pending[0].detail.as_deref(), Some("批量结果"));
        send_switch_result(&mut ws, command.seq, command.request_id, true, "").await;
        ws.close(None).await.unwrap();
    });
    assert_eq!(status, 200);
    assert_eq!(body["data"]["weight"], 42);
    assert_eq!(weight().await.unwrap(), 42);

    let mut ws = connect_agent(
        port,
        &inst.admin_secret,
        uuid,
        "batch.example.com:443",
        true,
        false,
    )
    .await;
    wait_for_agent_pong(&mut ws).await;
    let ((status, body), ()) = tokio::join!(patch(request()), async {
        recv_switch_endpoint(&mut ws).await;
        ws.close(None).await.unwrap();
    });
    assert_eq!(status, 409);
    assert_eq!(body["error"]["code"], "NODE_OFFLINE");
    let (status, body) = patch(request()).await;
    assert_eq!(status, 409);
    assert_eq!(body["error"]["code"], "NODE_OFFLINE");
    assert_eq!(weight().await.unwrap(), 42);
    inst.shutdown().await;
}

#[tokio::test]
async fn single_and_batch_switches_exclude_each_other_until_each_exit() {
    for outcome in ["success", "failure", "timeout", "disconnect"] {
        let port = pick_free_port();
        let (_dir, path) = init_test_db(port).await;
        let inst = TestInstance::start(path, 1_000_000).await;
        let uuid = "00000000-0000-4000-8000-000000000032";
        let mut ws = connect_agent(
            port,
            &inst.admin_secret,
            uuid,
            "old.example.com:443",
            false,
            false,
        )
        .await;
        wait_for_agent_pong(&mut ws).await;
        let node_id = inst.hub.snapshot_states()[0].node_id;
        let path = format!("/api/v1/servers/{node_id}");
        let patch = || {
            admin_json(
                &inst,
                port,
                "PATCH",
                &path,
                Some(json!({"master_address": "single.example.com:443"})),
            )
        };
        let retry = || {
            admin_json(
                &inst,
                port,
                "POST",
                "/api/v1/settings/connection/retry",
                Some(json!({})),
            )
        };
        let record = || {
            inst.db.read(move |conn| {
            Ok(conn.query_row("SELECT seq, done, dispatched_at, detail FROM endpoint_migration_nodes WHERE node_id = ?1", [node_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, Option<i64>>(2)?, row.get::<_, Option<String>>(3)?))
            })?)
        })
        };
        let ((status, body), ()) = tokio::join!(patch(), async {
            let cmd = recv_switch_endpoint(&mut ws).await;
            assert_eq!(cmd.seq, 0);
            let (status, _) = admin_json(
                &inst,
                port,
                "PUT",
                "/api/v1/settings/connection",
                Some(json!({
                    "panel_port": port, "agent_address": "batch.example.com:443", "agent_tls": false
                })),
            )
            .await;
            assert_eq!(status, 200);
            let before = record().await.unwrap();
            assert_eq!(before, (1, 0, None, None));
            assert_eq!(retry().await.0, 204);
            assert_eq!(before, record().await.unwrap());
            assert!(timeout(Duration::from_millis(30), ws.next()).await.is_err());
            match outcome {
                "success" => send_switch_result(&mut ws, cmd.seq, cmd.request_id, true, "").await,
                "failure" => {
                    send_switch_result(&mut ws, cmd.seq, cmd.request_id, false, "拒绝").await
                }
                "disconnect" => ws.close(None).await.unwrap(),
                "timeout" => {}
                _ => unreachable!(),
            }
        });
        match outcome {
            "success" => assert_eq!(status, 200),
            "failure" => assert_eq!(body["error"]["code"], "UPSTREAM_FAILED"),
            "timeout" => assert_eq!(body["error"]["code"], "NODE_TIMEOUT"),
            "disconnect" => assert_eq!(body["error"]["code"], "NODE_OFFLINE"),
            _ => unreachable!(),
        }
        if outcome == "disconnect" {
            ws = connect_agent(
                port,
                &inst.admin_secret,
                uuid,
                "old.example.com:443",
                false,
                false,
            )
            .await;
        } else {
            assert_eq!(retry().await.0, 204);
        }
        let batch = recv_switch_endpoint(&mut ws).await;
        assert_eq!(batch.seq, 1);
        assert_eq!(batch.request_id, None);
        let (status, body) = patch().await;
        assert_eq!(status, 409);
        assert_eq!(body["error"]["code"], "CONFLICT");
        send_endpoint_result(&mut ws, batch.seq, false, "批量失败").await;
        wait_for_agent_pong(&mut ws).await;
        let ((status, _), ()) = tokio::join!(patch(), async {
            let cmd = recv_switch_endpoint(&mut ws).await;
            send_switch_result(&mut ws, cmd.seq, cmd.request_id, false, "单节点失败").await;
        });
        assert_eq!(status, 502);
        assert_eq!(retry().await.0, 204);
        assert_eq!(recv_switch_endpoint(&mut ws).await.seq, 1);
        send_endpoint_result(&mut ws, 1, true, "").await;
        wait_for_agent_pong(&mut ws).await;
        let ((status, _), ()) = tokio::join!(patch(), async {
            let cmd = recv_switch_endpoint(&mut ws).await;
            send_switch_result(&mut ws, cmd.seq, cmd.request_id, false, "单节点失败").await;
        });
        assert_eq!(status, 502);
        assert_eq!(retry().await.0, 204);
        assert_eq!(recv_switch_endpoint(&mut ws).await.seq, 1);
        ws.close(None).await.unwrap();
        let mut ws = connect_agent(
            port,
            &inst.admin_secret,
            uuid,
            "batch.example.com:443",
            false,
            false,
        )
        .await;
        wait_for_agent_pong(&mut ws).await;
        let ((status, _), ()) = tokio::join!(patch(), async {
            let cmd = recv_switch_endpoint(&mut ws).await;
            send_switch_result(&mut ws, cmd.seq, cmd.request_id, false, "单节点失败").await;
        });
        assert_eq!(status, 502);
        ws.close(None).await.unwrap();
        inst.shutdown().await;
    }
}

#[tokio::test]
async fn config_view_and_endpoint_switch_share_increasing_request_ids() {
    let port = pick_free_port();
    let (_dir, path) = init_test_db(port).await;
    let inst = TestInstance::start(path, 1_000_000).await;
    let uuid = "00000000-0000-4000-8000-000000000033";
    let mut ws = connect_agent(
        port,
        &inst.admin_secret,
        uuid,
        "old.example.com:443",
        false,
        false,
    )
    .await;
    wait_for_agent_pong(&mut ws).await;
    let node_id = inst.hub.snapshot_states()[0].node_id;
    let view_path = format!("/api/v1/servers/{node_id}/config-view");
    let ((status, _), view_id) =
        tokio::join!(admin_json(&inst, port, "GET", &view_path, None), async {
            let WsMessage::Binary(bytes) = ws.next().await.unwrap().unwrap() else {
                panic!("期望配置请求")
            };
            let Some(Payload::ConfigView(view)) = Envelope::decode(bytes.as_ref()).unwrap().payload
            else {
                panic!("期望配置请求")
            };
            let response = Envelope {
                payload: Some(Payload::ConfigViewData(ConfigViewData {
                    request_id: view.request_id,
                    text: "配置".into(),
                    error: String::new(),
                })),
            };
            ws.send(WsMessage::Binary(response.encode_to_vec().into()))
                .await
                .unwrap();
            view.request_id
        });
    assert_eq!(status, 200);
    let path = format!("/api/v1/servers/{node_id}");
    let ((status, _), switch_id) = tokio::join!(
        admin_json(
            &inst,
            port,
            "PATCH",
            &path,
            Some(json!({"master_address": "new.example.com:443"}))
        ),
        async {
            let cmd = recv_switch_endpoint(&mut ws).await;
            send_switch_result(&mut ws, cmd.seq, cmd.request_id, false, "失败").await;
            cmd.request_id.unwrap()
        }
    );
    assert_eq!(status, 502);
    assert!(view_id > 0 && switch_id > view_id);
    assert!(inst.hub.next_request_id() > switch_id);
    ws.close(None).await.unwrap();
    inst.shutdown().await;
}

#[tokio::test]
async fn zero_nodes_coexist_completes_immediately_and_closes_old_port() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    let (status, body) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["panel_port"], port_b);
    assert_eq!(body["data"]["migration"], Value::Null);

    // 旧端口立即关闭，新端口可连
    assert_port_closed(port_a).await;
    let (get_status, get_body) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(get_status, 200);
    assert_eq!(get_body["data"]["panel_port"], port_b);
    assert_eq!(get_body["data"]["migration"], Value::Null);

    inst.shutdown().await;
}

#[tokio::test]
async fn coexist_allows_both_ports_and_auto_closes_when_all_nodes_complete() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    let uuid = "00000000-0000-4000-8000-000000000001";
    let mut ws_old = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;

    let (status, body) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["migration"]["seq"], 1);
    assert_eq!(body["data"]["migration"]["old_ports"][0]["port"], port_a);
    assert_eq!(body["data"]["migration"]["old_ports"][0]["node_count"], 1);
    // 已下发且未超时，pending 为空但 migration 非 null
    assert_eq!(body["data"]["migration"]["pending"], json!([]));

    // 节点收到 SwitchEndpoint
    let cmd = recv_switch_endpoint(&mut ws_old).await;
    assert_eq!(cmd.seq, 1);
    assert_eq!(cmd.address, format!("127.0.0.1:{port_b}"));
    assert!(!cmd.tls);

    // 并存期间新旧端口同时可连：发一次探测连接到新端口，不应触发完成
    let probe_ws = connect_agent(
        port_b,
        &inst.admin_secret,
        uuid,
        &format!("127.0.0.1:{port_b}"),
        false,
        true,
    )
    .await;
    drop(probe_ws);
    // 节点回报成功也不直接记完成
    send_endpoint_result(&mut ws_old, 1, true, "").await;
    wait_for_agent_pong(&mut ws_old).await;
    let (_, mid) = admin_json(&inst, port_a, "GET", "/api/v1/settings/connection", None).await;
    assert!(mid["data"]["migration"].is_object());

    // 节点用新设置正式连上新端口（带端口前导零测试数值比较）
    let mut ws_new = connect_agent(
        port_b,
        &inst.admin_secret,
        uuid,
        &format!("127.0.0.1:0{port_b}"),
        false,
        false,
    )
    .await;

    // 全部完成，旧端口自动关闭
    wait_ws_closed(&mut ws_old).await;
    // 新连接处理 Ping 前会完成迁移检查，旧连接则可能已因重连而先断开。
    wait_for_agent_pong(&mut ws_new).await;
    assert_port_closed(port_a).await;

    let (_, done_body) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(done_body["data"]["migration"], Value::Null);

    drop(ws_new);
    inst.shutdown().await;
}

#[tokio::test]
async fn switch_now_on_replaced_port_delivers_full_response_then_closes_port() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    let uuid = "00000000-0000-4000-8000-000000000002";
    let mut ws_old = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;

    // 经被替换端口 port_a 发出 switch_now 请求，必须收到完整 200 响应
    let (status, body) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "switch_now",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["panel_port"], port_b);
    assert_eq!(body["data"]["migration"]["old_ports"], json!([]));
    assert_eq!(
        body["data"]["migration"]["pending"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        body["data"]["migration"]["pending"][0]["reason"],
        "no_response"
    );

    wait_ws_closed(&mut ws_old).await;
    assert_port_closed(port_a).await;

    inst.shutdown().await;
}

#[tokio::test]
async fn close_after_dispatch_sends_switch_endpoint_before_disconnecting_port() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    let uuid = "00000000-0000-4000-8000-000000000003";
    let mut ws_old = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;

    let (status, body) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "close_after_dispatch",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["migration"]["old_ports"], json!([]));
    // 经被关闭端口连接且无结果的未完成节点立即按 no_response 列出
    assert_eq!(
        body["data"]["migration"]["pending"][0]["reason"],
        "no_response"
    );

    // 节点必须先收到 SwitchEndpoint，然后再被断开
    let cmd = recv_switch_endpoint(&mut ws_old).await;
    assert_eq!(cmd.seq, 1);
    assert_eq!(cmd.address, format!("127.0.0.1:{port_b}"));
    wait_ws_closed(&mut ws_old).await;
    assert_port_closed(port_a).await;

    inst.shutdown().await;
}

#[tokio::test]
async fn occupied_new_port_returns_409_and_keeps_settings_and_state_unchanged() {
    let port_a = pick_free_port();
    let occupied = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port_busy = occupied.local_addr().unwrap().port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    // 启动监听时若目标端口已被占用也会直接报错
    assert!(inst.listeners.open_port(port_busy).is_err());

    let (status, body) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_busy,
            "agent_address": format!("127.0.0.1:{port_busy}"),
            "agent_tls": true,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(body["error"]["code"], "CONFLICT");
    assert!(body["error"]["detail"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));

    let (_, current) = admin_json(&inst, port_a, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(current["data"]["panel_port"], port_a);
    assert_eq!(current["data"]["agent_tls"], false);
    assert_eq!(current["data"]["migration"], Value::Null);

    drop(occupied);
    inst.shutdown().await;
}

#[tokio::test]
async fn failure_timeout_late_result_stale_seq_retry_and_manual_close() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    // 无迁移时重试返回 409
    let (retry_status, _) = admin_json(
        &inst,
        port_a,
        "POST",
        "/api/v1/settings/connection/retry",
        Some(json!({})),
    )
    .await;
    assert_eq!(retry_status, 409);

    let uuid1 = "00000000-0000-4000-8000-000000000011";
    let uuid2 = "00000000-0000-4000-8000-000000000012";
    let mut ws1 = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid1,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;
    let mut ws2 = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid2,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;

    let (status, _) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 200);
    let _ = recv_switch_endpoint(&mut ws1).await;
    let _ = recv_switch_endpoint(&mut ws2).await;

    // 超时前（默认 60 秒）两节点均不列入 pending
    inst.clock.store(1_059_000, Ordering::SeqCst);
    let (_, before) = admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(before["data"]["migration"]["pending"], json!([]));

    // 节点 1 回报旧 seq 0，忽略
    send_endpoint_result(&mut ws1, 0, false, "stale seq error").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (_, after_stale) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(after_stale["data"]["migration"]["pending"], json!([]));

    // 节点 1 回报当前 seq 1 失败，立即列为 connect_failed
    send_endpoint_result(&mut ws1, 1, false, "dial tcp: refused").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (_, after_fail) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    let pending = after_fail["data"]["migration"]["pending"]
        .as_array()
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["reason"], "connect_failed");
    assert_eq!(pending[0]["detail"], "dial tcp: refused");

    // 推进时钟超过 60 秒，节点 2 列为 no_response
    inst.clock.store(1_061_000, Ordering::SeqCst);
    let (_, timed_out) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    let pending = timed_out["data"]["migration"]["pending"]
        .as_array()
        .unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[1]["reason"], "no_response");
    assert_eq!(pending[1]["detail"], Value::Null);

    // 节点 2 迟到失败结果照常更新
    send_endpoint_result(&mut ws2, 1, false, "late dns error").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (_, late_body) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    let pending = late_body["data"]["migration"]["pending"]
        .as_array()
        .unwrap();
    assert_eq!(pending[1]["reason"], "connect_failed");
    assert_eq!(pending[1]["detail"], "late dns error");

    // API34 重试下发：重新计时并清空 detail
    let (retry_ok, _) = admin_json(
        &inst,
        port_b,
        "POST",
        "/api/v1/settings/connection/retry",
        Some(json!({})),
    )
    .await;
    assert_eq!(retry_ok, 204);
    assert_eq!(recv_switch_endpoint(&mut ws1).await.seq, 1);
    assert_eq!(recv_switch_endpoint(&mut ws2).await.seq, 1);
    let (_, after_retry) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(after_retry["data"]["migration"]["pending"], json!([]));

    // API35 包含不在保留列表中的端口时返回 404 且一个都不关闭
    let (bad_close, _) = admin_json(
        &inst,
        port_b,
        "POST",
        "/api/v1/settings/connection/close-ports",
        Some(json!({ "ports": [port_a, port_b] })),
    )
    .await;
    assert_eq!(bad_close, 404);
    assert!(inst.listeners.is_open(port_a));

    // API35 经旧端口 port_a 手动关闭 port_a：完整返回 204，旧端口不可连，未完成无结果节点按 no_response 列出
    let (close_ok, _) = admin_json(
        &inst,
        port_a,
        "POST",
        "/api/v1/settings/connection/close-ports",
        Some(json!({ "ports": [port_a] })),
    )
    .await;
    assert_eq!(close_ok, 204);
    wait_ws_closed(&mut ws1).await;
    wait_ws_closed(&mut ws2).await;
    assert_port_closed(port_a).await;

    let (_, after_close) =
        admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(after_close["data"]["migration"]["old_ports"], json!([]));
    let pending = after_close["data"]["migration"]["pending"]
        .as_array()
        .unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0]["reason"], "no_response");
    assert_eq!(pending[1]["reason"], "no_response");

    inst.shutdown().await;
}

#[tokio::test]
async fn overwrite_in_progress_reconnect_redispatch_and_restart_persistence() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let port_c = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path.clone(), 1_000_000).await;

    let uuid = "00000000-0000-4000-8000-000000000021";
    let ws1 = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;
    // 节点先离线，测试离线节点与重新上线补发
    drop(ws1);
    tokio::time::sleep(Duration::from_millis(50)).await;

    // 第一次迁移：port_a -> port_b (coexist)
    let (s1, _) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(s1, 200);

    // 迁移中再次保存覆盖：port_b -> port_c，保留更早旧端口 port_a 且并存 port_b
    let (s2, body2) = admin_json(
        &inst,
        port_b,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_c,
            "agent_address": format!("127.0.0.1:{port_c}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": [port_a]
        })),
    )
    .await;
    assert_eq!(s2, 200);
    assert_eq!(body2["data"]["migration"]["seq"], 2);
    let old_ports: Vec<u16> = body2["data"]["migration"]["old_ports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["port"].as_u64().unwrap() as u16)
        .collect();
    assert!(old_ports.contains(&port_a) && old_ports.contains(&port_b));

    // 主控重启：迁移状态与面板端口 + 全部保留旧端口监听均保持
    inst.shutdown().await;
    let inst2 = TestInstance::start(path, 1_010_000).await;
    assert!(inst2.listeners.is_open(port_c));
    assert!(inst2.listeners.is_open(port_b));
    assert!(inst2.listeners.is_open(port_a));

    let (_, after_restart) =
        admin_json(&inst2, port_c, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(after_restart["data"]["panel_port"], port_c);
    assert_eq!(after_restart["data"]["migration"]["seq"], 2);

    // 离线节点重新上线到旧端口 port_a -> 自动补发 seq=2 的 SwitchEndpoint
    let mut ws_reconn = connect_agent(
        port_a,
        &inst2.admin_secret,
        uuid,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;
    let cmd = recv_switch_endpoint(&mut ws_reconn).await;
    assert_eq!(cmd.seq, 2);
    assert_eq!(cmd.address, format!("127.0.0.1:{port_c}"));

    // 改回保留旧端口 port_a（测试目标端口已在监听时不重复监听且移出旧端口表，同时取消勾选 port_b 立即关闭）
    let (s3, body3) = admin_json(
        &inst2,
        port_c,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_a,
            "agent_address": format!("127.0.0.1:{port_a}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(s3, 200);
    // 节点原本 connected_address 就是 port_a，所以立刻完成并关闭 port_b 与 port_c
    assert_eq!(body3["data"]["migration"], Value::Null);
    assert_port_closed(port_b).await;
    assert_port_closed(port_c).await;

    drop(ws_reconn);
    inst2.shutdown().await;
}

async fn assert_delete_from_closing_port(node_count: usize, delete_now: bool) {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;
    let old_address = format!("127.0.0.1:{port_a}");
    let mut agents = Vec::new();
    for n in 1..=node_count {
        let uuid = format!("00000000-0000-4000-8000-{n:012}");
        agents.push(
            connect_agent(
                port_a,
                &inst.admin_secret,
                &uuid,
                &old_address,
                false,
                false,
            )
            .await,
        );
    }

    let (status, _) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 200);
    for agent in &mut agents {
        recv_switch_endpoint(agent).await;
    }
    let ids: Vec<_> = (1..=node_count).collect();
    let payload = if delete_now {
        json!({"ids": ids, "uninstall": true, "offline_action": "delete_now"})
    } else {
        json!({"ids": ids})
    };
    let (status, body) = admin_json(
        &inst,
        port_a,
        "POST",
        "/api/v1/servers/batch-delete",
        Some(payload),
    )
    .await;
    if delete_now {
        let results: Vec<_> = ids
            .into_iter()
            .map(|id| json!({"id": id, "status": "deleted"}))
            .collect();
        assert_eq!(status, 200);
        assert_eq!(body["data"]["results"], json!(results));
    } else {
        assert_eq!(status, 204);
        assert_eq!(body, Value::Null);
    }
    assert_port_closed(port_a).await;
    let (_, done) = admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(done["data"]["migration"], Value::Null);

    drop(agents);
    inst.shutdown().await;
}

#[tokio::test]
async fn single_delete_from_old_port_delivers_response_before_closing() {
    assert_delete_from_closing_port(1, false).await;
}

#[tokio::test]
async fn batch_delete_from_old_port_delivers_response_before_closing() {
    assert_delete_from_closing_port(2, false).await;
}

#[tokio::test]
async fn delete_now_from_old_port_delivers_results_before_closing() {
    assert_delete_from_closing_port(2, true).await;
}

#[tokio::test]
async fn deleting_last_pending_node_auto_closes_old_ports() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    let uuid1 = "00000000-0000-4000-8000-000000000031";
    let uuid2 = "00000000-0000-4000-8000-000000000032";
    let mut ws1 = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid1,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;
    let mut ws2 = connect_agent(
        port_a,
        &inst.admin_secret,
        uuid2,
        &format!("127.0.0.1:{port_a}"),
        false,
        false,
    )
    .await;

    let (status, _) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": []
        })),
    )
    .await;
    assert_eq!(status, 200);
    let _ = recv_switch_endpoint(&mut ws1).await;
    let _ = recv_switch_endpoint(&mut ws2).await;

    // 1. 普通批量删除节点 1（仍有节点 2 未完成，旧端口保持）
    let (del1, _) = admin_json(
        &inst,
        port_b,
        "POST",
        "/api/v1/servers/batch-delete",
        Some(json!({ "ids": [1], "uninstall": false })),
    )
    .await;
    assert_eq!(del1, 204);
    assert!(inst.listeners.is_open(port_a));

    // 2. 远程卸载最后一个未完成节点 2 并回报 accepted -> 删除后旧端口自动关闭
    let uninstall_task = tokio::spawn({
        let cookie = inst.admin_cookie.clone();
        let csrf = inst.admin_csrf.clone();
        async move {
            let body = json!({ "ids": [2], "uninstall": true }).to_string();
            http_request(
                port_b,
                "POST",
                "/api/v1/servers/batch-delete",
                &[("Cookie", &cookie), ("X-CSRF-Token", &csrf)],
                Some(&body),
            )
            .await
        }
    });
    let frame = timeout(Duration::from_secs(3), ws2.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let WsMessage::Binary(bytes) = frame else {
        panic!("期望 Uninstall 帧");
    };
    let req_id = match Envelope::decode(bytes.as_ref()).unwrap().payload {
        Some(Payload::Uninstall(cmd)) => cmd.request_id,
        other => panic!("期望 Uninstall，实际: {other:?}"),
    };
    ws2.send(WsMessage::Binary(
        Envelope {
            payload: Some(Payload::UninstallResult(UninstallResult {
                request_id: req_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            })),
        }
        .encode_to_vec()
        .into(),
    ))
    .await
    .unwrap();
    let (del2_status, _) = uninstall_task.await.unwrap();
    assert_eq!(del2_status, 200);

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_port_closed(port_a).await;
    let (_, done) = admin_json(&inst, port_b, "GET", "/api/v1/settings/connection", None).await;
    assert_eq!(done["data"]["migration"], Value::Null);

    drop(ws1);
    drop(ws2);
    inst.shutdown().await;
}

#[tokio::test]
async fn permissions_api_token_rejection_and_validation_errors() {
    let port_a = pick_free_port();
    let port_b = pick_free_port();
    let (_dir, path) = init_test_db(port_a).await;
    let inst = TestInstance::start(path, 1_000_000).await;

    // 1. 未登录被拒 (401)
    let (s, _) = http_request(port_a, "GET", "/api/v1/settings/connection", &[], None).await;
    assert_eq!(s, 401);

    // 4. API32 422 校验：缺少端口、端口变化缺 old_port_mode/keep_ports、keep_ports 含非法端口
    let (s, b) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_a,
            "agent_address": "example.com",
            "agent_tls": false
        })),
    )
    .await;
    assert_eq!(s, 422);
    assert_eq!(b["error"]["fields"]["agent_address"], "invalid");

    let (s, b) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false
        })),
    )
    .await;
    assert_eq!(s, 422);
    assert_eq!(b["error"]["fields"]["old_port_mode"], "required");
    assert_eq!(b["error"]["fields"]["keep_ports"], "required");

    let (s, b) = admin_json(
        &inst,
        port_a,
        "PUT",
        "/api/v1/settings/connection",
        Some(json!({
            "panel_port": port_b,
            "agent_address": format!("127.0.0.1:{port_b}"),
            "agent_tls": false,
            "old_port_mode": "coexist",
            "keep_ports": [65000]
        })),
    )
    .await;
    assert_eq!(s, 422);
    assert_eq!(b["error"]["fields"]["keep_ports"], "invalid");

    // 5. API35 空 ports 返回 422
    let (s, _) = admin_json(
        &inst,
        port_a,
        "POST",
        "/api/v1/settings/connection/close-ports",
        Some(json!({ "ports": [] })),
    )
    .await;
    assert_eq!(s, 422);

    // 无效令牌会触发来源 IP 封禁，因此放在其他认证请求之后验证。
    let (s, _) = http_request(
        port_a,
        "GET",
        "/api/v1/settings/connection",
        &[(
            "Authorization",
            "Bearer pkl_12345678901234567890123456789012",
        )],
        None,
    )
    .await;
    assert_eq!(s, 401);

    inst.shutdown().await;
}
