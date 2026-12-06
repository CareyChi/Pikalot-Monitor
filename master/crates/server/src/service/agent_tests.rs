use super::*;
use crate::service::{
    account::AuthContext,
    http::{self, ClientIps, IpSource},
};
use axum::extract::ConnectInfo;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use pikalot_core::storage::{initialize, migrations, InitOptions, MAIN_DB_FILENAME};
use pikalot_protocol::{
    ConfigGet, HostInfo, Metrics, PublicIp, RejectReason, Uninstall, UninstallResult, UpdateAgent,
};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message as ClientMessage},
    MaybeTlsStream, WebSocketStream,
};

type ClientSocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct TestServer {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    hub: AgentHub,
    clock: Arc<AtomicI64>,
    admin_secret: String,
    port: u16,
    port_closing: CancellationToken,
    server_task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    async fn start(config: AgentConfig) -> Self {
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
        Self::serve(config, dir).await
    }

    async fn serve(config: AgentConfig, dir: tempfile::TempDir) -> Self {
        let db = Arc::new(Database::open(dir.path().join(MAIN_DB_FILENAME)).unwrap());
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

        let clock = Arc::new(AtomicI64::new(1_700_000_000_000));
        let clock_fn: Clock = {
            let clock = clock.clone();
            Arc::new(move || clock.load(Ordering::SeqCst))
        };
        let hub = AgentHub::with_config(db.clone(), config, clock_fn.clone());
        hub.load_from_db().await.unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let port_closing = CancellationToken::new();

        let ips = ClientIps::new(
            vec![],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        let router = http::finish(
            mount(http::routes())
                .layer(Extension(hub.clone()))
                .layer(Extension(PortClosing(port_closing.clone())))
                .layer(Extension(LocalPort(port))),
            ips,
        )
        .layer(Extension(AuthContext::with_clock(db.clone(), clock_fn)));

        let close_loop = port_closing.clone();
        let server_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    () = close_loop.cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, peer)) = accepted else { break };
                        let svc = router.clone().layer(Extension(ConnectInfo(peer)));
                        tokio::spawn(async move {
                            let _ = http1::Builder::new()
                                .timer(TokioTimer::new())
                                .serve_connection(TokioIo::new(stream), TowerToHyperService::new(svc))
                                .with_upgrades()
                                .await;
                        });
                    }
                }
            }
        });

        Self {
            _dir: dir,
            db,
            hub,
            clock,
            admin_secret,
            port,
            port_closing,
            server_task,
        }
    }

    fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/agent/v1/ws", self.port)
    }

    async fn connect(&self) -> ClientSocket {
        let (socket, _) = connect_async_with_config(self.ws_url(), None, false)
            .await
            .unwrap();
        socket
    }

    async fn connect_unlimited_client(&self) -> ClientSocket {
        let cfg = WebSocketConfig::default()
            .max_frame_size(None)
            .max_message_size(None);
        let (socket, _) = connect_async_with_config(self.ws_url(), Some(cfg), false)
            .await
            .unwrap();
        socket
    }

    async fn add_member(&self, username: &str, secret: &str) {
        let hash = pikalot_core::account::hash_password("memberpass").unwrap();
        let username = username.to_owned();
        let secret = secret.to_owned();
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO users (username, password_hash, role, agent_secret)
                     VALUES (?1, ?2, 'member', ?3)",
                    (username, hash, secret),
                )?;
                Ok(())
            })
            .await
            .unwrap();
    }

    fn assert_no_automatic_block(&self) {
        assert_eq!(
            self.db.waf().list_records(self.hub.now_ms(), 100, 0).total,
            0
        );
        assert!(!self
            .db
            .waf()
            .is_manually_blocked("127.0.0.1".parse().unwrap()));
    }

    async fn shutdown(self) {
        self.port_closing.cancel();
        self.hub.shutdown().await;
        let _ = self.server_task.await;
    }
}

fn sample_hello(secret: &str, uuid: &str) -> Hello {
    Hello {
        protocol_version: master_protocol_version(),
        agent_version: "0.1.0".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        secret: secret.into(),
        uuid: uuid.into(),
        server_address: "example.com:8008".into(),
        tls: false,
        force_update_disabled: false,
        remote_uninstall_disabled: false,
        probe: false,
    }
}

async fn client_send(socket: &mut ClientSocket, payload: Payload) {
    let bytes = Envelope {
        payload: Some(payload),
    }
    .encode_to_vec();
    socket
        .send(ClientMessage::Binary(bytes.into()))
        .await
        .unwrap();
}

async fn client_recv_payload(socket: &mut ClientSocket) -> Option<Payload> {
    loop {
        match timeout(Duration::from_secs(3), socket.next())
            .await
            .expect("等待服务端消息超时")
        {
            Some(Ok(ClientMessage::Binary(bytes))) => {
                return Envelope::decode(bytes.as_ref()).unwrap().payload;
            }
            Some(Ok(ClientMessage::Ping(_))) | Some(Ok(ClientMessage::Pong(_))) => continue,
            Some(Ok(ClientMessage::Close(_))) | Some(Err(_)) | None => return None,
            other => panic!("unexpected ws message: {other:?}"),
        }
    }
}

async fn monitor_node(server: &TestServer, uuid: &str, version: u32) -> ClientSocket {
    let mut socket = server.connect().await;
    let mut hello = sample_hello(&server.admin_secret, uuid);
    hello.protocol_version = version;
    client_send(&mut socket, Payload::Hello(hello)).await;
    assert!(matches!(
        client_recv_payload(&mut socket).await,
        Some(Payload::Welcome(_))
    ));
    socket
}

async fn next_probe(socket: &mut ClientSocket) -> pikalot_protocol::ProbeTask {
    match client_recv_payload(socket).await {
        Some(Payload::ProbeTask(task)) => task,
        other => panic!("预期监测任务，实际收到 {other:?}"),
    }
}

async fn reply_probe(
    socket: &mut ClientSocket,
    task: &pikalot_protocol::ProbeTask,
    latency_ms: Option<f64>,
    certificate: Option<pikalot_protocol::probe_result::Certificate>,
) {
    client_send(
        socket,
        Payload::ProbeResult(ProbeResult {
            task_id: task.task_id,
            service_id: task.service_id,
            success: latency_ms.is_some(),
            latency_ms,
            certificate,
            error: if latency_ms.is_some() {
                String::new()
            } else {
                "探测失败".into()
            },
            large_packet_used: false,
        }),
    )
    .await;
}

