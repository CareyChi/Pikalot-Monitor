use super::*;

async fn open(control: &mut Peer, token: &str, cols: Option<u32>, rows: Option<u32>) {
    send(
        control,
        Payload::OpenStream(OpenStream {
            token: token.into(),
            kind: StreamKind::Terminal as i32,
            cols,
            rows,
            local_address: None,
        }),
    )
    .await;
}

async fn command(peer: &mut Peer, line: &str) {
    peer.send(Message::Binary(line.as_bytes().to_vec().into()))
        .await
        .unwrap();
}

async fn output(peer: &mut Peer, prefix: &str, suffix: &str) -> String {
    let mut received = Vec::new();
    loop {
        let Some(Ok(Message::Binary(bytes))) = peer.next().await else {
            panic!(
                "终端未收到 {prefix}…{suffix}，已收到 {:?}",
                String::from_utf8_lossy(&received)
            );
        };
        received.extend_from_slice(&bytes);
        let text = String::from_utf8_lossy(&received);
        if let Some((_, after)) = text.split_once(prefix) {
            if let Some((value, _)) = after.split_once(suffix) {
                return value.to_owned();
            }
        }
    }
}

async fn closed(peer: &mut Peer) {
    loop {
        match peer.next().await {
            Some(Ok(Message::Binary(_))) => {}
            Some(Ok(Message::Close(_))) | None => return,
            Some(Err(WsError::Protocol(
                tokio_tungstenite::tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
            ))) => return,
            other => panic!("预期终端连接关闭，收到 {other:?}"),
        }
    }
}

async fn rejected(control: &mut Peer, token: &str, code: StreamErrorCode) {
    let Payload::StreamError(error) = read(control).await else {
        panic!("预期 StreamError");
    };
    assert_eq!(error.token, token);
    assert_eq!(error.code, code as i32);
    assert!(!error.detail.is_empty());
}

#[tokio::test]
async fn terminal_checks_disabled_before_parameters_and_reports_handshake_failure() {
    timeout(Duration::from_secs(20), async {
        let (listener, mut config, _dir) = setup().await;
        config.disable_command_execute = true;
        let (events, mut received) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(events), shutdown));
        let (mut control, _, session) = accept_control(&listener, &mut received).await;

        open(&mut control, "disabled", None, Some(0)).await;
        rejected(
            &mut control,
            "disabled",
            StreamErrorCode::StreamErrorDisabled,
        )
        .await;
        let mut config = session.node_config();
        config.disable_command_execute = false;
        assert!(set_config(&mut control, 1, config).await.success);

        open(&mut control, "invalid", Some(u32::MAX), Some(24)).await;
        rejected(&mut control, "invalid", StreamErrorCode::StreamErrorFailed).await;
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());

        open(&mut control, "handshake-failed", Some(100), Some(30)).await;
        drop(listener.accept().await.unwrap());
        rejected(
            &mut control,
            "handshake-failed",
            StreamErrorCode::StreamErrorFailed,
        )
        .await;
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

struct Commands {
    pid: &'static str,
    size: &'static str,
    exit: &'static str,
    initial_size: &'static str,
    resized: &'static str,
}

#[cfg(windows)]
#[tokio::test]
async fn conpty_over_loopback() {
    terminal_lifecycle(Commands {
        pid: "Write-Output ('PI' + 'DA-' + $PID + '-PI' + 'DB')\r",
        size: "Write-Output ('SI' + 'ZEA-' + [Console]::WindowWidth + 'x' + [Console]::WindowHeight + '-SI' + 'ZEB')\r",
        exit: "exit\r",
        initial_size: "100x30",
        resized: "110x35",
    })
    .await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn pty_over_loopback() {
    terminal_lifecycle(Commands {
        pid: "sh -c 'printf \"PI\"\"DA-%s-PI\"\"DB\\n\" \"$PPID\"'\n",
        size: "stty size | sed 's/^/SI''ZEA-/;s/$/-SI''ZEB/'\n",
        exit: "exit\n",
        initial_size: "30 100",
        resized: "35 110",
    })
    .await;
}

#[allow(clippy::result_large_err)] // 握手回调的错误类型由 tungstenite 定义。
async fn data_connection(listener: &TcpListener, token: &str) -> Peer {
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::handshake::server::{Request, Response},
    };
    accept_hdr_async(
        listener.accept().await.unwrap().0,
        |request: &Request, response: Response| {
            assert_eq!(request.uri().path(), format!("/agent/v1/stream/{token}"));
            Ok(response)
        },
    )
    .await
    .unwrap()
}

async fn terminal_lifecycle(commands: Commands) {
    timeout(Duration::from_secs(30), async {
        let (listener, config, _dir) = setup().await;
        let (events, mut received) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(events), shutdown));
        let (mut control, _, session) = accept_control(&listener, &mut received).await;

        open(&mut control, "disconnect", Some(100), Some(30)).await;
        let mut peer = data_connection(&listener, "disconnect").await;
        command(&mut peer, commands.pid).await;
        let pid: u32 = output(&mut peer, "PIDA-", "-PIDB").await.parse().unwrap();
        assert!(alive(pid));
        command(&mut peer, commands.size).await;
        assert_eq!(
            output(&mut peer, "SIZEA-", "-SIZEB").await,
            commands.initial_size
        );
        peer.send(Message::Text(
            r#"{"type":"resize","cols":110,"rows":35}"#.into(),
        ))
        .await
        .unwrap();
        // ConPTY 通过控制管道提交尺寸变更，shell 可能先处理紧随其后的输入。
        timeout(Duration::from_secs(5), async {
            loop {
                command(&mut peer, commands.size).await;
                if output(&mut peer, "SIZEA-", "-SIZEB").await == commands.resized {
                    break;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("终端没有应用新的窗口尺寸");
        drop(peer);
        wait_for_exit(pid).await;

        open(&mut control, "shell-exit", Some(100), Some(30)).await;
        let mut peer = data_connection(&listener, "shell-exit").await;
        command(&mut peer, commands.pid).await;
        let pid: u32 = output(&mut peer, "PIDA-", "-PIDB").await.parse().unwrap();
        assert!(alive(pid));
        command(&mut peer, commands.exit).await;
        closed(&mut peer).await;
        wait_for_exit(pid).await;

        open(&mut control, "uninstall", Some(100), Some(30)).await;
        let mut peer = data_connection(&listener, "uninstall").await;
        command(&mut peer, commands.pid).await;
        let pid: u32 = output(&mut peer, "PIDA-", "-PIDB").await.parse().unwrap();
        assert!(alive(pid));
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
        closed(&mut peer).await;
        wait_for_exit(pid).await;

        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

async fn wait_for_exit(pid: u32) {
    timeout(Duration::from_secs(5), async {
        while alive(pid) {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("终端进程未退出");
}

#[cfg(target_os = "linux")]
fn alive(pid: u32) -> bool {
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows_sys::Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };

    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(ERROR_INVALID_PARAMETER as i32)
        );
        return false;
    }
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    match unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } {
        WAIT_OBJECT_0 => false,
        WAIT_TIMEOUT => true,
        _ => panic!("{}", std::io::Error::last_os_error()),
    }
}
