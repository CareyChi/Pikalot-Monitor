use super::*;
use pikalot_protocol::{
    ConfigGet, ConfigSet, ConfigView, Metrics, OpenStream, ProbeTask, ProbeType, RunTask,
    StreamErrorCode, StreamKind, SwitchEndpoint, TaskErrorCode, Uninstall, UpdateAgent,
    UpdatePolicy, Welcome,
};
use std::{env, fs};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender},
};
use tokio_tungstenite::accept_async;

type Peer = WebSocketStream<TcpStream>;

const UUID: &str = "12345678-1234-4123-8123-123456789abc";

enum Event {
    Connected(Session),
    Message(Payload),
}

struct Handler(UnboundedSender<Event>);

impl ControlHandler for Handler {
    fn connected(&mut self, session: &Session, _: &Config) {
        self.0.send(Event::Connected(session.clone())).unwrap();
    }

    fn message(&mut self, _: &Session, payload: Payload) -> bool {
        self.0.send(Event::Message(payload)).unwrap();
        true
    }
}

async fn setup() -> (TcpListener, Config, tempfile::TempDir) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent.toml");
    fs::write(
        &path,
        format!(
            "server = '{}'\nsecret = 'fixture-secret'\nuuid = '{UUID}'\ndisable_force_update = true\ndisable_remote_uninstall = true\n",
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    (
        listener,
        Config::load_at(&path, [], Err(env::VarError::NotPresent)).unwrap(),
        dir,
    )
}

async fn accept(listener: &TcpListener) -> Peer {
    accept_async(listener.accept().await.unwrap().0)
        .await
        .unwrap()
}

async fn send(peer: &mut Peer, payload: Payload) {
    let bytes = Envelope {
        payload: Some(payload),
    }
    .encode_to_vec();
    peer.send(Message::Binary(bytes.into())).await.unwrap();
}

async fn read(peer: &mut Peer) -> Payload {
    let Message::Binary(bytes) = peer.next().await.unwrap().unwrap() else {
        panic!("主控测试需要二进制帧");
    };
    decode(&bytes).unwrap().unwrap()
}

async fn hello(peer: &mut Peer) -> Hello {
    let Payload::Hello(hello) = read(peer).await else {
        panic!("预期 Hello");
    };
    hello
}

async fn connected(events: &mut UnboundedReceiver<Event>) -> Session {
    let Event::Connected(session) = events.recv().await.unwrap() else {
        panic!("预期连接建立事件");
    };
    session
}

async fn accept_control(
    listener: &TcpListener,
    events: &mut UnboundedReceiver<Event>,
) -> (Peer, Hello, Session) {
    let mut peer = accept(listener).await;
    let registration = hello(&mut peer).await;
    assert!(!registration.probe);
    send(
        &mut peer,
        Payload::Welcome(Welcome {
            protocol_version: registration.protocol_version,
            update_policy: None,
        }),
    )
    .await;
    let session = connected(events).await;
    (peer, registration, session)
}

async fn request_switch(peer: &mut Peer, target: &TcpListener, seq: u64, request_id: Option<u64>) {
    send(
        peer,
        Payload::SwitchEndpoint(SwitchEndpoint {
            seq,
            address: target.local_addr().unwrap().to_string(),
            tls: false,
            timeout_secs: None,
            request_id,
        }),
    )
    .await;
}

async fn endpoint_result(peer: &mut Peer) -> EndpointResult {
    let Payload::EndpointResult(result) = read(peer).await else {
        panic!("预期 EndpointResult");
    };
    result
}

#[tokio::test]
async fn reports_applied_update_policy_on_connect_and_change() {
    timeout(Duration::from_secs(5), async {
        let (listener, config, _dir) = setup().await;
        let (events_tx, mut events) = mpsc::unbounded_channel();
        let (shutdown, receiver) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(events_tx), receiver));
        let mut peer = accept(&listener).await;
        let registration = hello(&mut peer).await;
        let policy = UpdatePolicy {
            channel: "dev".into(),
            github_mirrors: vec![],
            automatic: Some(false),
        };
        send(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: registration.protocol_version,
                update_policy: Some(policy),
            }),
        )
        .await;
        let session = connected(&mut events).await;
        assert_eq!(
            read(&mut peer).await,
            Payload::UpdateState(pikalot_protocol::UpdateState {
                channel: "dev".into(),
                automatic: false
            })
        );
        assert!(!session.automatic_update_enabled());
        send(
            &mut peer,
            Payload::UpdatePolicy(UpdatePolicy {
                channel: "stable".into(),
                github_mirrors: vec![],
                automatic: Some(true),
            }),
        )
        .await;
        assert_eq!(
            read(&mut peer).await,
            Payload::UpdateState(pikalot_protocol::UpdateState {
                channel: "stable".into(),
                automatic: true
            })
        );
        assert!(session.automatic_update_enabled());
        send(
            &mut peer,
            Payload::UpdatePolicy(UpdatePolicy {
                channel: "dev".into(),
                github_mirrors: vec![],
                automatic: None,
            }),
        )
        .await;
        assert_eq!(
            read(&mut peer).await,
            Payload::UpdateState(pikalot_protocol::UpdateState {
                channel: "dev".into(),
                automatic: true
            })
        );
        shutdown.send_replace(true);
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn queues_and_sends_probe_stats_and_config_view_data() {
    timeout(Duration::from_secs(5), async {
        let (listener, config, _dir) = setup().await;
        let (events_tx, mut events) = mpsc::unbounded_channel();
        let (shutdown, receiver) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(events_tx), receiver));
        let (mut peer, _, session) = accept_control(&listener, &mut events).await;

        for payload in [
            Payload::ProbeStats(pikalot_protocol::ProbeStats {
                min_interval_ms: Some(1000),
                max_interval_ms: Some(2500),
            }),
            Payload::ConfigViewData(ConfigViewData {
                request_id: 42,
                text: "disable_force_update = true".into(),
                error: String::new(),
            }),
        ] {
            assert_eq!(session.send(payload.clone()).await, Ok(SendOutcome::Queued));
            assert_eq!(read(&mut peer).await, payload);
        }
        assert_eq!(
            session
                .send(Payload::ConfigView(ConfigView { request_id: 42 }))
                .await,
            Err(SendError::InvalidDirection)
        );

        shutdown.send_replace(true);
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn config_view_reports_masked_text_and_read_failure() {
    timeout(Duration::from_secs(5), async {
        let (listener, mut config, dir) = setup().await;
        config.disable_command_execute = true;
        let path = dir.path().join("agent.toml");
        let original_file = fs::read_to_string(&path).unwrap();
        let masked = config.masked_text().unwrap();
        let (events_tx, mut events) = mpsc::unbounded_channel();
        let (shutdown, receiver) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(events_tx), receiver));
        let (mut peer, _, session) = accept_control(&listener, &mut events).await;
        send(
            &mut peer,
            Payload::ConfigView(ConfigView { request_id: 10 }),
        )
        .await;
        assert!(
            matches!(read(&mut peer).await, Payload::ConfigViewData(result)
            if result.request_id == 10 && result.error.is_empty()
                && result.text.contains("secret = \"******\"")
                && !result.text.contains("fixture-secret")
                && result.text == masked)
        );
        let now = Instant::now();
        {
            let mut intervals = session.probe_intervals.lock().unwrap();
            intervals.record(1, now - Duration::from_secs(12), false);
            intervals.record(1, now - Duration::from_secs(6), false);
            intervals.record(2, now - Duration::from_secs(11), false);
            intervals.record(2, now - Duration::from_secs(1), false);
        }
        send(
            &mut peer,
            Payload::ConfigView(ConfigView { request_id: 12 }),
        )
        .await;
        assert!(
            matches!(read(&mut peer).await, Payload::ConfigViewData(result)
            if result.error.is_empty() && result.text == format!("{masked}\n# 探测间隔（实测，毫秒）\nprobe_interval_min_ms = 6000\nprobe_interval_max_ms = 10000\n"))
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original_file);
        session
            .settings
            .send_modify(|config| config.disable_probe = true);
        send(
            &mut peer,
            Payload::ConfigView(ConfigView { request_id: 13 }),
        )
        .await;
        assert!(
            matches!(read(&mut peer).await, Payload::ConfigViewData(result)
            if result.error.is_empty() && result.text == masked)
        );
        fs::remove_file(path).unwrap();
        send(
            &mut peer,
            Payload::ConfigView(ConfigView { request_id: 11 }),
        )
        .await;
        assert!(
            matches!(read(&mut peer).await, Payload::ConfigViewData(result)
            if result.request_id == 11 && result.text.is_empty() && !result.error.is_empty())
        );
        shutdown.send_replace(true);
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn switch_timeout_is_validated_and_preserves_config() {
    timeout(Duration::from_secs(8), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let original = fs::read_to_string(&path).unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (events_tx, mut events) = mpsc::unbounded_channel();
        let (shutdown, receiver) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(events_tx), receiver));
        let (mut peer, _, _) = accept_control(&listener, &mut events).await;
        let mut request = SwitchEndpoint {
            seq: 1,
            address: target.local_addr().unwrap().to_string(),
            tls: false,
            timeout_secs: None,
            request_id: Some(102),
        };
        assert_eq!(validate_switch(&request).unwrap(), Duration::from_secs(10));
        for invalid in [0, 11] {
            request.timeout_secs = Some(invalid);
            send(&mut peer, Payload::SwitchEndpoint(request.clone())).await;
            let result = endpoint_result(&mut peer).await;
            assert!(!result.success && !result.error.is_empty());
            assert_eq!(result.request_id, request.request_id);
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
            request.seq += 1;
        }
        assert!(timeout(Duration::from_millis(50), target.accept())
            .await
            .is_err());
        request.timeout_secs = Some(3);
        send(&mut peer, Payload::SwitchEndpoint(request.clone())).await;
        let (_socket, _) = target.accept().await.unwrap();
        let result = endpoint_result(&mut peer).await;
        assert!(!result.success && result.error.contains("超时"));
        assert_eq!(result.request_id, request.request_id);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        shutdown.send_replace(true);
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "本机实际采样，手动运行"]
async fn samples_local_host_and_metrics_over_loopback() {
    timeout(Duration::from_secs(15), async {
        let (listener, mut config, _dir) = setup().await;
        config.report_interval_secs = 1;
        let agent = tokio::spawn(run(config, crate::Agent::default()));
        let mut peer = accept(&listener).await;
        let registration = hello(&mut peer).await;
        let welcome_at = Instant::now();
        send(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: registration.protocol_version, update_policy: None,
            }),
        )
        .await;

        let mut samples = 0;
        let mut host = None;
        while samples < 3 {
            match read(&mut peer).await {
                Payload::HostInfo(info) => {
                    assert!(host.is_none() && samples == 0);
                    assert!(info.cpu_cores > 0 && info.mem_total > 0);
                    assert!(info.boot_time > 1_000_000_000_000);
                    println!(
                        "HostInfo at {:?} platform={} platform_version={} cpu_model=<CPU> cpu_cores={} mem_total={} swap_total={} disk_total={} virtualization={:?} boot_time=<UTC 毫秒> supports_terminal={} supports_large_packet={}",
                        welcome_at.elapsed(), info.platform, info.platform_version, info.cpu_cores,
                        info.mem_total, info.swap_total, info.disk_total, info.virtualization,
                        info.supports_terminal, info.supports_large_packet,
                    );
                    host = Some(info);
                }
                Payload::Metrics(metrics) => {
                    let host = host.as_ref().expect("应先上报主机信息");
                    assert!(welcome_at.elapsed() >= Duration::from_secs(1));
                    assert_eq!(metrics.boot_time, host.boot_time);
                    assert!((0.0..=100.0).contains(&metrics.cpu));
                    assert!(metrics.mem_used <= host.mem_total && metrics.disk_used <= host.disk_total);
                    assert!(metrics.net_up_speed.is_finite() && metrics.net_down_speed.is_finite());
                    assert!(metrics.temperature.is_none());
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;
                    assert!(metrics.uptime.abs_diff((now - metrics.boot_time) / 1000) <= 1);
                    let sanitized = format!("{metrics:?}").replace(
                        &format!("boot_time: {}", metrics.boot_time),
                        "boot_time: <UTC 毫秒>",
                    );
                    println!("Metrics at {:?} {sanitized}", welcome_at.elapsed());
                    samples += 1;
                }
                Payload::PublicIp(_) => {}
                _ => panic!("收到未预期的消息"),
            }
        }
        peer.close(None).await.unwrap();
        agent.abort();
        assert!(agent.await.unwrap_err().is_cancelled());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn switch_persists_then_reports_before_closing_and_connecting_to_new_master() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let original = fs::read_to_string(&path).unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_address = target.local_addr().unwrap().to_string();
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let (mut old, registration, session) = accept_control(&listener, &mut events).await;

        request_switch(&mut old, &target, 10, Some(101)).await;
        let mut probe = accept(&target).await;
        assert_eq!(
            hello(&mut probe).await,
            Hello {
                server_address: target_address.clone(),
                tls: false,
                probe: true,
                ..registration.clone()
            },
        );
        // 探测等待认证时，原连接仍响应心跳并发送普通上报。
        let ping = b"fixture-ping".to_vec();
        old.send(Message::Ping(ping.clone().into())).await.unwrap();
        assert!(
            matches!(old.next().await, Some(Ok(Message::Pong(bytes))) if bytes.as_ref() == ping)
        );
        assert_eq!(
            session.send(Payload::Metrics(Metrics::default())).await,
            Ok(SendOutcome::Queued)
        );
        assert!(matches!(read(&mut old).await, Payload::Metrics(_)));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        send(
            &mut probe,
            Payload::Welcome(Welcome {
                protocol_version: registration.protocol_version,
                update_policy: None,
            }),
        )
        .await;
        assert!(matches!(
            probe.next().await,
            Some(Err(_)) | Some(Ok(Message::Close(_))) | None
        ));
        assert_eq!(
            endpoint_result(&mut old).await,
            EndpointResult {
                seq: 10,
                success: true,
                error: String::new(),
                request_id: Some(101),
            }
        );
        let installed = Config::load_at(&path, [], Err(env::VarError::NotPresent)).unwrap();
        assert_eq!(installed.server, target_address);
        assert!(!installed.tls);
        assert_eq!(installed.uuid(), registration.uuid);
        assert_eq!(installed.secret(), registration.secret);
        assert!(installed.disable_force_update && installed.disable_remote_uninstall);
        assert!(matches!(old.next().await, Some(Ok(Message::Close(_)))));

        let (mut new, actual, _) = accept_control(&target, &mut events).await;
        assert_eq!(
            actual,
            Hello {
                server_address: target_address,
                ..registration
            }
        );
        request_switch(&mut new, &listener, 9, None).await;
        assert!(timeout(Duration::from_millis(150), listener.accept())
            .await
            .is_err());
        new.send(Message::Ping(ping.clone().into())).await.unwrap();
        assert!(
            matches!(new.next().await, Some(Ok(Message::Pong(bytes))) if bytes.as_ref() == ping)
        );
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn invalid_switch_fields_keep_pending_probe_and_processed_sequence() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let original = fs::read(&path).unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let (mut old, _, _) = accept_control(&listener, &mut events).await;
        request_switch(&mut old, &target, 10, None).await;
        let mut probe = accept(&target).await;
        assert!(hello(&mut probe).await.probe);

        for (seq, timeout_secs, request_id, reason) in [
            (20, None, Some(0), "request_id"),
            (21, None, Some(i64::MAX as u64 + 1), "request_id"),
            (22, Some(0), Some(23), "探测超时"),
        ] {
            send(
                &mut old,
                Payload::SwitchEndpoint(SwitchEndpoint {
                    seq,
                    address: target.local_addr().unwrap().to_string(),
                    tls: false,
                    timeout_secs,
                    request_id,
                }),
            )
            .await;
            let result = endpoint_result(&mut old).await;
            assert_eq!(result.seq, seq);
            assert!(!result.success);
            assert!(result.error.contains(reason));
            assert_eq!(result.request_id, request_id);
        }
        assert_eq!(fs::read(&path).unwrap(), original);

        send(
            &mut probe,
            Payload::Reject(Reject {
                reason: RejectReason::AuthFailed as i32,
                detail: "fixture authentication error".into(),
            }),
        )
        .await;
        let result = endpoint_result(&mut old).await;
        assert_eq!(result.seq, 10);
        assert!(result.error.contains("fixture authentication error"));

        request_switch(&mut old, &target, 11, Some(i64::MAX as u64)).await;
        let mut probe = accept(&target).await;
        let registration = hello(&mut probe).await;
        send(
            &mut probe,
            Payload::Welcome(Welcome {
                protocol_version: registration.protocol_version,
                update_policy: None,
            }),
        )
        .await;
        let result = endpoint_result(&mut old).await;
        assert_eq!(result.seq, 11);
        assert!(result.success);
        assert_eq!(result.request_id, Some(i64::MAX as u64));
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rejected_probe_keeps_current_connection_and_config() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let original = fs::read(&path).unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let (mut old, _, session) = accept_control(&listener, &mut events).await;
        request_switch(&mut old, &target, 10, Some(103)).await;
        let mut probe = accept(&target).await;
        assert!(hello(&mut probe).await.probe);
        send(
            &mut probe,
            Payload::Reject(Reject {
                reason: RejectReason::AuthFailed as i32,
                detail: "fixture authentication error".into(),
            }),
        )
        .await;

        let result = endpoint_result(&mut old).await;
        assert_eq!(result.seq, 10);
        assert!(!result.success);
        assert!(result.error.contains("fixture authentication error"));
        assert_eq!(result.request_id, Some(103));
        assert_eq!(fs::read(&path).unwrap(), original);
        session
            .send(Payload::Metrics(Metrics::default()))
            .await
            .unwrap();
        assert!(matches!(read(&mut old).await, Payload::Metrics(_)));
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn probe_expires_in_ten_seconds_and_leaves_the_original_connection_open() {
    timeout(Duration::from_secs(20), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let original = fs::read(&path).unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let (mut old, _, session) = accept_control(&listener, &mut events).await;
        request_switch(&mut old, &target, 11, None).await;
        let mut probe = accept(&target).await;
        assert!(hello(&mut probe).await.probe);

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(9)).await;
        assert!(futures_util::poll!(std::pin::pin!(probe.next())).is_pending());
        tokio::time::advance(Duration::from_secs(1)).await;
        // 等待套接字可读前恢复时钟，避免运行时空闲时跳到外层超时。
        tokio::time::resume();
        let result = endpoint_result(&mut old).await;
        assert_eq!(result.seq, 11);
        assert!(!result.success);
        assert!(result.error.contains("超时"));
        assert_eq!(result.request_id, None);
        assert!(matches!(
            probe.next().await,
            Some(Err(_)) | Some(Ok(Message::Close(_))) | None
        ));
        assert_eq!(fs::read(&path).unwrap(), original);
        session
            .send(Payload::Metrics(Metrics::default()))
            .await
            .unwrap();
        assert!(matches!(read(&mut old).await, Payload::Metrics(_)));
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dropping_the_control_connection_cancels_its_pending_probe() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let original = fs::read(&path).unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let (mut old, _, _) = accept_control(&listener, &mut events).await;
        request_switch(&mut old, &target, 12, None).await;
        let mut probe = accept(&target).await;
        assert!(hello(&mut probe).await.probe);
        old.close(None).await.unwrap();
        assert!(matches!(
            probe.next().await,
            Some(Err(_)) | Some(Ok(Message::Close(_))) | None
        ));
        let (mut current, _, session) = accept_control(&listener, &mut events).await;
        assert_eq!(fs::read(&path).unwrap(), original);
        session
            .send(Payload::Metrics(Metrics::default()))
            .await
            .unwrap();
        assert!(matches!(read(&mut current).await, Payload::Metrics(_)));
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rejects_then_reconnects_and_registers_with_the_actual_version() {
    timeout(Duration::from_secs(12), async {
        let (listener, config, _dir) = setup().await;
        let address = config.server.clone();
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));

        let mut blocked = BufReader::new(listener.accept().await.unwrap().0);
        let mut headers = (&mut blocked).lines();
        assert_eq!(
            headers.next_line().await.unwrap().unwrap(),
            "GET /agent/v1/ws HTTP/1.1"
        );
        while !headers.next_line().await.unwrap().unwrap().is_empty() {}
        blocked
            .get_mut()
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        drop(blocked);
        let first_rejection = Instant::now();

        let mut peer = accept(&listener).await;
        let registration = hello(&mut peer).await;
        assert!(first_rejection.elapsed() + Duration::from_millis(100) >= FIRST_RETRY);
        assert_eq!(registration.agent_version, AGENT_VERSION);
        assert_eq!(registration.os, env::consts::OS);
        assert_eq!(registration.arch, env::consts::ARCH);
        assert_eq!(registration.server_address, address);
        assert_eq!(registration.secret, "fixture-secret");
        assert_eq!(registration.uuid, UUID);
        assert!(!registration.tls);
        assert!(!registration.probe);
        assert!(registration.force_update_disabled && registration.remote_uninstall_disabled);
        send(
            &mut peer,
            Payload::Reject(Reject {
                reason: 99,
                detail: "fixture rejection".into(),
            }),
        )
        .await;
        let second_rejection = Instant::now();
        let mut peer = accept(&listener).await;
        assert_eq!(hello(&mut peer).await, registration);
        assert!(second_rejection.elapsed() + Duration::from_millis(100) >= FIRST_RETRY * 2);
        let version = registration.protocol_version;
        send(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: version,
                update_policy: None,
            }),
        )
        .await;
        let first = connected(&mut events).await;
        assert_eq!(first.master_protocol_version(), version);
        peer.close(None).await.unwrap();

        let connected_at = Instant::now();
        let mut peer = accept(&listener).await;
        assert!(connected_at.elapsed() < Duration::from_secs(4));
        assert_eq!(hello(&mut peer).await, registration);
        send(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: version,
                update_policy: None,
            }),
        )
        .await;
        let second = connected(&mut events).await;
        assert_eq!(
            first.send(Payload::Metrics(Metrics::default())).await,
            Err(SendError::Disconnected)
        );
        assert_eq!(
            second.send(Payload::Metrics(Metrics::default())).await,
            Ok(SendOutcome::Queued)
        );
        assert!(matches!(read(&mut peer).await, Payload::Metrics(_)));
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn different_protocol_versions_preserve_known_messages_and_reject_bad_frames() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, _dir) = setup().await;
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let mut peer = accept(&listener).await;
        let version = hello(&mut peer).await.protocol_version;
        send(&mut peer, Payload::Welcome(Welcome { protocol_version: version + 1 , update_policy: None,})).await;
        let session = connected(&mut events).await;
        assert_eq!(session.master_protocol_version(), version + 1);
        assert_eq!(session.send(Payload::Metrics(Metrics::default())).await, Ok(SendOutcome::Queued));
        assert!(matches!(read(&mut peer).await, Payload::Metrics(_)));
        peer.send(Message::Binary(vec![0xa2, 0x06, 0].into())).await.unwrap();
        send(&mut peer, Payload::ConfigGet(ConfigGet { request_id: 42 })).await;
        assert!(matches!(read(&mut peer).await, Payload::ConfigData(result)
            if result.request_id == 42 && result.config.is_some()));
        send(&mut peer, Payload::UpdateAgent(UpdateAgent { version: "1.2.3".into() })).await;
        assert!(matches!(events.recv().await, Some(Event::Message(Payload::UpdateAgent(update))) if update.version == "1.2.3"));
        send(&mut peer, Payload::Uninstall(Uninstall { request_id: 0 })).await;
        assert!(matches!(read(&mut peer).await, Payload::UninstallResult(result)
            if result.request_id == 0 && result.status == UninstallStatus::Failed as i32 && !result.error.is_empty()));

        peer.send(Message::Binary(vec![0x12, 0x02, 0x08].into())).await.unwrap();
        let mut peer = accept(&listener).await;
        hello(&mut peer).await;
        send(&mut peer, Payload::Welcome(Welcome { protocol_version: version , update_policy: None,})).await;
        connected(&mut events).await;
        send(&mut peer, Payload::SwitchEndpoint(SwitchEndpoint {
            seq: 43, address: "example.com:0".into(), tls: false, timeout_secs: None,
            request_id: None,
        })).await;
        assert!(matches!(read(&mut peer).await, Payload::EndpointResult(result)
            if result.seq == 43 && !result.success && !result.error.is_empty()));
        send(
            &mut peer,
            Payload::ProbeTask(ProbeTask {
                task_id: 44,
                service_id: 45,
                r#type: ProbeType::Tcp as i32,
                target: "example.com:443".into(),
                large_packet: true,
                packet_size: None,
            }),
        )
        .await;
        assert!(matches!(read(&mut peer).await, Payload::ProbeResult(result)
            if result.task_id == 44 && result.service_id == 45 && !result.success && !result.error.is_empty()));
        agent.abort();
    }).await.unwrap();
}

