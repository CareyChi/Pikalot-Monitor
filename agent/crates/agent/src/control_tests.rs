use super::*;
use pikalot_protocol::{
    Metrics, ProbeTask, ProbeType, SwitchEndpoint, Uninstall, UpdateAgent, Welcome,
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
        }),
    )
    .await;
    let session = connected(events).await;
    (peer, registration, session)
}

async fn request_switch(peer: &mut Peer, target: &TcpListener, seq: u64) {
    send(
        peer,
        Payload::SwitchEndpoint(SwitchEndpoint {
            seq,
            address: target.local_addr().unwrap().to_string(),
            tls: false,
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
                protocol_version: registration.protocol_version,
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

        request_switch(&mut old, &target, 10).await;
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
                error: String::new()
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
        request_switch(&mut new, &listener, 9).await;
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
async fn rejected_probe_keeps_current_connection_and_config() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, dir) = setup().await;
        let path = dir.path().join("agent.toml");
        let original = fs::read(&path).unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let (mut old, _, session) = accept_control(&listener, &mut events).await;
        request_switch(&mut old, &target, 10).await;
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
        request_switch(&mut old, &target, 11).await;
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
        assert_eq!(result.error, "deadline has elapsed");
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
        request_switch(&mut old, &target, 12).await;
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
            }),
        )
        .await;
        let first = connected(&mut events).await;
        assert_eq!(first.master_protocol_version(), version);
        assert!(first.business_enabled());
        peer.close(None).await.unwrap();

        let connected_at = Instant::now();
        let mut peer = accept(&listener).await;
        assert!(connected_at.elapsed() < Duration::from_secs(4));
        assert_eq!(hello(&mut peer).await, registration);
        send(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: version,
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
async fn version_mismatch_preserves_basic_channel_and_rejects_bad_frames() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, _dir) = setup().await;
        let (event_sender, mut events) = mpsc::unbounded_channel();
        let agent = tokio::spawn(run(config, Handler(event_sender)));
        let mut peer = accept(&listener).await;
        let version = hello(&mut peer).await.protocol_version;
        send(&mut peer, Payload::Welcome(Welcome { protocol_version: version + 1 })).await;
        let session = connected(&mut events).await;
        assert!(!session.business_enabled());
        assert_eq!(session.send(Payload::Metrics(Metrics::default())).await, Err(SendError::ProtocolMismatch));
        send(&mut peer, Payload::SwitchEndpoint(SwitchEndpoint {
            seq: 42,
            address: "example.com:443".into(),
            tls: true,
        })).await;
        send(&mut peer, Payload::UpdateAgent(UpdateAgent { version: "1.2.3".into() })).await;
        assert!(matches!(events.recv().await, Some(Event::Message(Payload::UpdateAgent(update))) if update.version == "1.2.3"));
        send(&mut peer, Payload::Uninstall(Uninstall { request_id: 0 })).await;
        assert!(matches!(read(&mut peer).await, Payload::UninstallResult(result)
            if result.request_id == 0 && result.status == UninstallStatus::Failed as i32 && !result.error.is_empty()));

        peer.send(Message::Binary(vec![0x12, 0x02, 0x08].into())).await.unwrap();
        let mut peer = accept(&listener).await;
        hello(&mut peer).await;
        send(&mut peer, Payload::Welcome(Welcome { protocol_version: version })).await;
        connected(&mut events).await;
        send(&mut peer, Payload::SwitchEndpoint(SwitchEndpoint {
            seq: 43, address: "example.com:0".into(), tls: false,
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