async fn stored_probes(server: &TestServer) -> Vec<(i64, f64)> {
    server
        .db
        .read(|conn| {
            let rows = conn
                .prepare("SELECT ts, latency_ms FROM probe_records ORDER BY ts")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn node_update_policy_is_delivered_and_reported_state_is_independent() {
    use pikalot_core::{node_management, settings::update_channels};
    let server = TestServer::start(AgentConfig::default()).await;
    let mut socket = monitor_node(
        &server,
        "550e8400-e29b-41d4-a716-446655440299",
        master_protocol_version(),
    )
    .await;
    let id = server.hub.snapshot_states()[0].node_id;
    assert!(server.hub.node_report(id).unwrap().update_channel.is_none());
    update_channels::save(&server.db, None, Some("dev".into()), None, Some(false))
        .await
        .unwrap();
    server.hub.notify_update_policy();
    let Some(Payload::UpdatePolicy(policy)) = client_recv_payload(&mut socket).await else {
        panic!("预期更新策略")
    };
    assert_eq!(policy.channel, "dev");
    assert_eq!(policy.automatic, Some(false));
    let actual = pikalot_protocol::UpdateState {
        channel: "dev".into(),
        automatic: false,
    };
    client_send(&mut socket, Payload::UpdateState(actual.clone())).await;
    timeout(Duration::from_secs(3), async {
        while !server.hub.node_report(id).is_some_and(|report| {
            report.update_channel.as_deref() == Some(actual.channel.as_str())
                && report.automatic == Some(actual.automatic)
        }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut node = node_management::update(
        &server.db,
        id,
        None,
        node_management::NodePatch {
            update_channel: Some("stable".into()),
            auto_update_mode: Some("enabled".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .unwrap();
    server.hub.notify_node_update_policy(id);
    let Some(Payload::UpdatePolicy(policy)) = client_recv_payload(&mut socket).await else {
        panic!("预期单节点更新策略")
    };
    assert_eq!(policy.channel, "stable");
    assert_eq!(policy.automatic, Some(true));
    crate::service::server_management::fill_live_fields(
        &server.hub,
        &mut node,
        server.hub.now_ms(),
    );
    assert_eq!(node.update_channel, "stable");
    assert_eq!(node.report.update_channel.as_deref(), Some("dev"));
    assert_eq!(node.report.automatic, Some(false));
    server.shutdown().await;
}

#[tokio::test]
async fn api23_retains_node_reports_until_master_restart() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;

    let server = TestServer::start(AgentConfig::default()).await;
    let now = server.hub.now_ms();
    let session = pikalot_core::account::login(&server.db, "admin", "adminpass", "127.0.0.1", now)
        .await
        .unwrap();
    let uuid = "550e8400-e29b-41d4-a716-446655440298";
    let mut socket = monitor_node(&server, uuid, master_protocol_version()).await;
    let id = server.hub.snapshot_states()[0].node_id;
    let read = |hub: AgentHub, path: String| {
        let app = crate::service::server_management::mount(Router::new())
            .layer(Extension(hub))
            .layer(Extension(AuthContext::with_clock(
                server.db.clone(),
                Arc::new(move || now),
            )))
            .layer(Extension(http::ClientIp("127.0.0.1".parse().unwrap())));
        let request = Request::builder()
            .uri(path)
            .header("cookie", format!("pikalot_session={}", session.token))
            .body(Body::empty())
            .unwrap();
        async move {
            let response = app.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        }
    };

    let initial = read(server.hub.clone(), "/api/v1/servers".into()).await;
    for key in ["probe_interval_min_ms", "probe_interval_max_ms"] {
        assert_eq!(initial["data"][0].get(key), Some(&Value::Null));
    }

    client_send(
        &mut socket,
        Payload::ProbeStats(pikalot_protocol::ProbeStats {
            min_interval_ms: Some(1000),
            max_interval_ms: Some(3000),
        }),
    )
    .await;
    timeout(Duration::from_secs(3), async {
        while server.hub.node_report(id).unwrap().probe_interval_min_ms != Some(1000) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let list = read(server.hub.clone(), "/api/v1/servers".into()).await;
    assert_eq!(list["data"][0]["probe_interval_min_ms"], json!(1000));
    assert_eq!(list["data"][0]["probe_interval_max_ms"], json!(3000));

    client_send(
        &mut socket,
        Payload::ProbeStats(pikalot_protocol::ProbeStats {
            min_interval_ms: Some(2000),
            max_interval_ms: None,
        }),
    )
    .await;
    timeout(Duration::from_secs(3), async {
        while server
            .hub
            .node_report(id)
            .unwrap()
            .probe_interval_min_ms
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let partial = read(server.hub.clone(), "/api/v1/servers".into()).await;
    for key in ["probe_interval_min_ms", "probe_interval_max_ms"] {
        assert_eq!(partial["data"][0].get(key), Some(&Value::Null));
    }

    client_send(
        &mut socket,
        Payload::ProbeStats(pikalot_protocol::ProbeStats {
            min_interval_ms: Some(1000),
            max_interval_ms: Some(3000),
        }),
    )
    .await;
    client_send(
        &mut socket,
        Payload::HostInfo(HostInfo {
            platform: "Debian".into(),
            platform_version: "12".into(),
            cpu_model: "CPU".into(),
            cpu_cores: 2,
            mem_total: 2048,
            disk_total: 10240,
            supports_terminal: true,
            supports_large_packet: false,
            ..HostInfo::default()
        }),
    )
    .await;
    client_send(
        &mut socket,
        Payload::PublicIp(PublicIp {
            ipv4: Some("192.0.2.10".into()),
            ipv6: Some("2001:db8::10".into()),
            use_ipv6_for_region: true,
        }),
    )
    .await;
    client_send(
        &mut socket,
        Payload::UpdateState(pikalot_protocol::UpdateState {
            channel: "dev".into(),
            automatic: false,
        }),
    )
    .await;
    timeout(Duration::from_secs(3), async {
        while server.hub.node_report(id).unwrap().update_channel.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let reported = json!({
        "agent_version": "0.1.0",
        "protocol_version": master_protocol_version(),
        "ipv4": "192.0.2.10",
        "ipv6": "2001:db8::10",
        "use_ipv6_for_region": true,
        "connected_address": "example.com:8008",
        "connected_tls": false,
        "supports_terminal": true,
        "supports_large_packet": false,
        "force_update_disabled": false,
        "remote_uninstall_disabled": false,
        "reported_update_channel": "dev",
        "reported_auto_update": false,
        "probe_interval_min_ms": 1000,
        "probe_interval_max_ms": 3000,
    });

    let list = read(server.hub.clone(), "/api/v1/servers".into()).await;
    assert_eq!(list["data"][0]["online"], json!(true));
    for (key, value) in reported.as_object().unwrap() {
        assert_eq!(list["data"][0].get(key), Some(value), "{key}");
    }

    let mut target = node::load_upgrade_target(&server.db, id)
        .await
        .unwrap()
        .unwrap();
    server.hub.fill_upgrade_report(&mut target);
    assert_eq!(target.agent_version.as_deref(), Some("0.1.0"));
    assert_eq!(target.protocol_version, Some(master_protocol_version()));

    assert!(server.hub.disconnect_node(id));
    assert!(client_recv_payload(&mut socket).await.is_none());
    server
        .clock
        .fetch_add(ONLINE_THRESHOLD_MS + 1, Ordering::SeqCst);
    let path = "/api/v1/servers".to_owned();
    let offline = read(server.hub.clone(), path.clone()).await;
    assert_eq!(offline["data"][0]["online"], json!(false));
    for (key, value) in reported.as_object().unwrap() {
        assert_eq!(offline["data"][0].get(key), Some(value), "{key}");
    }

    let restarted = AgentHub::new(server.db.clone());
    restarted.load_from_db().await.unwrap();
    let fresh = read(restarted, path).await;
    for key in reported.as_object().unwrap().keys() {
        assert_eq!(fresh["data"][0].get(key), Some(&Value::Null), "{key}");
    }
    server.shutdown().await;
}

#[tokio::test]
async fn monitor_probe_schedule_updates_parameters_coverage_and_protocol() {
    use pikalot_core::monitoring::{
        self, MonitoringEvents, ProbeMode, ServiceConfig, ServiceWrite,
    };
    let server = TestServer::start(AgentConfig::default()).await;
    let events = MonitoringEvents::default();
    let stop = CancellationToken::new();
    let worker = crate::service::probe_scheduler::start(
        server.db.clone(),
        server.hub.clone(),
        &events,
        2,
        stop.clone(),
        None,
    );
    let mut socket = monitor_node(
        &server,
        "550e8400-e29b-41d4-a716-446655440201",
        master_protocol_version() + 1,
    )
    .await;
    let mut config = ServiceConfig {
        name: "测试监测".into(),
        kind: "tcp".into(),
        target: "example.com:443".into(),
        interval_secs: 1,
        use_default_interval: false,
        probe_mode: Some(ProbeMode::Large),
        ..ServiceConfig::default()
    };
    let id = monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Create { owner_id: 1 },
        config.clone(),
        server.hub.now_ms(),
    )
    .await
    .unwrap()
    .id;
    let first = next_probe(&mut socket).await;
    assert_eq!(first.service_id, id as u64);
    assert_eq!(first.r#type, pikalot_protocol::ProbeType::Tcp as i32);
    assert_eq!(first.target, config.target);
    assert!(first.large_packet);
    assert_eq!(first.packet_size, Some(1200));
    let since = Instant::now();
    pikalot_core::settings::update_system_settings_and_monitoring(
        &server.db,
        serde_json::json!({"default_packet_size": 888})
            .as_object()
            .unwrap()
            .clone(),
        events.clone(),
        |_| Ok(|| {}),
    )
    .await
    .unwrap();
    let second = next_probe(&mut socket).await;
    assert!(since.elapsed() >= Duration::from_millis(900));
    assert_ne!(first.task_id, second.task_id);
    assert_eq!(second.packet_size, Some(888));
    config.target = "example.com:8443".into();
    config.packet_size = Some(900);
    monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Replace { id, scope: None },
        config.clone(),
        server.hub.now_ms(),
    )
    .await
    .unwrap();
    let edited = next_probe(&mut socket).await;
    let edited_at = Instant::now();
    assert_eq!(edited.target, config.target);
    assert_eq!(edited.packet_size, Some(900));
    config.cover = "include".into();
    monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Replace { id, scope: None },
        config.clone(),
        server.hub.now_ms(),
    )
    .await
    .unwrap();
    assert!(timeout(Duration::from_millis(150), socket.next())
        .await
        .is_err());
    config.cover = "exclude".into();
    monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Replace { id, scope: None },
        config.clone(),
        server.hub.now_ms(),
    )
    .await
    .unwrap();
    let restored = next_probe(&mut socket).await;
    assert_ne!(restored.task_id, edited.task_id);
    assert!(edited_at.elapsed() >= Duration::from_millis(900));
    config.cover = "include".into();
    monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Replace { id, scope: None },
        config,
        server.hub.now_ms(),
    )
    .await
    .unwrap();
    assert!(timeout(Duration::from_millis(1100), socket.next())
        .await
        .is_err());
    stop.cancel();
    worker.await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn monitor_probe_retries_the_same_slot_when_the_queue_is_full() {
    use pikalot_core::monitoring::{self, MonitoringEvents, ServiceConfig, ServiceWrite};
    let server = TestServer::start(AgentConfig::default()).await;
    let mut socket = monitor_node(
        &server,
        "550e8400-e29b-41d4-a716-446655440208",
        master_protocol_version(),
    )
    .await;
    let node_id = server.hub.snapshot_states()[0].node_id;
    let (tx, mut rx) = mpsc::channel(1);
    let reserved = tx.clone().reserve_owned().await.unwrap();
    let _socket_outbound = std::mem::replace(
        &mut server
            .hub
            .inner
            .hub_state
            .write()
            .unwrap()
            .connections
            .get_mut(&node_id)
            .unwrap()
            .outbound,
        tx,
    );
    let events = MonitoringEvents::default();
    let service = monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Create { owner_id: 1 },
        ServiceConfig {
            name: "队列暂满监测".into(),
            target: "https://example.com".into(),
            interval_secs: 30,
            use_default_interval: false,
            ..ServiceConfig::default()
        },
        server.hub.now_ms(),
    )
    .await
    .unwrap();
    let previous_task = LAST_REQUEST_ID.load(Ordering::Relaxed);
    let stop = CancellationToken::new();
    let worker = crate::service::probe_scheduler::start(
        server.db.clone(),
        server.hub.clone(),
        &events,
        1,
        stop.clone(),
        None,
    );
    timeout(Duration::from_secs(3), async {
        while LAST_REQUEST_ID.load(Ordering::Relaxed) == previous_task {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let full_task = LAST_REQUEST_ID.load(Ordering::Relaxed);
    let released_at = Instant::now();
    reserved.release();
    let frame = timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(released_at.elapsed() >= Duration::from_millis(850));
    let Some(Payload::ProbeTask(task)) = decode_envelope(&frame.bytes).unwrap() else {
        panic!("预期收到监测任务");
    };
    assert_eq!(task.service_id, service.id as u64);
    assert_ne!(task.task_id, full_task);
    let rejected = pikalot_protocol::ProbeTask {
        task_id: full_task,
        ..task.clone()
    };
    reply_probe(&mut socket, &rejected, Some(99.0), None).await;
    reply_probe(&mut socket, &task, Some(11.0), None).await;
    assert!(timeout(Duration::from_millis(1100), rx.recv())
        .await
        .is_err());
    assert_eq!(
        stored_probes(&server).await,
        vec![(server.hub.now_ms(), 11.0)]
    );
    stop.cancel();
    worker.await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn monitor_probe_spreads_dispatch_across_covered_nodes() {
    use pikalot_core::monitoring::{self, MonitoringEvents, ServiceConfig, ServiceWrite};
    let server = TestServer::start(AgentConfig::default()).await;
    let events = MonitoringEvents::default();
    let stop = CancellationToken::new();
    let worker = crate::service::probe_scheduler::start(
        server.db.clone(),
        server.hub.clone(),
        &events,
        2,
        stop.clone(),
        None,
    );
    let mut first = monitor_node(
        &server,
        "550e8400-e29b-41d4-a716-446655440206",
        master_protocol_version(),
    )
    .await;
    let mut second = monitor_node(
        &server,
        "550e8400-e29b-41d4-a716-446655440207",
        master_protocol_version() + 1,
    )
    .await;
    monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Create { owner_id: 1 },
        ServiceConfig {
            name: "错峰监测".into(),
            target: "https://example.com".into(),
            interval_secs: 1,
            use_default_interval: false,
            ..ServiceConfig::default()
        },
        server.hub.now_ms(),
    )
    .await
    .unwrap();
    let (first_at, second_at) = tokio::join!(
        async {
            next_probe(&mut first).await;
            Instant::now()
        },
        async {
            next_probe(&mut second).await;
            Instant::now()
        },
    );
    assert!(second_at - first_at >= Duration::from_millis(350));
    let next = next_probe(&mut first).await;
    assert!(first_at.elapsed() >= Duration::from_millis(900));
    assert_ne!(next.task_id, next_probe(&mut second).await.task_id);
    stop.cancel();
    worker.await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn monitor_probe_results_keep_partial_group_across_reconnect_and_reject_old_tasks() {
    use pikalot_core::monitoring::{self, MonitoringEvents, ServiceConfig, ServiceWrite};
    let server = TestServer::start(AgentConfig::default()).await;
    let events = MonitoringEvents::default();
    let stop = CancellationToken::new();
    let worker = crate::service::probe_scheduler::start(
        server.db.clone(),
        server.hub.clone(),
        &events,
        2,
        stop.clone(),
        None,
    );
    let uuid = "550e8400-e29b-41d4-a716-446655440203";
    let mut socket = monitor_node(&server, uuid, master_protocol_version()).await;
    let node_id = server.hub.snapshot_states()[0].node_id;
    let mut other = monitor_node(
        &server,
        "550e8400-e29b-41d4-a716-446655440204",
        master_protocol_version(),
    )
    .await;
    let id = monitoring::save(
        &server.db,
        &events,
        ServiceWrite::Create { owner_id: 1 },
        ServiceConfig {
            name: "证书监测".into(),
            target: "https://example.com".into(),
            interval_secs: 1,
            use_default_interval: false,
            cover: "include".into(),
            server_ids: vec![node_id],
            ..ServiceConfig::default()
        },
        server.hub.now_ms(),
    )
    .await
    .unwrap()
    .id;
    let first = next_probe(&mut socket).await;
    let mut cert = pikalot_protocol::probe_result::Certificate {
        not_after: 2_000_000_000_000,
        issuer: "测试颁发者".into(),
        sha256: "a".repeat(64),
        verified: Some(true),
    };
    reply_probe(&mut other, &first, Some(999.0), None).await;
    reply_probe(&mut socket, &first, Some(20.0), Some(cert.clone())).await;
    let old = next_probe(&mut socket).await;
    assert!(stored_probes(&server).await.is_empty());
    assert_eq!(
        monitoring::list(&server.db, None, server.hub.large_packet_support())
            .await
            .unwrap()[0]
            .certificate
            .as_ref()
            .unwrap()
            .sha256,
        cert.sha256
    );
    assert!(server.hub.disconnect_node(node_id));
    assert!(client_recv_payload(&mut socket).await.is_none());
    let mut socket = monitor_node(&server, uuid, master_protocol_version()).await;
    let current = next_probe(&mut socket).await;
    assert_ne!(current.task_id, old.task_id);
    let last_ts = server.clock.fetch_add(10, Ordering::SeqCst) + 10;
    cert.sha256 = "b".repeat(64);
    reply_probe(&mut socket, &old, Some(999.0), None).await;
    reply_probe(&mut socket, &current, None, Some(cert.clone())).await;
    reply_probe(&mut socket, &current, Some(999.0), None).await;
    let third = next_probe(&mut socket).await;
    assert_eq!(stored_probes(&server).await, vec![(last_ts, 20.0)]);
    assert_eq!(
        monitoring::list(&server.db, None, server.hub.large_packet_support())
            .await
            .unwrap()[0]
            .certificate
            .as_ref()
            .unwrap()
            .sha256,
        cert.sha256
    );
    reply_probe(&mut socket, &third, None, None).await;
    let fourth = next_probe(&mut socket).await;
    let zero_ts = server.clock.fetch_add(10, Ordering::SeqCst) + 10;
    reply_probe(&mut socket, &fourth, None, None).await;
    let fifth = next_probe(&mut socket).await;
    assert_eq!(
        stored_probes(&server).await,
        vec![(last_ts, 20.0), (zero_ts, 0.0)]
    );
    reply_probe(&mut socket, &fifth, Some(0.0), None).await;
    let sixth = next_probe(&mut socket).await;
    let mixed_ts = server.clock.fetch_add(10, Ordering::SeqCst) + 10;
    reply_probe(&mut socket, &sixth, None, None).await;
    let seventh = next_probe(&mut socket).await;
    assert_eq!(
        stored_probes(&server).await,
        vec![(last_ts, 20.0), (zero_ts, 0.0), (mixed_ts, 0.0)]
    );
    monitoring::delete(&server.db, &events, None, vec![id])
        .await
        .unwrap();
    reply_probe(&mut socket, &seventh, Some(44.0), None).await;
    assert!(timeout(Duration::from_millis(1100), socket.next())
        .await
        .is_err());
    monitoring::write_probe_result(
        &server.db,
        monitoring::ProbeWrite {
            node_id,
            service_id: id,
            kind: "http".into(),
            target: "https://example.com".into(),
            received_at: mixed_ts + 10,
            latency_ms: Some(44.0),
            packet_loss: Some(0.0),
            certificate: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(stored_probes(&server).await.len(), 3);
    stop.cancel();
    worker.await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn monitor_probe_node_deletion_triggers_background_cleanup() {
    let server = TestServer::start(AgentConfig::default()).await;
    let stop = CancellationToken::new();
    let cleanup = crate::service::probe_scheduler::ProbeCleanup::default();
    let worker = cleanup.start(server.db.clone(), server.hub.clone(), stop.clone());
    server.hub.register_probe_cleanup(cleanup);
    let _socket = monitor_node(
        &server,
        "550e8400-e29b-41d4-a716-446655440205",
        master_protocol_version(),
    )
    .await;
    let node_id = server.hub.snapshot_states()[0].node_id;
    let now = server.hub.now_ms();
    server
        .db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO services (id, owner_id, name, target, created_at, updated_at)
            VALUES (1, 1, '测试', 'https://example.com', ?1, ?1)",
                [now],
            )?;
            tx.execute(
                "INSERT INTO probe_records (node_id, ts, service_id, latency_ms)
            VALUES (?1, ?2, 1, 5)",
                [node_id, now],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(server.hub.delete_nodes(vec![node_id], None).await.unwrap());
    timeout(Duration::from_secs(2), async {
        while !stored_probes(&server).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.cancel();
    worker.await.unwrap();
    server.shutdown().await;
}

async fn expect_closed(socket: &mut ClientSocket, limit: Duration) {
    let deadline = Instant::now() + limit;
    loop {
        match timeout_at(deadline, socket.next()).await {
            Ok(Some(Ok(ClientMessage::Close(_)))) | Ok(Some(Err(_))) | Ok(None) => return,
            Ok(Some(Ok(ClientMessage::Ping(_)))) | Ok(Some(Ok(ClientMessage::Pong(_)))) => {
                continue;
            }
            Ok(Some(Ok(other))) => panic!("expected close, got {other:?}"),
            Err(_) => panic!("connection was not closed within {limit:?}"),
        }
    }
}

#[derive(Default)]
struct RecordingSink {
    samples: AtomicUsize,
    flushes: AtomicUsize,
    commits: AtomicUsize,
    removals: Mutex<Vec<i64>>,
}

impl MetricsSink for RecordingSink {
    fn on_metrics(&self, _sample: &MetricsSample) {
        self.samples.fetch_add(1, Ordering::SeqCst);
    }

    fn flush_in_tx(
        &self,
        tx: &pikalot_core::storage::Transaction<'_>,
        _now_ms: i64,
        _reason: FlushReason,
    ) -> CoreResult<()> {
        let _: i64 = tx.query_row("SELECT 1", [], |row| row.get(0))?;
        self.flushes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn on_flush_committed(&self, _now_ms: i64, _reason: FlushReason) {
        self.commits.fetch_add(1, Ordering::SeqCst);
    }

    fn on_node_removed(&self, node_id: i64) {
        self.removals.lock().unwrap().push(node_id);
    }
}

#[tokio::test]
async fn reject_invalid_secret_and_owner_mismatch() {
    let server = TestServer::start(AgentConfig::default()).await;
    let member_secret = "member-secret-0123456789abcdef01";
    server.add_member("member1", member_secret).await;
    let uuid = "550e8400-e29b-41d4-a716-446655440001";

    // 1. 密钥错误 -> Reject(AuthFailed) 并关闭
    let mut bad = server.connect().await;
    let mut bad_hello = sample_hello("wrong-secret", uuid);
    bad_hello.probe = true;
    client_send(&mut bad, Payload::Hello(bad_hello)).await;
    match client_recv_payload(&mut bad).await {
        Some(Payload::Reject(reject)) => {
            assert_eq!(reject.reason, RejectReason::AuthFailed as i32);
        }
        other => panic!("expected Reject(AuthFailed), got {other:?}"),
    }
    expect_closed(&mut bad, Duration::from_secs(2)).await;
    server.assert_no_automatic_block();

    // 2. 管理员密钥首次登记成功
    let mut admin_ws = server.connect().await;
    client_send(
        &mut admin_ws,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    match client_recv_payload(&mut admin_ws).await {
        Some(Payload::Welcome(welcome)) => {
            assert_eq!(welcome.protocol_version, master_protocol_version());
        }
        other => panic!("expected Welcome, got {other:?}"),
    }

    // 3. 成员密钥使用同一 UUID -> Reject(OwnerMismatch)
    let mut other_ws = server.connect().await;
    client_send(
        &mut other_ws,
        Payload::Hello(sample_hello(member_secret, uuid)),
    )
    .await;
    match client_recv_payload(&mut other_ws).await {
        Some(Payload::Reject(reject)) => {
            assert_eq!(reject.reason, RejectReason::OwnerMismatch as i32);
        }
        other => panic!("expected Reject(OwnerMismatch), got {other:?}"),
    }
    expect_closed(&mut other_ws, Duration::from_secs(2)).await;
    server.assert_no_automatic_block();

    server.shutdown().await;
}

#[tokio::test]
async fn changed_authentication_after_precheck_is_rejected_without_block() {
    let server = TestServer::start(AgentConfig::default()).await;
    let member_secret = "member-secret-0123456789abcdef01";
    server.add_member("member1", member_secret).await;
    let uuid = "550e8400-e29b-41d4-a716-446655440001";

    for (expected, sql) in [
        (
            RejectReason::OwnerMismatch,
            "INSERT INTO nodes (uuid, owner_id, name)
             SELECT ?1, id, '测试节点' FROM users WHERE username = 'member1'",
        ),
        (
            RejectReason::AuthFailed,
            "UPDATE users SET agent_secret = 'rotated-secret-0123456789abcdef'
             WHERE id = (SELECT owner_id FROM nodes WHERE uuid = ?1)",
        ),
    ] {
        let guard = server.hub.lock_uuid(uuid).await;
        let mut socket = server.connect().await;
        let secret = if expected == RejectReason::OwnerMismatch {
            &server.admin_secret
        } else {
            member_secret
        };
        client_send(&mut socket, Payload::Hello(sample_hello(secret, uuid))).await;
        // 连接等待 UUID 锁时已通过只读预检。
        tokio::time::timeout(Duration::from_secs(2), async {
            while server.hub.inner.uuid_locks.lock().unwrap()[uuid].strong_count() == 1 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        server
            .db
            .write(move |tx| {
                tx.execute(sql, [uuid])?;
                Ok(())
            })
            .await
            .unwrap();
        drop(guard);

        match client_recv_payload(&mut socket).await {
            Some(Payload::Reject(reject)) => assert_eq!(reject.reason, expected as i32),
            other => panic!("expected Reject({expected:?}), got {other:?}"),
        }
        expect_closed(&mut socket, Duration::from_secs(2)).await;
        server.assert_no_automatic_block();
    }

    server.shutdown().await;
}

#[tokio::test]
async fn register_reconnect_metrics_host_info_public_ip_and_offline() {
    let server = TestServer::start(AgentConfig::default()).await;
    let sink = Arc::new(RecordingSink::default());
    server.hub.register_metrics_sink(sink.clone());
    let mut events = server.hub.subscribe_events();
    let uuid = "550e8400-e29b-41d4-a716-446655440002";

    // 首次连接登记
    let mut ws = server.connect().await;
    client_send(
        &mut ws,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut ws).await,
        Some(Payload::Welcome(_))
    ));

    let node_id = match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Online(ev) => {
            assert!(ev.is_new);
            assert_eq!(ev.uuid, uuid);
            assert!(ev.protocol_matched);
            ev.node_id
        }
        other => panic!("expected Online, got {other:?}"),
    };

    // 发送 HostInfo、Metrics、PublicIp
    client_send(
        &mut ws,
        Payload::HostInfo(HostInfo {
            platform: "Debian".into(),
            platform_version: "12".into(),
            cpu_model: "Example CPU".into(),
            cpu_cores: 2,
            mem_total: 2048,
            swap_total: 512,
            disk_total: 10240,
            virtualization: Some("kvm".into()),
            boot_time: 1_700_000_000_000,
            supports_terminal: true,
            supports_large_packet: true,
        }),
    )
    .await;
    client_send(
        &mut ws,
        Payload::Metrics(Metrics {
            cpu: 25.5,
            mem_used: 1024,
            swap_used: 128,
            disk_used: 4096,
            net_up_speed: 512.0,
            net_down_speed: 1024.0,
            net_up_total: 10_000,
            net_down_total: 20_000,
            uptime: 3600,
            boot_time: 1_700_000_000_000,
            load1: Some(0.5),
            load5: Some(0.4),
            load15: Some(0.3),
            tcp_count: Some(10),
            udp_count: Some(2),
            process_count: Some(50),
            temperature: Some(42.5),
        }),
    )
    .await;
    client_send(
        &mut ws,
        Payload::PublicIp(PublicIp {
            ipv4: Some("203.0.113.5".into()),
            ipv6: Some("2001:db8::5".into()),
            use_ipv6_for_region: false,
        }),
    )
    .await;

    // 等待 PublicIpChanged 事件（说明前面的 HostInfo 与 Metrics 也已顺序处理完毕）
    match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::PublicIpChanged(ev) => {
            assert_eq!(ev.node_id, node_id);
            assert_eq!(ev.ipv4.as_deref(), Some("203.0.113.5"));
            assert_eq!(ev.ipv6.as_deref(), Some("2001:db8::5"));
        }
        other => panic!("expected PublicIpChanged, got {other:?}"),
    }

    let now = server.clock.load(Ordering::SeqCst);
    let state = server.hub.node_state(node_id).unwrap();
    assert!(state.is_online(now));
    assert!(state.is_public_online(now));
    assert_eq!(state.metrics.as_ref().unwrap().cpu, 25.5);
    assert_eq!(sink.samples.load(Ordering::SeqCst), 1);

    // 超过 30 秒无帧视为离线；收到 Ping 后刷新最后活跃时间恢复在线
    assert!(!state.is_online(now + ONLINE_THRESHOLD_MS + 1));
    server.clock.fetch_add(40_000, Ordering::SeqCst);
    ws.send(ClientMessage::Ping(Default::default()))
        .await
        .unwrap();
    let refreshed_now = server.clock.load(Ordering::SeqCst);
    timeout(Duration::from_secs(2), async {
        loop {
            if server
                .hub
                .node_state(node_id)
                .unwrap()
                .is_online(refreshed_now)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    // 刷盘并校验 last_metrics 与 MetricsSink 同事务执行
    server.hub.flush_dirty_metrics().await.unwrap();
    assert_eq!(sink.flushes.load(Ordering::SeqCst), 1);
    assert_eq!(sink.commits.load(Ordering::SeqCst), 1);
    let (host_info_json, last_metrics_json): (Option<String>, Option<String>) = server
        .db
        .read(move |conn| {
            Ok(conn.query_row(
                "SELECT host_info, last_metrics FROM nodes WHERE id = ?1",
                [node_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .await
        .unwrap();
    assert!(host_info_json.unwrap().contains("\"arch\":\"x86_64\""));
    assert!(last_metrics_json.unwrap().contains("\"cpu\":25.5"));

    // 断开连接后立即离线，并保留最后一次动态值
    ws.close(None).await.unwrap();
    match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Offline(ev) => assert_eq!(ev.node_id, node_id),
        other => panic!("expected Offline, got {other:?}"),
    }
    // 控制连接已断开，在线判定只看最后活跃时间：未超过 30 秒仍在线，超过后离线
    let offline_state = server.hub.node_state(node_id).unwrap();
    assert!(!offline_state.connected);
    assert!(offline_state.is_online(refreshed_now + ONLINE_THRESHOLD_MS));
    assert!(!offline_state.is_online(refreshed_now + ONLINE_THRESHOLD_MS + 1));
    assert_eq!(offline_state.metrics.as_ref().unwrap().cpu, 25.5);

    // 重连复用同一节点
    let mut ws2 = server.connect().await;
    let mut hello2 = sample_hello(&server.admin_secret, uuid);
    hello2.agent_version = "0.2.0".into();
    client_send(&mut ws2, Payload::Hello(hello2)).await;
    assert!(matches!(
        client_recv_payload(&mut ws2).await,
        Some(Payload::Welcome(_))
    ));
    match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Online(ev) => {
            assert!(!ev.is_new);
            assert_eq!(ev.node_id, node_id);
            assert_eq!(ev.agent_version, "0.2.0");
        }
        other => panic!("expected Online(reconnect), got {other:?}"),
    }

    server.shutdown().await;
}

#[tokio::test]
async fn same_uuid_replaces_old_connection_without_marking_offline() {
    let server = TestServer::start(AgentConfig::default()).await;
    let mut events = server.hub.subscribe_events();
    let uuid = "550e8400-e29b-41d4-a716-446655440003";

    let mut conn1 = server.connect().await;
    client_send(
        &mut conn1,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut conn1).await,
        Some(Payload::Welcome(_))
    ));
    let node_id = match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Online(ev) => ev.node_id,
        other => panic!("expected Online, got {other:?}"),
    };

    // 同一 UUID 建立新连接
    let mut conn2 = server.connect().await;
    client_send(
        &mut conn2,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut conn2).await,
        Some(Payload::Welcome(_))
    ));

    // 旧连接被关闭
    expect_closed(&mut conn1, Duration::from_secs(2)).await;
    drop(conn1);
    tokio::time::sleep(Duration::from_millis(50)).await;

    // 节点仍在线，且期间没有 Offline 事件
    let now = server.clock.load(Ordering::SeqCst);
    assert!(server.hub.node_state(node_id).unwrap().is_online(now));
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, NodeEvent::Offline(_)),
            "旧连接替换不应触发 Offline 事件"
        );
    }

    // 下发命令应路由到新连接 conn2
    server
        .hub
        .send_command(node_id, Payload::ConfigGet(ConfigGet { request_id: 77 }))
        .await
        .unwrap();
    match client_recv_payload(&mut conn2).await {
        Some(Payload::ConfigGet(req)) => assert_eq!(req.request_id, 77),
        other => panic!("expected ConfigGet on conn2, got {other:?}"),
    }

    server.shutdown().await;
}

#[tokio::test]
async fn probe_connection_does_not_affect_state_and_closes_after_delay() {
    let config = AgentConfig {
        probe_close_delay: Duration::from_millis(150),
        ..AgentConfig::default()
    };
    let server = TestServer::start(config).await;
    let uuid = "550e8400-e29b-41d4-a716-446655440004";
    let unregistered_uuid = "550e8400-e29b-41d4-a716-446655440099";

    // 未登记 UUID 的探测连接：回 Welcome、不登记节点、到期自动关闭
    let mut probe_new = server.connect().await;
    let mut probe_hello = sample_hello(&server.admin_secret, unregistered_uuid);
    probe_hello.probe = true;
    client_send(&mut probe_new, Payload::Hello(probe_hello)).await;
    assert!(matches!(
        client_recv_payload(&mut probe_new).await,
        Some(Payload::Welcome(_))
    ));
    expect_closed(&mut probe_new, Duration::from_secs(2)).await;
    let count: i64 = server
        .db
        .read(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert_eq!(count, 0);

    // 已连接节点的探测连接：不影响现有连接与状态，且到期自动关闭
    let mut control = server.connect().await;
    client_send(
        &mut control,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut control).await,
        Some(Payload::Welcome(_))
    ));
    let node_id = server.hub.snapshot_states()[0].node_id;
    let seen_before = server.hub.node_state(node_id).unwrap().last_seen_at;

    server.clock.fetch_add(5_000, Ordering::SeqCst);
    let mut probe_existing = server.connect().await;
    let mut probe_hello2 = sample_hello(&server.admin_secret, uuid);
    probe_hello2.probe = true;
    probe_hello2.agent_version = "9.9.9".into();
    client_send(&mut probe_existing, Payload::Hello(probe_hello2)).await;
    assert!(matches!(
        client_recv_payload(&mut probe_existing).await,
        Some(Payload::Welcome(_))
    ));
    expect_closed(&mut probe_existing, Duration::from_secs(2)).await;

    // 现有控制连接与状态未受影响
    let state_after = server.hub.node_state(node_id).unwrap();
    assert!(state_after.connected);
    assert_eq!(state_after.last_seen_at, seen_before);
    server
        .hub
        .send_command(node_id, Payload::ConfigGet(ConfigGet { request_id: 99 }))
        .await
        .unwrap();
    assert!(matches!(
        client_recv_payload(&mut control).await,
        Some(Payload::ConfigGet(req)) if req.request_id == 99
    ));

    server.shutdown().await;
}

#[tokio::test]
async fn different_protocol_versions_process_known_messages() {
    let server = TestServer::start(AgentConfig::default()).await;
    let uuid = "550e8400-e29b-41d4-a716-446655440005";

    let mut ws = server.connect().await;
    let mut hello = sample_hello(&server.admin_secret, uuid);
    hello.protocol_version = master_protocol_version() + 1;
    client_send(&mut ws, Payload::Hello(hello)).await;
    match client_recv_payload(&mut ws).await {
        Some(Payload::Welcome(welcome)) => {
            assert_eq!(welcome.protocol_version, master_protocol_version());
        }
        other => panic!("expected Welcome, got {other:?}"),
    }

    let node_id = server.hub.snapshot_states()[0].node_id;
    let now = server.clock.load(Ordering::SeqCst);
    let state = server.hub.node_state(node_id).unwrap();
    assert!(!state.protocol_matched);
    assert!(state.is_public_online(now));

    ws.send(ClientMessage::Binary(vec![0xa2, 0x06, 0].into()))
        .await
        .unwrap();
    client_send(
        &mut ws,
        Payload::Metrics(Metrics {
            cpu: 50.0,
            ..Default::default()
        }),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server.hub.node_state(node_id).unwrap().metrics.is_some());

    server
        .hub
        .send_command(node_id, Payload::ConfigGet(ConfigGet { request_id: 1 }))
        .await
        .unwrap();
    assert!(
        matches!(client_recv_payload(&mut ws).await, Some(Payload::ConfigGet(req)) if req.request_id == 1)
    );

    // 基础通道指令（UpdateAgent / Uninstall）可正常下发并接收结果（含未知 status）
    server
        .hub
        .send_command(
            node_id,
            Payload::UpdateAgent(UpdateAgent {
                version: "0.2.0".into(),
            }),
        )
        .await
        .unwrap();
    assert!(matches!(
        client_recv_payload(&mut ws).await,
        Some(Payload::UpdateAgent(u)) if u.version == "0.2.0"
    ));

    let req_id = server.hub.next_request_id();
    let hub_clone = server.hub.clone();
    let waiter = tokio::spawn(async move {
        hub_clone
            .send_and_wait_result(
                node_id,
                Payload::Uninstall(Uninstall { request_id: req_id }),
                Duration::from_secs(2),
                |res| match &res.payload {
                    AgentResultPayload::UninstallResult(r) if r.request_id == req_id => {
                        Some(r.clone())
                    }
                    _ => None,
                },
            )
            .await
    });

    match client_recv_payload(&mut ws).await {
        Some(Payload::Uninstall(u)) => assert_eq!(u.request_id, req_id),
        other => panic!("expected Uninstall, got {other:?}"),
    }
    client_send(
        &mut ws,
        Payload::UninstallResult(UninstallResult {
            request_id: req_id,
            status: 99,
            error: "unknown status detail".into(),
        }),
    )
    .await;
    let uninstall_res = waiter.await.unwrap().unwrap();
    assert_eq!(uninstall_res.status, 99);
    assert_eq!(uninstall_res.error, "unknown status detail");

    server.shutdown().await;
}

#[tokio::test]
async fn frame_limit_and_hello_timeout_disconnect() {
    let config = AgentConfig {
        hello_timeout: Duration::from_millis(150),
        ..AgentConfig::default()
    };
    let server = TestServer::start(config).await;

    // 1. 握手超时断开
    let mut idle_ws = server.connect().await;
    expect_closed(&mut idle_ws, Duration::from_secs(2)).await;

    // 2. 超过 2 MiB 帧上限断开
    let mut big_ws = server.connect_unlimited_client().await;
    let oversized = vec![0u8; MAX_CONTROL_FRAME + 16];
    let _ = big_ws.send(ClientMessage::Binary(oversized.into())).await;
    expect_closed(&mut big_ws, Duration::from_secs(2)).await;

    server.shutdown().await;
}

#[tokio::test]
async fn disconnect_by_node_and_by_port() {
    let server = TestServer::start(AgentConfig::default()).await;
    let uuid = "550e8400-e29b-41d4-a716-446655440006";

    let mut ws1 = server.connect().await;
    client_send(
        &mut ws1,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut ws1).await,
        Some(Payload::Welcome(_))
    ));
    let node_id = server.hub.snapshot_states()[0].node_id;

    assert_eq!(server.hub.disconnect_port(server.port), 1);
    expect_closed(&mut ws1, Duration::from_secs(2)).await;

    let mut ws2 = server.connect().await;
    client_send(
        &mut ws2,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut ws2).await,
        Some(Payload::Welcome(_))
    ));
    assert!(server.hub.disconnect_node(node_id));
    expect_closed(&mut ws2, Duration::from_secs(2)).await;

    server.shutdown().await;
}

fn sample_metrics(cpu: f64) -> NodeMetrics {
    NodeMetrics {
        cpu,
        mem_used: 1024,
        swap_used: 0,
        disk_used: 2048,
        net_up_speed: 10.0,
        net_down_speed: 20.0,
        net_up_total: 1000,
        net_down_total: 2000,
        uptime: 100,
        boot_time: 1_700_000_000_000,
        load1: None,
        load5: None,
        load15: None,
        tcp_count: None,
        udp_count: None,
        process_count: None,
        temperature: None,
    }
}

#[tokio::test]
async fn blocked_write_times_out_and_cancels_immediately_on_shutdown() {
    // 1. 慢节点阻塞写操作按 write_timeout（而非 90 秒 idle_timeout）断开
    let server = TestServer::start(AgentConfig {
        idle_timeout: Duration::from_secs(90),
        write_timeout: Duration::from_millis(150),
        ..AgentConfig::default()
    })
    .await;
    let mut events = server.hub.subscribe_events();
    let uuid = "550e8400-e29b-41d4-a716-446655440011";
    let mut ws = server.connect().await;
    client_send(
        &mut ws,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut ws).await,
        Some(Payload::Welcome(_))
    ));
    let node_id = match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Online(ev) => ev.node_id,
        other => panic!("expected Online, got {other:?}"),
    };

    // 停止从客户端读取，连续下发大帧塞满 TCP 发送缓冲与发送队列，使服务端 sink.send 阻塞
    let big_payload = "x".repeat(512 * 1024);
    for _ in 1..=256u64 {
        let res = timeout(
            Duration::from_millis(300),
            server.hub.send_command(
                node_id,
                Payload::UpdateAgent(UpdateAgent {
                    version: big_payload.clone(),
                }),
            ),
        )
        .await;
        match res {
            Ok(Ok(())) => continue,
            Ok(Err(_)) | Err(_) => break,
        }
    }
    match timeout(Duration::from_secs(2), events.recv())
        .await
        .expect("阻塞写应在 write_timeout 内触发断开而非等待 90s idle_timeout")
        .unwrap()
    {
        NodeEvent::Offline(ev) => assert_eq!(ev.node_id, node_id),
        other => panic!("expected Offline, got {other:?}"),
    }
    drop(ws);
    server.shutdown().await;

    // 2. 写操作阻塞期间触发停机（shutdown），应立即中断写并退出（远小于 5 秒写超时与 10 秒停机上限）
    let server2 = TestServer::start(AgentConfig {
        idle_timeout: Duration::from_secs(90),
        write_timeout: Duration::from_secs(5),
        ..AgentConfig::default()
    })
    .await;
    let mut events2 = server2.hub.subscribe_events();
    let mut ws2 = server2.connect().await;
    client_send(
        &mut ws2,
        Payload::Hello(sample_hello(&server2.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut ws2).await,
        Some(Payload::Welcome(_))
    ));
    let node_id2 = match timeout(Duration::from_secs(2), events2.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Online(ev) => ev.node_id,
        other => panic!("expected Online, got {other:?}"),
    };

    let mut filled = false;
    for _ in 1..=512u64 {
        let res = timeout(
            Duration::from_millis(100),
            server2.hub.send_command(
                node_id2,
                Payload::UpdateAgent(UpdateAgent {
                    version: big_payload.clone(),
                }),
            ),
        )
        .await;
        if res.is_err() {
            filled = true;
            break;
        }
    }
    assert!(filled, "未能填满发送队列以触发写阻塞");

    let start = Instant::now();
    timeout(Duration::from_secs(1), server2.hub.shutdown())
        .await
        .expect("停机时阻塞写必须立即中断退出");
    assert!(start.elapsed() < Duration::from_secs(1));
    drop(ws2);
    server2.port_closing.cancel();
    let _ = server2.server_task.await;
}

#[tokio::test]
async fn stale_connection_cannot_overwrite_state_db_metrics_or_results() {
    struct BaselineFkSink {
        pending: Mutex<Vec<i64>>,
    }
    impl MetricsSink for BaselineFkSink {
        fn on_metrics(&self, sample: &MetricsSample) {
            self.pending.lock().unwrap().push(sample.node_id);
        }
        fn flush_in_tx(
            &self,
            tx: &pikalot_core::storage::Transaction<'_>,
            _now_ms: i64,
            _reason: FlushReason,
        ) -> CoreResult<()> {
            let ids = self.pending.lock().unwrap().clone();
            for node_id in ids {
                tx.execute(
                    "INSERT INTO transfer_baselines (node_id, boot_time, rx_total, tx_total)
                     VALUES (?1, 1, 10, 20)
                     ON CONFLICT(node_id) DO UPDATE SET rx_total = excluded.rx_total",
                    [node_id],
                )?;
            }
            Ok(())
        }
        fn on_flush_committed(&self, _now_ms: i64, _reason: FlushReason) {
            self.pending.lock().unwrap().clear();
        }
        fn on_node_removed(&self, node_id: i64) {
            self.pending.lock().unwrap().retain(|id| *id != node_id);
        }
    }

    let server = TestServer::start(AgentConfig::default()).await;
    let sink = Arc::new(RecordingSink::default());
    server.hub.register_metrics_sink(sink.clone());

    let uuid = "550e8400-e29b-41d4-a716-446655440012";
    let hello = sample_hello(&server.admin_secret, uuid);
    let reg = match node::authenticate_hello(
        &server.db,
        HelloRegistration {
            secret: server.admin_secret.clone(),
            uuid: uuid.into(),
            protocol_version: hello.protocol_version,
            agent_version: hello.agent_version.clone(),
            server_address: hello.server_address.clone(),
            tls: false,
            force_update_disabled: false,
            remote_uninstall_disabled: false,
            probe: false,
            now_ms: 10_000,
        },
    )
    .await
    .unwrap()
    {
        AuthOutcome::Connected(reg) => *reg,
        other => panic!("unexpected: {other:?}"),
    };
    let node_id = reg.id;

    let (tx1, _rx1) = mpsc::channel(8);
    let (tx2, _rx2) = mpsc::channel(8);
    let conn1 = server.hub.register_connection(
        &reg,
        &hello,
        server.port,
        tx1,
        CancellationToken::new(),
        10_000,
    );
    let conn2 = server.hub.register_connection(
        &reg,
        &hello,
        server.port,
        tx2,
        CancellationToken::new(),
        20_000,
    );

    // 新连接 conn2 写入新指标、HostInfo、PublicIp
    assert!(server
        .hub
        .record_metrics(node_id, conn2, sample_metrics(80.0), 21_000));
    handle_uplink_payload(
        &server.hub,
        node_id,
        conn2,
        uuid,
        "x86_64",
        Payload::HostInfo(HostInfo {
            platform: "Ubuntu".into(),
            platform_version: "24.04".into(),
            cpu_model: "New CPU".into(),
            cpu_cores: 8,
            mem_total: 8192,
            swap_total: 0,
            disk_total: 40960,
            virtualization: Some("kvm".into()),
            boot_time: 1_700_000_000_000,
            supports_terminal: true,
            supports_large_packet: true,
        }),
        22_000,
    )
    .await;
    handle_uplink_payload(
        &server.hub,
        node_id,
        conn2,
        uuid,
        "x86_64",
        Payload::PublicIp(PublicIp {
            ipv4: Some("203.0.113.20".into()),
            ipv6: None,
            use_ipv6_for_region: false,
        }),
        23_000,
    )
    .await;

    let mut events = server.hub.subscribe_events();
    let mut results = server.hub.subscribe_results();

    // 旧连接 conn1 尝试更新状态、投递指标、发结果与落库 HostInfo/PublicIp，全部应被拒绝
    assert!(!server.hub.touch_last_seen(node_id, conn1, 15_000));
    assert!(!server
        .hub
        .record_metrics(node_id, conn1, sample_metrics(10.0), 15_000));
    assert!(!server.hub.emit_result(
        node_id,
        conn1,
        15_000,
        AgentResultPayload::UninstallResult(UninstallResult {
            request_id: 1,
            status: 1,
            error: String::new(),
        }),
    ));
    handle_uplink_payload(
        &server.hub,
        node_id,
        conn1,
        uuid,
        "x86_64",
        Payload::HostInfo(HostInfo {
            platform: "OldOS".into(),
            platform_version: "1".into(),
            cpu_model: "Old CPU".into(),
            cpu_cores: 1,
            mem_total: 1024,
            swap_total: 0,
            disk_total: 1024,
            virtualization: None,
            boot_time: 1_700_000_000_000,
            supports_terminal: false,
            supports_large_packet: false,
        }),
        15_000,
    )
    .await;
    handle_uplink_payload(
        &server.hub,
        node_id,
        conn1,
        uuid,
        "x86_64",
        Payload::PublicIp(PublicIp {
            ipv4: Some("198.51.100.1".into()),
            ipv6: None,
            use_ipv6_for_region: false,
        }),
        15_000,
    )
    .await;

    let state = server.hub.node_state(node_id).unwrap();
    assert_eq!(state.last_seen_at, Some(21_000));
    assert_eq!(state.metrics.as_ref().unwrap().cpu, 80.0);
    assert_eq!(sink.samples.load(Ordering::SeqCst), 1);
    assert!(events.try_recv().is_err());
    assert!(results.try_recv().is_err());

    let (host_info_json, ipv4): (String, Option<String>) = server
        .db
        .read(move |conn| {
            Ok(conn.query_row(
                "SELECT host_info, ipv4 FROM nodes WHERE id = ?1",
                [node_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .await
        .unwrap();
    assert!(host_info_json.contains("\"platform\":\"Ubuntu\""));
    assert_eq!(ipv4.as_deref(), Some("203.0.113.20"));

    // 节点删除后，在途指标不再投递给接入点，避免同事务写 transfer_baselines 时外键失败回滚其他节点
    let fk_sink = Arc::new(BaselineFkSink {
        pending: Mutex::new(Vec::new()),
    });
    server.hub.register_metrics_sink(fk_sink);
    let uuid2 = "550e8400-e29b-41d4-a716-446655440013";
    let reg2 = match node::authenticate_hello(
        &server.db,
        HelloRegistration {
            secret: server.admin_secret.clone(),
            uuid: uuid2.into(),
            protocol_version: hello.protocol_version,
            agent_version: hello.agent_version.clone(),
            server_address: hello.server_address.clone(),
            tls: false,
            force_update_disabled: false,
            remote_uninstall_disabled: false,
            probe: false,
            now_ms: 30_000,
        },
    )
    .await
    .unwrap()
    {
        AuthOutcome::Connected(reg) => *reg,
        other => panic!("unexpected: {other:?}"),
    };
    let (tx3, _rx3) = mpsc::channel(8);
    let conn3 = server.hub.register_connection(
        &reg2,
        &hello,
        server.port,
        tx3,
        CancellationToken::new(),
        30_000,
    );
    assert!(server
        .hub
        .record_metrics(reg2.id, conn3, sample_metrics(42.0), 31_000));
    assert!(server
        .hub
        .record_metrics(node_id, conn2, sample_metrics(44.0), 31_000));

    server
        .hub
        .delete_node_with(node_id, move |tx| {
            tx.execute("DELETE FROM nodes WHERE id = ?1", [node_id])?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(!server
        .hub
        .record_metrics(node_id, conn2, sample_metrics(99.0), 32_000));
    server.hub.flush_dirty_metrics().await.unwrap();

    let baseline_count: i64 = server
        .db
        .read(move |conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM transfer_baselines WHERE node_id = ?1",
                [reg2.id],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(baseline_count, 1);

    server.shutdown().await;
}

#[tokio::test]
async fn online_and_offline_events_preserve_state_change_order() {
    let server = TestServer::start(AgentConfig::default()).await;
    let uuid = "550e8400-e29b-41d4-a716-446655440014";
    let hello = sample_hello(&server.admin_secret, uuid);
    let reg = match node::authenticate_hello(
        &server.db,
        HelloRegistration {
            secret: server.admin_secret.clone(),
            uuid: uuid.into(),
            protocol_version: hello.protocol_version,
            agent_version: hello.agent_version.clone(),
            server_address: hello.server_address.clone(),
            tls: false,
            force_update_disabled: false,
            remote_uninstall_disabled: false,
            probe: false,
            now_ms: 1000,
        },
    )
    .await
    .unwrap()
    {
        AuthOutcome::Connected(reg) => *reg,
        other => panic!("unexpected: {other:?}"),
    };

    // 反复并发竞争“旧连接注销”与“新连接注册”，事件顺序必须与锁内状态变更一致：
    // 要么先 Offline 再 Online，要么仅 Online，绝不允许先 Online 再 Offline。
    for round in 0..50 {
        let (tx1, _rx1) = mpsc::channel(4);
        let conn1 = server.hub.register_connection(
            &reg,
            &hello,
            server.port,
            tx1,
            CancellationToken::new(),
            2000 + round * 10,
        );
        let mut events = server.hub.subscribe_events();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));

        let hub_unreg = server.hub.clone();
        let b1 = barrier.clone();
        let uuid_owned = uuid.to_owned();
        let t_unreg = tokio::spawn(async move {
            b1.wait().await;
            hub_unreg.unregister_connection(reg.id, uuid_owned, conn1);
        });

        let hub_reg = server.hub.clone();
        let b2 = barrier.clone();
        let reg_clone = reg.clone();
        let hello_clone = hello.clone();
        let port = server.port;
        let t_reg = tokio::spawn(async move {
            let (tx2, _rx2) = mpsc::channel(4);
            b2.wait().await;
            hub_reg.register_connection(
                &reg_clone,
                &hello_clone,
                port,
                tx2,
                CancellationToken::new(),
                2005 + round * 10,
            );
        });

        t_unreg.await.unwrap();
        t_reg.await.unwrap();

        let mut received = Vec::new();
        while let Ok(ev) = events.try_recv() {
            received.push(ev);
        }
        assert!(server.hub.node_state(reg.id).unwrap().connected);
        match received.as_slice() {
            [NodeEvent::Online(_)] | [NodeEvent::Offline(_), NodeEvent::Online(_)] => {}
            other => panic!("round {round}: 非法事件顺序 {other:?}"),
        }
    }

    server.shutdown().await;
}

#[tokio::test]
async fn send_command_fails_immediately_after_loop_exit_before_close_finishes() {
    let server = TestServer::start(AgentConfig::default()).await;
    let mut events = server.hub.subscribe_events();
    let uuid = "550e8400-e29b-41d4-a716-446655440015";

    let mut ws = server.connect().await;
    client_send(
        &mut ws,
        Payload::Hello(sample_hello(&server.admin_secret, uuid)),
    )
    .await;
    assert!(matches!(
        client_recv_payload(&mut ws).await,
        Some(Payload::Welcome(_))
    ));
    let node_id = match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Online(ev) => ev.node_id,
        other => panic!("expected Online, got {other:?}"),
    };

    // 模拟在断开瞬间已拿到 outbound sender 的并发下发调用
    let cloned_tx = server
        .hub
        .inner
        .hub_state
        .read()
        .unwrap()
        .connections
        .get(&node_id)
        .unwrap()
        .outbound
        .clone();

    assert!(server.hub.disconnect_node(node_id));
    match timeout(Duration::from_secs(2), events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        NodeEvent::Offline(ev) => assert_eq!(ev.node_id, node_id),
        other => panic!("expected Offline, got {other:?}"),
    }

    // 注销完成时发送队列已丢弃，新旧下发都必须立即报错而不是入队丢失
    assert_eq!(
        server
            .hub
            .send_command(node_id, Payload::ConfigGet(ConfigGet { request_id: 1 }))
            .await,
        Err(CommandError::NodeOffline)
    );
    assert!(cloned_tx
        .send(OutboundFrame {
            bytes: vec![1, 2, 3],
            flushed: None,
        })
        .await
        .is_err());

    drop(ws);
    server.shutdown().await;
}

#[tokio::test]
async fn serial_auth_registration_and_node_deletion() {
    let server = TestServer::start(AgentConfig::default()).await;

    // 场景一 A：握手在删除前完成只读预检，删除发生后不得再重新登记
    let uuid_del = "550e8400-e29b-41d4-a716-446655440016";
    let hello_del = sample_hello(&server.admin_secret, uuid_del);
    let initial = match node::authenticate_hello(
        &server.db,
        HelloRegistration {
            secret: server.admin_secret.clone(),
            uuid: uuid_del.into(),
            protocol_version: hello_del.protocol_version,
            agent_version: "0.1.0".into(),
            server_address: "example.com:8008".into(),
            tls: false,
            force_update_disabled: false,
            remote_uninstall_disabled: false,
            probe: false,
            now_ms: 1000,
        },
    )
    .await
    .unwrap()
    {
        AuthOutcome::Connected(reg) => *reg,
        other => panic!("unexpected: {other:?}"),
    };
    let (tx_init, _rx_init) = mpsc::channel(4);
    server.hub.register_connection(
        &initial,
        &hello_del,
        server.port,
        tx_init,
        CancellationToken::new(),
        1000,
    );
    let pre = node::precheck_hello(&server.db, server.admin_secret.clone(), uuid_del.into())
        .await
        .unwrap();
    let expected_id = match pre {
        PreAuthOutcome::Allowed {
            existing_node_id: Some(id),
            ..
        } => id,
        other => panic!("expected Allowed(Some), got {other:?}"),
    };
    assert_eq!(expected_id, initial.id);

    // 串行删除入口删除该节点
    let deleted = server
        .hub
        .delete_node_with(initial.id, move |tx| {
            let affected = tx.execute("DELETE FROM nodes WHERE id = ?1", [initial.id])?;
            Ok(affected)
        })
        .await
        .unwrap();
    assert_eq!(deleted, Some(1));
    assert!(server.hub.node_state(initial.id).is_none());

    // 删除前开始的握手现在尝试写库登记，必须返回 None 且不产生节点
    let outcome = {
        let _guard = server.hub.lock_uuid(uuid_del).await;
        node::register_hello_after_precheck(
            &server.db,
            HelloRegistration {
                secret: server.admin_secret.clone(),
                uuid: uuid_del.into(),
                protocol_version: hello_del.protocol_version,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 2000,
            },
            Some(expected_id),
        )
        .await
        .unwrap()
    };
    assert!(outcome.is_none());
    assert!(node::lookup_node_uuid(&server.db, initial.id)
        .await
        .unwrap()
        .is_none());
    assert!(server.hub.node_state(initial.id).is_none());

    // 场景二：同一 UUID 两条并发连接 A、B 串行执行“写库认证+内存注册”，
    // 库中字段、活跃连接与 Online 事件的 is_new 必须一致。
    let uuid_race = "550e8400-e29b-41d4-a716-446655440017";
    let mut events = server.hub.subscribe_events();

    let (writer_entered_tx, writer_entered_rx) = std::sync::mpsc::channel();
    let (writer_release_tx, writer_release_rx) = std::sync::mpsc::channel();
    let db_blocker = server.db.clone();
    let blocker = tokio::spawn(async move {
        db_blocker
            .write(move |_tx| {
                writer_entered_tx.send(()).unwrap();
                writer_release_rx.recv().unwrap();
                Ok(())
            })
            .await
            .unwrap();
    });
    tokio::task::spawn_blocking(move || writer_entered_rx.recv().unwrap())
        .await
        .unwrap();

    let (a_locked_tx, a_locked_rx) = tokio::sync::oneshot::channel();
    let close_a = CancellationToken::new();
    let close_b = CancellationToken::new();

    let hub_a = server.hub.clone();
    let secret_a = server.admin_secret.clone();
    let close_a_clone = close_a.clone();
    let port = server.port;
    let task_a = tokio::spawn(async move {
        let mut hello_a = sample_hello(&secret_a, uuid_race);
        hello_a.agent_version = "0.1.0".into();
        hello_a.server_address = "example.com:8008".into();
        hello_a.force_update_disabled = true;
        let _guard = hub_a.lock_uuid(uuid_race).await;
        let _ = a_locked_tx.send(());
        let reg = match node::register_hello_after_precheck(
            &hub_a.inner.database,
            HelloRegistration {
                secret: secret_a,
                uuid: uuid_race.into(),
                protocol_version: hello_a.protocol_version,
                agent_version: hello_a.agent_version.clone(),
                server_address: hello_a.server_address.clone(),
                tls: false,
                force_update_disabled: true,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 3000,
            },
            None,
        )
        .await
        .unwrap()
        .unwrap()
        {
            AuthOutcome::Connected(reg) => *reg,
            other => panic!("unexpected: {other:?}"),
        };
        let (tx, _rx) = mpsc::channel(4);
        hub_a.register_connection(&reg, &hello_a, port, tx, close_a_clone, 3000);
        reg.id
    });

    // 等 A 拿到 uuid_lock 后再启动 B，确保顺序为 A -> B 且 B 在锁外等待
    a_locked_rx.await.unwrap();

    let hub_b = server.hub.clone();
    let secret_b = server.admin_secret.clone();
    let close_b_clone = close_b.clone();
    let task_b = tokio::spawn(async move {
        let mut hello_b = sample_hello(&secret_b, uuid_race);
        hello_b.agent_version = "0.2.0".into();
        hello_b.server_address = "example.com:9009".into();
        hello_b.force_update_disabled = false;
        let _guard = hub_b.lock_uuid(uuid_race).await;
        let reg = match node::register_hello_after_precheck(
            &hub_b.inner.database,
            HelloRegistration {
                secret: secret_b,
                uuid: uuid_race.into(),
                protocol_version: hello_b.protocol_version,
                agent_version: hello_b.agent_version.clone(),
                server_address: hello_b.server_address.clone(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 4000,
            },
            None,
        )
        .await
        .unwrap()
        .unwrap()
        {
            AuthOutcome::Connected(reg) => *reg,
            other => panic!("unexpected: {other:?}"),
        };
        let (tx, _rx) = mpsc::channel(4);
        hub_b.register_connection(&reg, &hello_b, port, tx, close_b_clone, 4000);
        reg.id
    });

    // 放行写线程，A 先写库+注册，B 再写库+注册
    writer_release_tx.send(()).unwrap();
    blocker.await.unwrap();
    let id_a = task_a.await.unwrap();
    let id_b = task_b.await.unwrap();
    assert_eq!(id_a, id_b);

    assert!(close_a.is_cancelled());
    assert!(!close_b.is_cancelled());

    let ev1 = events.try_recv().unwrap();
    let ev2 = events.try_recv().unwrap();
    match (ev1, ev2) {
        (NodeEvent::Online(first), NodeEvent::Online(second)) => {
            assert!(first.is_new);
            assert_eq!(first.agent_version, "0.1.0");
            assert!(!second.is_new);
            assert_eq!(second.agent_version, "0.2.0");
        }
        other => panic!("expected [Online(new), Online(reconnect)], got {other:?}"),
    }

    let report = server.hub.node_report(id_b).unwrap();
    assert_eq!(report.agent_version.as_deref(), Some("0.2.0"));
    assert_eq!(
        report.connected_address.as_deref(),
        Some("example.com:9009")
    );
    assert_eq!(report.force_update_disabled, Some(false));

    server.shutdown().await;
}

#[tokio::test]
async fn flush_mutex_monotonic_last_seen_and_two_phase_metrics_sink() {
    struct CoordinatedSink {
        pause_once: AtomicBool,
        entered_tx: Mutex<Option<std::sync::mpsc::Sender<()>>>,
        release_rx: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        fail_next: AtomicBool,
        flushed_reasons: Mutex<Vec<FlushReason>>,
        committed_reasons: Mutex<Vec<FlushReason>>,
    }

    impl MetricsSink for CoordinatedSink {
        fn on_metrics(&self, _sample: &MetricsSample) {}

        fn flush_in_tx(
            &self,
            _tx: &pikalot_core::storage::Transaction<'_>,
            _now_ms: i64,
            reason: FlushReason,
        ) -> CoreResult<()> {
            self.flushed_reasons.lock().unwrap().push(reason);
            if self.pause_once.swap(false, Ordering::SeqCst) {
                if let Some(tx) = self.entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                if let Some(rx) = self.release_rx.lock().unwrap().take() {
                    let _ = rx.recv();
                }
            }
            if self.fail_next.swap(false, Ordering::SeqCst) {
                return Err("模拟刷盘事务失败".into());
            }
            Ok(())
        }

        fn on_flush_committed(&self, _now_ms: i64, reason: FlushReason) {
            self.committed_reasons.lock().unwrap().push(reason);
        }

        fn on_node_removed(&self, _node_id: i64) {}
    }

    let server = TestServer::start(AgentConfig::default()).await;
    let uuid = "550e8400-e29b-41d4-a716-446655440018";
    let hello = sample_hello(&server.admin_secret, uuid);
    let reg = match node::authenticate_hello(
        &server.db,
        HelloRegistration {
            secret: server.admin_secret.clone(),
            uuid: uuid.into(),
            protocol_version: hello.protocol_version,
            agent_version: hello.agent_version.clone(),
            server_address: hello.server_address.clone(),
            tls: false,
            force_update_disabled: false,
            remote_uninstall_disabled: false,
            probe: false,
            now_ms: 1000,
        },
    )
    .await
    .unwrap()
    {
        AuthOutcome::Connected(reg) => *reg,
        other => panic!("unexpected: {other:?}"),
    };
    let node_id = reg.id;
    let (tx, _rx) = mpsc::channel(4);
    let conn_id = server.hub.register_connection(
        &reg,
        &hello,
        server.port,
        tx,
        CancellationToken::new(),
        1000,
    );

    // 1. last_seen_at 不回退：库中已由 HostInfo 写入 5000，快照为 1000 的刷盘不得将其改回 1000
    assert!(server
        .hub
        .record_metrics(node_id, conn_id, sample_metrics(15.0), 1000));
    node::update_host_info(
        &server.db,
        node_id,
        StoredHostInfo {
            platform: "Debian".into(),
            platform_version: "12".into(),
            arch: "x86_64".into(),
            cpu_model: "CPU".into(),
            cpu_cores: 2,
            mem_total: 2048,
            swap_total: 0,
            disk_total: 10240,
            virtualization: None,
            boot_time: 1_700_000_000_000,
        },
        5000,
    )
    .await
    .unwrap();
    server.hub.flush_dirty_metrics().await.unwrap();
    let (seen, metrics_json): (i64, String) = server
        .db
        .read(move |conn| {
            Ok(conn.query_row(
                "SELECT last_seen_at, last_metrics FROM nodes WHERE id = ?1",
                [node_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(seen, 5000);
    assert!(metrics_json.contains("\"cpu\":15.0"));

    // 2. 并发刷盘互斥：旧快照不能覆盖新指标
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let sink = Arc::new(CoordinatedSink {
        pause_once: AtomicBool::new(true),
        entered_tx: Mutex::new(Some(entered_tx)),
        release_rx: Mutex::new(Some(release_rx)),
        fail_next: AtomicBool::new(false),
        flushed_reasons: Mutex::new(Vec::new()),
        committed_reasons: Mutex::new(Vec::new()),
    });
    server.hub.register_metrics_sink(sink.clone());

    assert!(server
        .hub
        .record_metrics(node_id, conn_id, sample_metrics(10.0), 6000));
    let hub1 = server.hub.clone();
    let flush1 = tokio::spawn(async move { hub1.flush_dirty_metrics().await });
    tokio::task::spawn_blocking(move || entered_rx.recv().unwrap())
        .await
        .unwrap();

    // flush1 停在事务内时写入新指标并触发 flush2
    assert!(server
        .hub
        .record_metrics(node_id, conn_id, sample_metrics(90.0), 7000));
    let hub2 = server.hub.clone();
    let flush2 = tokio::spawn(async move { hub2.flush_dirty_metrics().await });

    release_tx.send(()).unwrap();
    flush1.await.unwrap().unwrap();
    flush2.await.unwrap().unwrap();

    let final_metrics: String = server
        .db
        .read(move |conn| {
            Ok(conn.query_row(
                "SELECT last_metrics FROM nodes WHERE id = ?1",
                [node_id],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert!(final_metrics.contains("\"cpu\":90.0"));

    // 3. 事务失败时不调用 on_flush_committed 且恢复 dirty；成功后按 FlushReason 区分定期与停机补写
    sink.flushed_reasons.lock().unwrap().clear();
    sink.committed_reasons.lock().unwrap().clear();
    sink.fail_next.store(true, Ordering::SeqCst);
    assert!(server
        .hub
        .record_metrics(node_id, conn_id, sample_metrics(33.0), 8000));
    assert!(server.hub.flush_dirty_metrics().await.is_err());
    assert_eq!(
        *sink.flushed_reasons.lock().unwrap(),
        vec![FlushReason::Periodic]
    );
    assert!(sink.committed_reasons.lock().unwrap().is_empty());

    // 重试定期刷盘成功：之前恢复的 dirty 节点（cpu=33.0）落盘并确认
    server.hub.flush_dirty_metrics().await.unwrap();
    assert_eq!(
        *sink.committed_reasons.lock().unwrap(),
        vec![FlushReason::Periodic]
    );
    let retried_metrics: String = server
        .db
        .read(move |conn| {
            Ok(conn.query_row(
                "SELECT last_metrics FROM nodes WHERE id = ?1",
                [node_id],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert!(retried_metrics.contains("\"cpu\":33.0"));

    // 停机补写传递 FlushReason::Shutdown 并确认
    server.hub.flush_on_shutdown().await.unwrap();
    assert_eq!(
        *sink.committed_reasons.lock().unwrap(),
        vec![FlushReason::Periodic, FlushReason::Shutdown]
    );

    server.shutdown().await;
}

#[tokio::test]
async fn cancelled_queued_flush_does_not_duplicate_traffic_or_lose_dirty_metrics() {
    use crate::service::traffic::TrafficRecorder;

    struct Pause {
        entered: tokio::sync::oneshot::Sender<()>,
        release: std::sync::mpsc::Receiver<()>,
        rollback: bool,
    }

    #[derive(Default)]
    struct PausedSink(Mutex<Option<Pause>>);

    impl MetricsSink for PausedSink {
        fn on_metrics(&self, _sample: &MetricsSample) {}

        fn flush_in_tx(
            &self,
            _tx: &pikalot_core::storage::Transaction<'_>,
            _now_ms: i64,
            _reason: FlushReason,
        ) -> CoreResult<()> {
            let pause = self.0.lock().unwrap().take();
            if let Some(pause) = pause {
                pause.entered.send(()).unwrap();
                pause.release.recv_timeout(Duration::from_secs(5))?;
                if pause.rollback {
                    return Err("模拟刷盘事务失败".into());
                }
            }
            Ok(())
        }

        fn on_flush_committed(&self, _now_ms: i64, _reason: FlushReason) {}

        fn on_node_removed(&self, _node_id: i64) {}
    }

    let server = TestServer::start(AgentConfig::default()).await;
    let now_ms = server.hub.now_ms();
    let recorder = TrafficRecorder::load_from_db(&server.db, now_ms)
        .await
        .unwrap();
    server.hub.register_metrics_sink(Arc::new(recorder));
    let paused = Arc::new(PausedSink::default());
    server.hub.register_metrics_sink(paused.clone());

    let mut ws = server.connect().await;
    let hello = sample_hello(&server.admin_secret, "550e8400-e29b-41d4-a716-446655440019");
    client_send(&mut ws, Payload::Hello(hello)).await;
    assert!(matches!(
        client_recv_payload(&mut ws).await,
        Some(Payload::Welcome(_))
    ));
    let node_id = server.hub.snapshot_states()[0].node_id;
    let conn_id = server.hub.inner.hub_state.read().unwrap().connections[&node_id].conn_id;
    assert!(server
        .hub
        .record_metrics(node_id, conn_id, sample_metrics(10.0), now_ms));

    for (rollback, rx_total, tx_total, cpu) in [(false, 2100, 1200, 20.0), (true, 2300, 1500, 30.0)]
    {
        let metrics = NodeMetrics {
            net_down_total: rx_total as u64,
            net_up_total: tx_total as u64,
            ..sample_metrics(cpu)
        };
        assert!(server.hub.record_metrics(node_id, conn_id, metrics, now_ms));
        let (entered, in_tx) = tokio::sync::oneshot::channel();
        let (release, waiting) = std::sync::mpsc::channel();
        *paused.0.lock().unwrap() = Some(Pause {
            entered,
            release: waiting,
            rollback,
        });

        // 等写线程已写入两张表，再取消等待结果的调用方。
        let hub = server.hub.clone();
        let first = tokio::spawn(async move { hub.flush_on_shutdown().await });
        timeout(Duration::from_secs(5), in_tx)
            .await
            .unwrap()
            .unwrap();
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        release.send(()).unwrap();

        server.hub.flush_on_shutdown().await.unwrap();
        let (rx, tx, baseline_rx, baseline_tx, last_metrics): (i64, i64, i64, i64, String) = server
            .db
            .read(move |conn| {
                Ok(conn.query_row(
                    "SELECT r.rx_bytes, r.tx_bytes, b.rx_total, b.tx_total, n.last_metrics
                         FROM transfer_records r
                         JOIN transfer_baselines b ON b.node_id = r.node_id
                         JOIN nodes n ON n.id = r.node_id
                         WHERE r.node_id = ?1 AND r.ts = ?2",
                    [node_id, pikalot_core::transfer::hour_bucket_start(now_ms)],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )?)
            })
            .await
            .unwrap();
        assert_eq!((rx, tx), (rx_total - 2000, tx_total - 1000));
        assert_eq!((baseline_rx, baseline_tx), (rx_total, tx_total));
        assert_eq!(
            serde_json::from_str::<NodeMetrics>(&last_metrics)
                .unwrap()
                .cpu,
            cpu
        );
    }

    drop(ws);
    server.shutdown().await;
}

async fn connect_test_node(server: &TestServer) -> (ClientSocket, i64) {
    let mut ws = server.connect().await;
    let hello = sample_hello(&server.admin_secret, "550e8400-e29b-41d4-a716-446655440020");
    client_send(&mut ws, Payload::Hello(hello)).await;
    assert!(matches!(
        client_recv_payload(&mut ws).await,
        Some(Payload::Welcome(_))
    ));
    (ws, server.hub.snapshot_states()[0].node_id)
}

#[tokio::test]
async fn extension_traffic_websocket_flush_restart_and_module_switch() {
    use crate::service::{ext_traffic::TrafficRecorder, extensions, snapshot::SnapshotStore};
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use pikalot_core::account::{login, CreatedSession};
    use std::net::SocketAddr;
    use tower::ServiceExt;

    async fn register(server: &TestServer) -> Arc<TrafficRecorder> {
        let traffic = Arc::new(TrafficRecorder::load_from_db(&server.db).await.unwrap());
        server.hub.register_metrics_sink(traffic.clone());
        traffic
    }

    async fn restart(server: TestServer) -> TestServer {
        server.port_closing.cancel();
        server.hub.shutdown().await;
        server.server_task.await.unwrap();
        drop(server.hub);
        drop(server.db);
        TestServer::serve(AgentConfig::default(), server._dir).await
    }

    async fn report(server: &TestServer, socket: &mut ClientSocket, node_id: i64, rx: u64) {
        client_send(
            socket,
            Payload::Metrics(Metrics {
                boot_time: 100,
                net_down_total: rx,
                net_up_total: 2 * rx,
                ..Default::default()
            }),
        )
        .await;
        timeout(Duration::from_secs(2), async {
            while server
                .hub
                .node_state(node_id)
                .and_then(|state| state.metrics)
                .is_none_or(|metrics| metrics.net_down_total != rx)
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    async fn stored(server: &TestServer, node_id: i64) -> (Option<(i64, i64)>, Option<(i64, i64)>) {
        server
            .db
            .read(move |conn| {
                use rusqlite::OptionalExtension;
                let records = conn
                    .query_row(
                        "SELECT in_bytes, out_bytes FROM ext_traffic_records WHERE node_id = ?1",
                        [node_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                let baseline = conn
                    .query_row(
                        "SELECT rx_total, tx_total FROM ext_traffic_baselines WHERE node_id = ?1",
                        [node_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                Ok((records, baseline))
            })
            .await
            .unwrap()
    }

    async fn run_sql(server: &TestServer, sql: &'static str) {
        server
            .db
            .write(move |tx| Ok(tx.execute_batch(sql)?))
            .await
            .unwrap();
    }

    async fn toggle(
        server: &TestServer,
        traffic: &Arc<TrafficRecorder>,
        admin: &CreatedSession,
        enabled: bool,
    ) -> StatusCode {
        let now = server.hub.now_ms();
        let auth = AuthContext::with_clock(server.db.clone(), Arc::new(move || now));
        let snapshot = SnapshotStore::new(server.db.clone(), server.hub.clone(), 3);
        let ips = ClientIps::new(
            vec![],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        http::finish(extensions::mount(http::routes()), ips)
            .layer(Extension(auth))
            .layer(Extension(snapshot))
            .layer(Extension(traffic.clone()))
            .oneshot(
                Request::put("/api/v1/ext/traffic/module")
                    .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
                    .header("cookie", format!("pikalot_session={}", admin.token))
                    .header("x-csrf-token", &admin.session.csrf_token)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"enabled": enabled}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    let server = TestServer::start(AgentConfig::default()).await;
    server
        .db
        .migrate(extensions::migration_groups())
        .await
        .unwrap();
    register(&server).await;
    let admin = login(
        &server.db,
        "admin",
        "adminpass",
        "127.0.0.1",
        server.hub.now_ms(),
    )
    .await
    .unwrap();
    let (mut ws, node_id) = connect_test_node(&server).await;
    run_sql(&server, "UPDATE nodes SET hidden_for_guest = 1").await;
    report(&server, &mut ws, node_id, 100).await;
    report(&server, &mut ws, node_id, 110).await;
    run_sql(
        &server,
        "CREATE TEMP TRIGGER reject_baseline BEFORE INSERT ON ext_traffic_baselines
                      BEGIN SELECT RAISE(ABORT, '模拟扩展刷盘失败'); END",
    )
    .await;
    assert!(server.hub.flush_dirty_metrics().await.is_err());
    assert_eq!(stored(&server, node_id).await, (None, None));
    run_sql(&server, "DROP TRIGGER reject_baseline").await;
    server.hub.flush_dirty_metrics().await.unwrap();
    server.hub.flush_dirty_metrics().await.unwrap();
    assert_eq!(
        stored(&server, node_id).await,
        (Some((10, 20)), Some((110, 220)))
    );

    report(&server, &mut ws, node_id, 115).await;
    server.hub.flush_on_shutdown().await.unwrap();
    assert_eq!(
        stored(&server, node_id).await,
        (Some((15, 30)), Some((115, 230)))
    );
    drop(ws);
    let server = restart(server).await;
    let traffic = register(&server).await;
    let (mut ws, reconnected_id) = connect_test_node(&server).await;
    assert_eq!(reconnected_id, node_id);
    report(&server, &mut ws, node_id, 125).await;
    server.hub.flush_dirty_metrics().await.unwrap();
    assert_eq!(
        stored(&server, node_id).await,
        (Some((25, 50)), Some((125, 250)))
    );

    report(&server, &mut ws, node_id, 130).await;
    run_sql(
        &server,
        "CREATE TEMP TRIGGER reject_disable BEFORE UPDATE ON ext_traffic_module
                      BEGIN SELECT RAISE(ABORT, '模拟停用写入失败'); END",
    )
    .await;
    assert_eq!(
        toggle(&server, &traffic, &admin, false).await,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(
        stored(&server, node_id).await,
        (Some((25, 50)), Some((125, 250)))
    );
    let (prepared, pending) = oneshot::channel();
    let (reported, wait_for_report) = std::sync::mpsc::channel();
    let db = server.db.clone();
    let switching = traffic.clone();
    let disable = tokio::spawn(async move {
        db.write_with_completion(move |tx| {
            let result = switching.set_enabled_in_tx(tx, false);
            prepared.send(()).unwrap();
            wait_for_report
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
            (result, move |committed| {
                switching.on_enabled_completed(committed)
            })
        })
        .await
    });
    pending.await.unwrap();
    // 回退样本必须在停用事务回滚后补记，否则下一次递增会漏算。
    report(&server, &mut ws, node_id, 5).await;
    reported.send(()).unwrap();
    assert!(disable.await.unwrap().is_err());

    run_sql(&server, "DROP TRIGGER reject_disable").await;
    report(&server, &mut ws, node_id, 135).await;
    assert_eq!(
        toggle(&server, &traffic, &admin, false).await,
        StatusCode::OK
    );
    assert_eq!(
        toggle(&server, &traffic, &admin, false).await,
        StatusCode::OK
    );
    let before_disable = Some((165, 330));
    assert_eq!(stored(&server, node_id).await, (before_disable, None));
    report(&server, &mut ws, node_id, 300).await;
    server.hub.flush_on_shutdown().await.unwrap();
    assert_eq!(stored(&server, node_id).await, (before_disable, None));

    drop(ws);
    let server = restart(server).await;
    let traffic = register(&server).await;
    let (mut ws, reconnected_id) = connect_test_node(&server).await;
    assert_eq!(reconnected_id, node_id);
    report(&server, &mut ws, node_id, 400).await;
    server.hub.flush_dirty_metrics().await.unwrap();
    assert_eq!(stored(&server, node_id).await, (before_disable, None));
    assert_eq!(
        toggle(&server, &traffic, &admin, true).await,
        StatusCode::OK
    );
    report(&server, &mut ws, node_id, 500).await;
    server.hub.flush_dirty_metrics().await.unwrap();
    assert_eq!(
        stored(&server, node_id).await,
        (before_disable, Some((500, 1000)))
    );
    report(&server, &mut ws, node_id, 510).await;
    assert_eq!(
        toggle(&server, &traffic, &admin, true).await,
        StatusCode::OK
    );
    server.hub.flush_on_shutdown().await.unwrap();
    assert_eq!(
        stored(&server, node_id).await,
        (Some((175, 350)), Some((510, 1020)))
    );

    let events = pikalot_core::monitoring::MonitoringEvents::default();
    let (probe_sender, _probe_results) = mpsc::channel(1);
    server
        .hub
        .register_probe_results(probe_sender, events.clone());
    let stop = CancellationToken::new();
    let cleanup = extensions::start_cleanup(server.db.clone(), &events, stop.clone());
    report(&server, &mut ws, node_id, 520).await;
    assert!(server.hub.delete_nodes(vec![node_id], None).await.unwrap());
    timeout(Duration::from_secs(2), async {
        while stored(&server, node_id).await != (None, None) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    server.hub.flush_dirty_metrics().await.unwrap();
    assert_eq!(stored(&server, node_id).await, (None, None));
    stop.cancel();
    cleanup.await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn rolled_back_deletion_preserves_connection_and_normal_offline_event() {
    let server = TestServer::start(AgentConfig::default()).await;
    let sink = Arc::new(RecordingSink::default());
    server.hub.register_metrics_sink(sink.clone());
    let mut events = server.hub.subscribe_events();
    let (ws, id) = connect_test_node(&server).await;
    let conn_id = server.hub.inner.hub_state.read().unwrap().connections[&id].conn_id;
    assert!(matches!(events.recv().await.unwrap(), NodeEvent::Online(_)));

    let result = server
        .hub
        .delete_node_with(id, move |tx| -> CoreResult<()> {
            tx.execute("DELETE FROM nodes WHERE id = ?1", [id])?;
            Err("模拟删除事务失败".into())
        })
        .await;
    assert!(result.is_err());
    assert!(node::lookup_node_uuid(&server.db, id)
        .await
        .unwrap()
        .is_some());
    assert!(server.hub.node_state(id).unwrap().connected);
    assert!(server
        .hub
        .record_metrics(id, conn_id, sample_metrics(12.0), server.hub.now_ms()));
    assert!(sink.removals.lock().unwrap().is_empty());
    assert!(events.try_recv().is_err());

    drop(ws);
    let offline = timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(offline, NodeEvent::Offline(event) if event.node_id == id));
    assert!(!server.hub.node_state(id).unwrap().connected);
    server.shutdown().await;
}

#[tokio::test]
async fn cancel_after_delete_enters_transaction_does_not_lose_committed_cleanup() {
    use crate::service::{connection_settings::ConnectionMigrationService, listeners::Listeners};
    use pikalot_core::connection_migration::{self, OldPortMode, SaveConnectionParams};

    let server = TestServer::start(AgentConfig::default()).await;
    let sink = Arc::new(RecordingSink::default());
    server.hub.register_metrics_sink(sink.clone());
    let (mut ws, id) = connect_test_node(&server).await;
    let reserved = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let old_port = reserved.local_addr().unwrap().port();
    drop(reserved);
    let listeners = Listeners::new();
    listeners.open(old_port, Router::new()).unwrap();
    let migration =
        ConnectionMigrationService::new(server.db.clone(), server.hub.clone(), listeners.clone());
    server.hub.register_migration_handler(migration.handler());
    server
        .db
        .write(move |tx| {
            tx.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'panel_port'",
                [old_port.to_string()],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let plan = connection_migration::apply_connection_settings(
        &server.db,
        SaveConnectionParams {
            panel_port: server.port,
            agent_address: format!("example.com:{}", server.port),
            agent_tls: false,
            old_port_mode: Some(OldPortMode::Coexist),
            keep_ports: vec![],
            now_ms: server.hub.now_ms(),
        },
    )
    .await
    .unwrap();
    assert_eq!(plan.pending_node_ids, [id]);
    let (entered, in_tx) = tokio::sync::oneshot::channel();
    let (release, waiting) = std::sync::mpsc::channel();
    let hub = server.hub.clone();
    let request = tokio::spawn(async move {
        hub.delete_node_with(id, move |tx| {
            tx.execute("DELETE FROM nodes WHERE id = ?1", [id])?;
            entered.send(()).unwrap();
            waiting.recv_timeout(Duration::from_secs(5))?;
            Ok(())
        })
        .await
    });
    timeout(Duration::from_secs(5), in_tx)
        .await
        .unwrap()
        .unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    release.send(()).unwrap();

    server.hub.flush_dirty_metrics().await.unwrap();
    assert!(node::lookup_node_uuid(&server.db, id)
        .await
        .unwrap()
        .is_none());
    assert!(server.hub.node_state(id).is_none());
    assert_eq!(*sink.removals.lock().unwrap(), [id]);
    expect_closed(&mut ws, Duration::from_secs(5)).await;
    timeout(Duration::from_secs(5), server.hub.shutdown())
        .await
        .unwrap();
    assert!(!listeners.is_open(old_port));
    assert_eq!(
        connection_migration::load_startup_ports(&server.db)
            .await
            .unwrap(),
        (server.port, vec![]),
    );
    listeners.shutdown().await.unwrap();
    migration.shutdown().await;
    drop(migration);
    server.shutdown().await;
}

#[tokio::test]
async fn identical_public_ip_reports_retry_only_when_no_current_result_is_saved() {
    let server = TestServer::start(AgentConfig::default()).await;
    let stop = CancellationToken::new();
    let attempts = Arc::new(AtomicUsize::new(0));
    let (service, worker) = GeoService::spawn_for_test(server.db.clone(), stop.clone(), {
        let attempts = attempts.clone();
        move |ip| {
            let attempt = attempts.fetch_add(1, Ordering::SeqCst);
            async move {
                if attempt == 0 {
                    return Ok(ip.to_string());
                }
                Ok(format!("{ip} [日本]"))
            }
        }
    });
    server.hub.register_geo(service.clone());
    let (ws, id) = connect_test_node(&server).await;
    let state = server.hub.node_state(id).unwrap();
    let conn_id = server.hub.inner.hub_state.read().unwrap().connections[&id].conn_id;
    let ip: Ipv4Addr = "192.0.2.20".parse().unwrap();
    for (attempt_count, saved_ip) in [(1, None), (2, Some(ip.into())), (2, Some(ip.into()))] {
        handle_uplink_payload(
            &server.hub,
            id,
            conn_id,
            &state.uuid,
            "x86_64",
            Payload::PublicIp(PublicIp {
                ipv4: Some(ip.to_string()),
                ipv6: None,
                use_ipv6_for_region: false,
            }),
            server.hub.now_ms(),
        )
        .await;
        service.wait_idle(id).await;
        assert_eq!(attempts.load(Ordering::SeqCst), attempt_count);
        assert_eq!(
            geo::target(&server.db, id, None)
                .await
                .unwrap()
                .unwrap()
                .saved_ip,
            saved_ip,
        );
    }
    stop.cancel();
    worker.await.unwrap();
    drop(ws);
    server.shutdown().await;
}