#[tokio::test]
async fn sends_ping_and_disconnects_when_the_peer_is_silent() {
    timeout(Duration::from_secs(150), async {
        let (listener, mut config, _dir) = setup().await;
        let handshake = tokio::spawn(async move {
            let mut peer = accept(&listener).await;
            let version = hello(&mut peer).await.protocol_version;
            send(
                &mut peer,
                Payload::Welcome(Welcome {
                    protocol_version: version,
                    update_policy: None,
                }),
            )
            .await;
            peer
        });
        let registration = registration(&config, 1, &config.server, config.tls, false);
        let (socket, _) = establish(registration, config.insecure_tls).await.unwrap();
        let mut peer = handshake.await.unwrap();
        let queue = Queue::default();
        let session = Session {
            local_protocol_version: 1,
            master_protocol_version: 1,
            sender: Arc::clone(&queue.sender),
            settings: watch::Sender::new(config.node_config()),
            probe_intervals: Arc::default(),
            update_config: watch::Sender::new((
                config.channel.clone(),
                config.github_mirrors.clone(),
            )),
            report_update_on_connect: false,
        };
        let (event_sender, _events) = mpsc::unbounded_channel();
        let control = tokio::spawn(async move {
            serve(
                socket,
                &session,
                queue,
                &mut Handler(event_sender),
                &mut config,
                &mut 0,
            )
            .await
        });
        tokio::task::yield_now().await;

        tokio::time::pause();
        tokio::time::advance(PING_PERIOD).await;
        assert!(matches!(peer.next().await, Some(Ok(Message::Ping(_)))));
        // 保持主控沉默：读取 Ping 会安排自动 Pong，但此处不再读写主控连接。
        tokio::time::advance(IDLE_TIMEOUT).await;
        assert!(matches!(control.await.unwrap(), Err(error)
            if error.downcast_ref::<tokio::time::error::Elapsed>().is_some()));
    })
    .await
    .unwrap();
}

