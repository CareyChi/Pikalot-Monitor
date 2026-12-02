use super::*;
use tokio::io::AsyncReadExt;

async fn open_nat(control: &mut Peer, token: &str, address: String) {
    send(
        control,
        Payload::OpenStream(OpenStream {
            token: token.into(),
            kind: StreamKind::Nat as i32,
            local_address: Some(address),
            ..Default::default()
        }),
    )
    .await;
}

async fn stream_error(control: &mut Peer, token: &str, code: StreamErrorCode) {
    let Payload::StreamError(error) = read(control).await else {
        panic!("预期 StreamError");
    };
    assert_eq!(error.token, token);
    assert_eq!(error.code, code as i32);
    assert!(!error.detail.is_empty());
}

async fn connected_nat(
    listener: &TcpListener,
    control: &mut Peer,
    token: &str,
) -> (TcpStream, Peer) {
    let local = TcpListener::bind("127.0.0.1:0").await.unwrap();
    open_nat(control, token, local.local_addr().unwrap().to_string()).await;
    let (local, _) = local.accept().await.unwrap();
    let peer = accept(listener).await;
    (local, peer)
}

#[tokio::test]
async fn nat_checks_disable_and_reports_connection_failures() {
    timeout(Duration::from_secs(10), async {
        let (listener, mut config, _directory) = setup().await;
        config.disable_nat = true;
        let local = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = local.local_addr().unwrap().to_string();
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, session) = accept_control(&listener, &mut events).await;
        open_nat(&mut control, "disabled-nat", address.clone()).await;
        stream_error(
            &mut control,
            "disabled-nat",
            StreamErrorCode::StreamErrorDisabled,
        )
        .await;
        assert!(timeout(Duration::from_millis(100), local.accept())
            .await
            .is_err());
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());

        let mut settings = session.node_config();
        settings.disable_nat = false;
        assert!(set_config(&mut control, 1, settings).await.success);
        drop(local);
        open_nat(&mut control, "missing-nat", address).await;
        stream_error(
            &mut control,
            "missing-nat",
            StreamErrorCode::StreamErrorFailed,
        )
        .await;
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());

        let local = TcpListener::bind("127.0.0.1:0").await.unwrap();
        open_nat(
            &mut control,
            "failed-nat-ws",
            local.local_addr().unwrap().to_string(),
        )
        .await;
        let (mut local, _) = local.accept().await.unwrap();
        drop(listener.accept().await.unwrap());
        stream_error(
            &mut control,
            "failed-nat-ws",
            StreamErrorCode::StreamErrorFailed,
        )
        .await;
        assert_eq!(local.read(&mut [0]).await.unwrap(), 0);

        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn nat_relays_full_duplex_and_closes_the_other_endpoint() {
    timeout(Duration::from_secs(15), async {
        let (listener, mut config, _directory) = setup().await;
        config.disable_command_execute = true;
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, _) = accept_control(&listener, &mut events).await;
        for close_ws in [false, true] {
            let (local, peer) = connected_nat(&listener, &mut control, "duplex-nat").await;
            let (mut local_read, mut local_write) = local.into_split();
            let (mut ws_write, mut ws_read) = peer.split();
            let to_local = vec![0x35; 1024 * 1024];
            let to_master = vec![0xa7; 1024 * 1024];
            let mut local_received = vec![0; to_local.len()];
            let send_ws = async {
                ws_write
                    .send(Message::Binary(to_local.clone().into()))
                    .await
                    .unwrap();
            };
            let send_local = async {
                local_write.write_all(&to_master).await.unwrap();
            };
            let receive_local = async {
                local_read.read_exact(&mut local_received).await.unwrap();
            };
            let receive_ws = async {
                let mut received = Vec::new();
                while received.len() < to_master.len() {
                    let Message::Binary(bytes) = ws_read.next().await.unwrap().unwrap() else {
                        panic!("预期二进制穿透帧");
                    };
                    assert!(!bytes.is_empty() && bytes.len() <= 64 * 1024);
                    received.extend_from_slice(&bytes);
                }
                assert_eq!(received, to_master);
            };
            tokio::join!(send_ws, send_local, receive_local, receive_ws);
            assert_eq!(local_received, to_local);

            ws_write
                .send(Message::Ping(b"fixture-ping".as_slice().into()))
                .await
                .unwrap();
            assert_eq!(
                ws_read.next().await.unwrap().unwrap(),
                Message::Pong(b"fixture-ping".as_slice().into())
            );
            if close_ws {
                ws_write.close().await.unwrap();
                assert_eq!(local_read.read(&mut [0]).await.unwrap(), 0);
            } else {
                local_write.shutdown().await.unwrap();
                assert!(matches!(
                    ws_read.next().await,
                    None | Some(Err(_)) | Some(Ok(Message::Close(_)))
                ));
                assert_eq!(local_read.read(&mut [0]).await.unwrap(), 0);
            }
        }
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn nat_enforces_message_limits_and_shutdown_closes_streams() {
    timeout(Duration::from_secs(10), async {
        let (listener, config, _directory) = setup().await;
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, _) = accept_control(&listener, &mut events).await;
        for frame in [
            Message::Text("invalid-nat-text".into()),
            Message::Binary(vec![0; 1024 * 1024 + 1].into()),
        ] {
            let (mut local, mut peer) =
                connected_nat(&listener, &mut control, "invalid-nat-frame").await;
            let _ = peer.send(frame).await;
            assert_eq!(local.read(&mut [0]).await.unwrap(), 0);
            assert!(matches!(
                peer.next().await,
                None | Some(Err(_)) | Some(Ok(Message::Close(_)))
            ));
        }
        let (mut local, mut peer) = connected_nat(&listener, &mut control, "shutdown-nat").await;
        stop.send(true).unwrap();
        agent.await.unwrap();
        assert_eq!(local.read(&mut [0]).await.unwrap(), 0);
        assert!(matches!(
            peer.next().await,
            None | Some(Err(_)) | Some(Ok(Message::Close(_)))
        ));
    })
    .await
    .unwrap();
}
