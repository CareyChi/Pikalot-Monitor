use super::*;

async fn run_task(peer: &mut Peer, run_id: u64, command: String) {
    send(peer, Payload::RunTask(RunTask { run_id, command })).await;
}

async fn task_result(peer: &mut Peer) -> pikalot_protocol::TaskResult {
    let Payload::TaskResult(result) = read(peer).await else {
        panic!("预期 TaskResult");
    };
    result
}

fn gated_command(
    ready: &std::path::Path,
    gate: &std::path::Path,
    done: &std::path::Path,
) -> String {
    let ready = ready.to_str().unwrap().replace('\'', "''");
    let gate = gate.to_str().unwrap().replace('\'', "''");
    let done = done.to_str().unwrap().replace('\'', "''");
    if cfg!(windows) {
        format!(
            "powershell -NoProfile -NonInteractive -Command \"[IO.File]::WriteAllText('{ready}', 'ready'); while (!(Test-Path -LiteralPath '{gate}')) {{ Start-Sleep -Milliseconds 20 }}; [IO.File]::WriteAllText('{done}', 'done'); [Console]::Write('old-result')\""
        )
    } else {
        format!("printf ready > '{ready}'; while [ ! -f '{gate}' ]; do sleep 0.02; done; printf done > '{done}'; printf old-result")
    }
}

async fn wait_for_file(path: &std::path::Path) {
    timeout(Duration::from_secs(5), async {
        while !path.exists() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("命令未到达同步点");
}

#[tokio::test]
async fn command_continues_after_disconnect_and_does_not_replay_results() {
    timeout(Duration::from_secs(15), async {
        let (listener, config, directory) = setup().await;
        let ready = directory.path().join("ready");
        let gate = directory.path().join("gate");
        let done = directory.path().join("done");
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut peer, _, old_session) = accept_control(&listener, &mut events).await;
        run_task(&mut peer, 101, gated_command(&ready, &gate, &done)).await;
        wait_for_file(&ready).await;

        run_task(&mut peer, 102, "echo concurrent".into()).await;
        let result = task_result(&mut peer).await;
        assert_eq!(result.run_id, 102);
        assert!(result.success, "{result:?}");
        assert!(!done.exists());

        drop(peer);
        let (mut peer, _, _) = accept_control(&listener, &mut events).await;
        assert!(!done.exists());
        fs::write(&gate, "continue").unwrap();
        wait_for_file(&done).await;
        assert_eq!(
            old_session
                .send(Payload::TaskResult(pikalot_protocol::TaskResult {
                    run_id: 999,
                    ..Default::default()
                }))
                .await,
            Err(SendError::Disconnected)
        );
        run_task(&mut peer, 103, "echo fresh".into()).await;
        let result = task_result(&mut peer).await;
        assert_eq!(result.run_id, 103);
        assert!(result.success, "{result:?}");
        assert_eq!(String::from_utf8(result.output).unwrap().trim(), "fresh");
        assert!(timeout(Duration::from_millis(150), peer.next())
            .await
            .is_err());
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn command_dispatch_rejects_disabled_and_uninstalling_requests() {
    timeout(Duration::from_secs(10), async {
        let (listener, mut config, _directory) = setup().await;
        config.disable_command_execute = true;
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut peer, _, session) = accept_control(&listener, &mut events).await;
        run_task(&mut peer, 201, "echo disabled".into()).await;
        let result = task_result(&mut peer).await;
        assert_eq!(result.run_id, 201);
        assert!(!result.success);
        assert_eq!(
            result.error_code,
            Some(TaskErrorCode::TaskErrorDisabled as i32)
        );
        assert!(result.output.is_empty());

        let mut settings = session.node_config();
        settings.disable_command_execute = false;
        assert!(set_config(&mut peer, 202, settings).await.success);
        session
            .send(Payload::UninstallResult(
                pikalot_protocol::UninstallResult {
                    request_id: 203,
                    status: UninstallStatus::Accepted as i32,
                    error: String::new(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(read(&mut peer).await, Payload::UninstallResult(_)));
        run_task(&mut peer, 204, "echo uninstalling".into()).await;
        let result = task_result(&mut peer).await;
        assert_eq!(result.run_id, 204);
        assert_eq!(
            result.error_code,
            Some(TaskErrorCode::TaskErrorFailed as i32)
        );
        assert_eq!(result.error.as_deref(), Some("节点正在卸载"));
        assert!(result.output.is_empty());
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}