#[test]
fn envelope_ignores_unknown_payloads_and_rejects_multiple_known_payloads() {
    assert!(decode(&[0xa2, 0x06, 0]).unwrap().is_none());
    assert!(decode(&[0x12, 0x02, 0x08, 0x01, 0x1a, 0x00]).is_err());
}

#[test]
fn decode_rejects_config_view_and_switch_endpoint_in_one_frame() {
    let mut frame = Envelope {
        payload: Some(Payload::ConfigView(ConfigView { request_id: 1 })),
    }
    .encode_to_vec();
    Envelope {
        payload: Some(Payload::SwitchEndpoint(SwitchEndpoint::default())),
    }
    .encode(&mut frame)
    .unwrap();
    assert!(matches!(decode(&frame), Err(error) if error.to_string() == "Envelope 包含多条消息"));
}

#[test]
fn decode_rejects_multiple_payloads_including_probe_stats_or_config_view_data() {
    for payload in [
        Payload::ProbeStats(pikalot_protocol::ProbeStats::default()),
        Payload::ConfigViewData(ConfigViewData::default()),
    ] {
        let mut frame = Envelope {
            payload: Some(Payload::ConfigView(ConfigView { request_id: 1 })),
        }
        .encode_to_vec();
        Envelope {
            payload: Some(payload),
        }
        .encode(&mut frame)
        .unwrap();
        assert!(
            matches!(decode(&frame), Err(error) if error.to_string() == "Envelope 包含多条消息")
        );
    }
}

#[test]
fn reserved_and_unknown_stream_kinds_are_rejected() {
    for kind in [3, 999] {
        let payload = Payload::OpenStream(OpenStream {
            token: "fixture".into(),
            kind,
            ..Default::default()
        });
        let config = NodeConfig {
            disable_command_execute: true,
            ..Default::default()
        };
        assert!(crate::downlink::disabled_result(&payload, &config).is_none());
        assert!(matches!(
            crate::downlink::invalid_result(&payload),
            Some(Payload::StreamError(error)) if error.code == StreamErrorCode::StreamErrorFailed as i32
        ));
    }
}

#[test]
fn decode_rejects_multiple_payloads_including_update_state() {
    let update_policy = Envelope {
        payload: Some(Payload::UpdatePolicy(pikalot_protocol::UpdatePolicy {
            channel: "stable".into(),
            github_mirrors: Vec::new(),
            automatic: Some(true),
        })),
    }
    .encode_to_vec();
    let update_state = Envelope {
        payload: Some(Payload::UpdateState(pikalot_protocol::UpdateState {
            channel: "stable".into(),
            automatic: true,
        })),
    }
    .encode_to_vec();

    let mut policy_then_state = update_policy.clone();
    policy_then_state.extend_from_slice(&update_state);
    assert!(decode(&policy_then_state).is_err());

    let mut state_then_policy = update_state.clone();
    state_then_policy.extend_from_slice(&update_policy);
    assert!(decode(&state_then_policy).is_err());

    let mut duplicate_state = update_state.clone();
    duplicate_state.extend_from_slice(&update_state);
    assert!(decode(&duplicate_state).is_err());

    assert!(matches!(
        decode(&update_policy),
        Ok(Some(Payload::UpdatePolicy(policy)))
            if policy.channel == "stable" && policy.automatic == Some(true)
    ));
}

async fn get_config(peer: &mut Peer, request_id: u64) -> ConfigData {
    send(peer, Payload::ConfigGet(ConfigGet { request_id })).await;
    let Payload::ConfigData(result) = read(peer).await else {
        panic!("预期 ConfigData");
    };
    assert_eq!(result.request_id, request_id);
    result
}

async fn set_config(peer: &mut Peer, request_id: u64, config: NodeConfig) -> ConfigSetResult {
    send(
        peer,
        Payload::ConfigSet(ConfigSet {
            request_id,
            config: Some(config),
        }),
    )
    .await;
    let Payload::ConfigSetResult(result) = read(peer).await else {
        panic!("预期 ConfigSetResult");
    };
    assert_eq!(result.request_id, request_id);
    result
}

#[tokio::test]
async fn config_set_is_live_and_preserved_across_endpoint_switch() {
    timeout(Duration::from_secs(15), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let source = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            format!("{source}channel = 'stable'\ninsecure_tls = false\nextra = '保留'\n"),
        )
        .unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (events_tx, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(events_tx)));
        let (mut peer, initial_hello, session) = accept_control(&listener, &mut events).await;
        assert!(initial_hello.force_update_disabled && initial_hello.remote_uninstall_disabled);
        let initial = get_config(&mut peer, 1).await;
        assert!(initial.error.is_none() && initial.error_code.is_none());
        let mut next = initial.config.unwrap();
        assert_eq!(next.report_interval_secs, 3);
        let mut settings = session.subscribe_config();

        request_switch(&mut peer, &target, 1, None).await;
        let mut probe = accept(&target).await;
        let registration = hello(&mut probe).await;
        assert!(registration.probe);

        next.report_interval_secs = 1;
        next.ip_report_period_secs = 30;
        next.disk_allowlist = vec!["/fixture".into()];
        next.nic_allowlist = [("fixture0".into(), true), ("fixture1".into(), false)].into();
        next.disable_auto_update = true;
        next.disable_command_execute = true;
        next.disable_probe = true;
        next.disable_force_update = false;
        next.disable_remote_uninstall = false;
        next.temperature = true;
        next.skip_connection_count = true;
        next.skip_process_count = true;
        next.debug = true;
        let result = set_config(&mut peer, 2, next.clone()).await;
        assert!(result.success && result.error.is_empty(), "{result:?}");
        assert!(settings.has_changed().unwrap());
        assert_eq!(*settings.borrow_and_update(), next);
        assert_eq!(get_config(&mut peer, 3).await.config, Some(next.clone()));

        let before = fs::read_to_string(&path).unwrap();
        let mut invalid = next.clone();
        invalid.ip_report_period_secs = 29;
        invalid.disable_command_execute = false;
        let result = set_config(&mut peer, 4, invalid).await;
        assert!(!result.success && !result.error.is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert!(!settings.has_changed().unwrap());

        send(
            &mut peer,
            Payload::RunTask(RunTask {
                run_id: 5,
                command: "fixture".into(),
            }),
        )
        .await;
        let Payload::TaskResult(result) = read(&mut peer).await else {
            panic!("预期 TaskResult");
        };
        assert_eq!(result.run_id, 5);
        assert_eq!(
            result.error_code,
            Some(TaskErrorCode::TaskErrorDisabled as i32)
        );
        for kind in [StreamKind::Terminal, StreamKind::File] {
            send(
                &mut peer,
                Payload::OpenStream(OpenStream {
                    token: "fixture".into(),
                    kind: kind as i32,
                    cols: (kind == StreamKind::Terminal).then_some(80),
                    rows: (kind == StreamKind::Terminal).then_some(24),
                }),
            )
            .await;
            let Payload::StreamError(result) = read(&mut peer).await else {
                panic!("预期 StreamError");
            };
            assert_eq!(result.code, StreamErrorCode::StreamErrorDisabled as i32);
        }
        send(
            &mut peer,
            Payload::ProbeTask(ProbeTask {
                task_id: 6,
                service_id: 7,
                r#type: ProbeType::Tcp as i32,
                target: "example.com:80".into(),
                ..Default::default()
            }),
        )
        .await;
        let Payload::ProbeResult(result) = read(&mut peer).await else {
            panic!("预期 ProbeResult");
        };
        assert_eq!(result.task_id, 6);
        assert!(!result.success && result.error == "已禁用");

        send(
            &mut probe,
            Payload::Welcome(Welcome {
                protocol_version: registration.protocol_version,
                update_policy: None,
            }),
        )
        .await;
        assert!(endpoint_result(&mut peer).await.success);
        let (mut peer, reconnected, reconnected_session) =
            accept_control(&target, &mut events).await;
        assert!(!reconnected.force_update_disabled && !reconnected.remote_uninstall_disabled);
        next.report_interval_secs = 2;
        next.disable_force_update = true;
        next.disable_remote_uninstall = true;
        assert!(set_config(&mut peer, 8, next.clone()).await.success);
        assert_eq!(session.node_config(), next);
        let mut lifecycle_handler = crate::Agent::default();
        assert!(lifecycle_handler.message(
            &reconnected_session,
            Payload::UpdateAgent(UpdateAgent {
                version: "9.9.9".into(),
            }),
        ));
        let Payload::UpdateResult(result) = read(&mut peer).await else {
            panic!("预期 UpdateResult");
        };
        assert_eq!(
            result.status,
            pikalot_protocol::UpdateStatus::Disabled as i32
        );
        assert!(lifecycle_handler.message(
            &reconnected_session,
            Payload::Uninstall(Uninstall { request_id: 9 }),
        ));
        let Payload::UninstallResult(result) = read(&mut peer).await else {
            panic!("预期 UninstallResult");
        };
        assert_eq!(result.status, UninstallStatus::Disabled as i32);

        let document: toml::Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            document["server"].as_str().unwrap(),
            target.local_addr().unwrap().to_string()
        );
        assert_eq!(document["tls"].as_bool(), Some(false));
        assert_eq!(document["uuid"].as_str(), Some(UUID));
        assert_eq!(document["secret"].as_str(), Some("fixture-secret"));
        assert_eq!(document["channel"].as_str(), Some("stable"));
        assert_eq!(document["insecure_tls"].as_bool(), Some(false));
        assert_eq!(document["extra"].as_str(), Some("保留"));
        assert_eq!(document["report_interval_secs"].as_integer(), Some(2));
        assert_eq!(document["disk_allowlist"][0].as_str(), Some("/fixture"));
        assert_eq!(document["nic_allowlist"]["fixture1"].as_bool(), Some(false));
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn config_errors_keep_live_settings() {
    timeout(Duration::from_secs(10), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let (events_tx, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(events_tx)));
        let (mut peer, _, session) = accept_control(&listener, &mut events).await;
        let initial = session.node_config();
        let mut next = initial.clone();
        next.report_interval_secs = 1;
        next.debug = true;

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

            let before = fs::read_to_string(&path).unwrap();
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&path)
                .unwrap();
            let result = set_config(&mut peer, 1, next.clone()).await;
            assert!(!result.success && !result.error.is_empty());
            assert_eq!(fs::read_to_string(&path).unwrap(), before);
            assert_eq!(session.node_config(), initial);
            drop(lock);
        }

        fs::remove_file(&path).unwrap();
        let original_error = fs::read_to_string(&path).unwrap_err().to_string();
        let failed = get_config(&mut peer, 2).await;
        assert_eq!(
            failed.error_code,
            Some(ConfigErrorCode::ConfigErrorFailed as i32)
        );
        assert_eq!(failed.error.as_deref(), Some(original_error.as_str()));
        assert!(failed.config.is_none());
        let failed = set_config(&mut peer, 3, next).await;
        assert!(!failed.success);
        assert_eq!(failed.error, original_error);
        assert_eq!(session.node_config(), initial);
        assert!(!path.exists());
        agent.abort();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn live_metrics_use_the_new_period_and_allowlists() {
    timeout(Duration::from_secs(15), async {
        let (listener, mut config, _dir) = setup().await;
        config.report_interval_secs = 4;
        let (events_tx, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(events_tx)));
        let (mut peer, _, session) = accept_control(&listener, &mut events).await;
        let (_temperature, samples) = watch::channel(Some(42.0));
        let reporting = tokio::spawn(crate::reporting::report_metrics(session.clone(), samples));
        assert!(matches!(read(&mut peer).await, Payload::HostInfo(_)));

        let mut next = session.node_config();
        next.report_interval_secs = 1;
        next.disk_allowlist = vec!["/missing-fixture-mount".into()];
        next.nic_allowlist = [("missing-fixture-interface".into(), true)].into();
        next.skip_connection_count = true;
        next.skip_process_count = true;
        send(
            &mut peer,
            Payload::ConfigSet(ConfigSet {
                request_id: 1,
                config: Some(next),
            }),
        )
        .await;
        timeout(Duration::from_secs(3), async {
            let (mut saved, mut sampled) = (false, false);
            while !saved || !sampled {
                match read(&mut peer).await {
                    Payload::ConfigSetResult(result) => {
                        assert!(result.success, "{}", result.error);
                        saved = true;
                    }
                    Payload::HostInfo(host) => assert_eq!(host.disk_total, 0),
                    Payload::Metrics(metrics) => {
                        assert_eq!(metrics.disk_used, 0);
                        assert_eq!(metrics.net_up_total, 0);
                        assert_eq!(metrics.net_down_total, 0);
                        assert_eq!(metrics.net_up_speed, 0.0);
                        assert_eq!(metrics.net_down_speed, 0.0);
                        assert!(metrics.process_count.is_none());
                        assert!(metrics.tcp_count.is_none() && metrics.udp_count.is_none());
                        assert!(metrics.temperature.is_none());
                        sampled = true;
                    }
                    other => panic!("非预期指标上报消息：{other:?}"),
                }
            }
        })
        .await
        .unwrap();
        reporting.abort();
        agent.abort();
    })
    .await
    .unwrap();
}

async fn open_file_stream(control: &mut Peer, token: &str) {
    send(
        control,
        Payload::OpenStream(OpenStream {
            token: token.into(),
            kind: StreamKind::File as i32,
            ..Default::default()
        }),
    )
    .await;
}

async fn send_file_request(peer: &mut Peer, op: &str, path: &std::path::Path, size: Option<u64>) {
    let path = path.to_str().unwrap().replace('\\', "\\\\");
    let size = size.map_or_else(String::new, |size| format!(r#","size":{size}"#));
    peer.send(Message::Text(
        format!(r#"{{"op":"{op}","path":"{path}"{size}}}"#).into(),
    ))
    .await
    .unwrap();
}

async fn file_text(peer: &mut Peer) -> String {
    let Message::Text(text) = peer.next().await.unwrap().unwrap() else {
        panic!("预期文件协议文本帧");
    };
    text.to_string()
}

async fn file_chunk(peer: &mut Peer, bytes: Vec<u8>) {
    peer.send(Message::Binary(bytes.into())).await.unwrap();
}

#[tokio::test]
async fn file_stream_rejects_disabled_and_reports_handshake_failure() {
    timeout(Duration::from_secs(5), async {
        let (listener, mut config, _dir) = setup().await;
        config.disable_command_execute = true;
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, session) = accept_control(&listener, &mut events).await;
        open_file_stream(&mut control, "disabled_token").await;
        let Payload::StreamError(error) = read(&mut control).await else {
            panic!("预期 StreamError");
        };
        assert_eq!(error.token, "disabled_token");
        assert_eq!(error.code, StreamErrorCode::StreamErrorDisabled as i32);
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());

        let mut config = session.node_config();
        config.disable_command_execute = false;
        assert!(set_config(&mut control, 1, config).await.success);
        open_file_stream(&mut control, "failed-token").await;
        drop(listener.accept().await.unwrap());
        let Payload::StreamError(error) = read(&mut control).await else {
            panic!("预期 StreamError");
        };
        assert_eq!(error.token, "failed-token");
        assert_eq!(error.code, StreamErrorCode::StreamErrorFailed as i32);
        assert!(!error.detail.is_empty());

        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
#[allow(clippy::result_large_err)] // 握手回调的错误类型由 tungstenite 定义。
async fn file_stream_lists_and_downloads_in_order() {
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::handshake::server::{Request, Response},
    };

    timeout(Duration::from_secs(10), async {
        let (listener, config, dir) = setup().await;
        let subdir = dir.path().join("directory");
        let file = dir.path().join("示例.bin");
        let mut expected = vec![0x4d; 1024 * 1024];
        expected.extend_from_slice("尾部".as_bytes());
        fs::create_dir(&subdir).unwrap();
        fs::write(&file, &expected).unwrap();
        #[cfg(windows)]
        let links = [
            std::os::windows::fs::symlink_dir(&subdir, dir.path().join("dir-link")).is_ok(),
            std::os::windows::fs::symlink_file(&file, dir.path().join("file-link")).is_ok(),
            std::os::windows::fs::symlink_file(
                dir.path().join("missing"),
                dir.path().join("dangling"),
            )
            .is_ok(),
        ];
        #[cfg(unix)]
        let links = [
            std::os::unix::fs::symlink(&subdir, dir.path().join("dir-link")).is_ok(),
            std::os::unix::fs::symlink(&file, dir.path().join("file-link")).is_ok(),
            std::os::unix::fs::symlink(dir.path().join("missing"), dir.path().join("dangling"))
                .is_ok(),
        ];
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, _) = accept_control(&listener, &mut events).await;
        open_file_stream(&mut control, "file-token_1").await;
        let mut peer = accept_hdr_async(
            listener.accept().await.unwrap().0,
            |request: &Request, response: Response| {
                assert_eq!(request.method(), "GET");
                assert_eq!(request.uri().path(), "/agent/v1/stream/file-token_1");
                Ok(response)
            },
        )
        .await
        .unwrap();

        send_file_request(&mut peer, "list", dir.path(), None).await;
        let list = file_text(&mut peer).await;
        let path = dir.path().to_str().unwrap().replace('\\', "\\\\");
        assert!(list.starts_with(&format!(r#"{{"type":"list","path":"{path}","entries":["#)));
        assert!(list.contains(r#"{"name":"directory","type":"dir"}"#));
        assert!(list.contains(r#"{"name":"示例.bin","type":"file"}"#));
        for (exists, entry) in links.into_iter().zip([
            r#"{"name":"dir-link","type":"dir"}"#,
            r#"{"name":"file-link","type":"file"}"#,
            r#"{"name":"dangling","type":"file"}"#,
        ]) {
            if exists {
                assert!(list.contains(entry), "{list}");
            }
        }

        send_file_request(&mut peer, "download", &file, None).await;
        assert_eq!(
            file_text(&mut peer).await,
            format!(r#"{{"type":"download_begin","size":{}}}"#, expected.len())
        );
        for chunk in expected.chunks(1024 * 1024) {
            let Message::Binary(bytes) = peer.next().await.unwrap().unwrap() else {
                panic!("预期下载二进制帧");
            };
            assert_eq!(bytes.as_ref(), chunk);
        }
        assert_eq!(file_text(&mut peer).await, r#"{"type":"done"}"#);

        send_file_request(&mut peer, "download", &dir.path().join("missing"), None).await;
        assert!(file_text(&mut peer)
            .await
            .starts_with(r#"{"type":"error","detail":"#));

        stop.send(true).unwrap();
        agent.await.unwrap();
        assert!(matches!(
            peer.next().await,
            None | Some(Err(_)) | Some(Ok(Message::Close(_)))
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn file_stream_uploads_and_recovers_after_failure() {
    timeout(Duration::from_secs(10), async {
        let (listener, config, dir) = setup().await;
        let file = dir.path().join("upload.bin");
        fs::write(&file, "旧文件内容").unwrap();
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, session) = accept_control(&listener, &mut events).await;
        open_file_stream(&mut control, "upload-token").await;
        let mut peer = accept(&listener).await;

        send_file_request(&mut peer, "upload", &file, Some(4)).await;
        file_chunk(&mut peer, vec![1, 2]).await;
        file_chunk(&mut peer, vec![3, 4]).await;
        assert_eq!(file_text(&mut peer).await, r#"{"type":"done"}"#);
        assert_eq!(fs::read(&file).unwrap(), [1, 2, 3, 4]);

        send_file_request(&mut peer, "upload", &file, Some(1)).await;
        file_chunk(&mut peer, vec![5, 6]).await;
        assert!(file_text(&mut peer).await.contains("上传数据超过声明大小"));
        file_chunk(&mut peer, vec![7]).await;

        send_file_request(&mut peer, "upload", dir.path(), Some(1)).await;
        assert!(file_text(&mut peer)
            .await
            .starts_with(r#"{"type":"error","detail":"#));
        file_chunk(&mut peer, vec![8]).await;

        send_file_request(&mut peer, "upload", &file, Some(1)).await;
        send_file_request(&mut peer, "list", dir.path(), None).await;
        assert!(file_text(&mut peer).await.contains("上传期间收到文本帧"));
        file_chunk(&mut peer, vec![9]).await;

        send_file_request(&mut peer, "upload", &file, Some(0)).await;
        assert_eq!(file_text(&mut peer).await, r#"{"type":"done"}"#);
        assert_eq!(fs::metadata(&file).unwrap().len(), 0);

        session
            .send(Payload::UninstallResult(
                pikalot_protocol::UninstallResult {
                    request_id: 1,
                    status: UninstallStatus::Accepted as i32,
                    error: String::new(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(
            read(&mut control).await,
            Payload::UninstallResult(_)
        ));
        assert!(matches!(
            peer.next().await,
            None | Some(Err(_)) | Some(Ok(Message::Close(_)))
        ));
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[path = "terminal/tests.rs"]
mod terminal;

#[path = "command/control_tests.rs"]
mod command;

#[path = "file_management/delete_tests.rs"]
mod file_delete;
