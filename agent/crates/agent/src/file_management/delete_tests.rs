use super::*;

async fn delete(peer: &mut Peer, path: &std::path::Path) -> serde_json::Value {
    send_file_request(peer, "delete", path, None).await;
    serde_json::from_str(&file_text(peer).await).unwrap()
}

#[tokio::test]
async fn file_delete_removes_single_items_and_recovers_after_errors() {
    timeout(Duration::from_secs(10), async {
        let (listener, config, directory) = setup().await;
        let file = directory.path().join("delete.bin");
        let empty = directory.path().join("empty");
        let occupied = directory.path().join("occupied");
        let child = occupied.join("child.bin");
        fs::write(&file, b"fixture").unwrap();
        fs::create_dir(&empty).unwrap();
        fs::create_dir(&occupied).unwrap();
        fs::write(&child, b"retained").unwrap();
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, _) = accept_control(&listener, &mut events).await;
        open_file_stream(&mut control, "delete-items").await;
        let mut peer = accept(&listener).await;

        assert_eq!(
            delete(&mut peer, &file).await,
            serde_json::json!({"type":"done"})
        );
        assert!(!file.exists());
        assert_eq!(
            delete(&mut peer, &empty).await,
            serde_json::json!({"type":"done"})
        );
        assert!(!empty.exists());
        for path in [&occupied, &directory.path().join("missing")] {
            let error = delete(&mut peer, path).await;
            assert_eq!(error["type"], "error");
            assert!(!error["detail"].as_str().unwrap().is_empty());
        }
        assert_eq!(fs::read(&child).unwrap(), b"retained");
        assert_eq!(
            delete(&mut peer, &child).await,
            serde_json::json!({"type":"done"})
        );
        assert_eq!(
            delete(&mut peer, &occupied).await,
            serde_json::json!({"type":"done"})
        );
        assert!(!occupied.exists());
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn file_delete_removes_links_without_touching_their_targets() {
    timeout(Duration::from_secs(10), async {
        let (listener, config, directory) = setup().await;
        let file = directory.path().join("target.bin");
        let target_dir = directory.path().join("target-dir");
        let protected = target_dir.join("protected.bin");
        fs::write(&file, b"file-target").unwrap();
        fs::create_dir(&target_dir).unwrap();
        fs::write(&protected, b"directory-target").unwrap();
        let links = [
            directory.path().join("file-link"),
            directory.path().join("dir-link"),
            directory.path().join("missing-file-link"),
            directory.path().join("missing-dir-link"),
        ];
        #[cfg(windows)]
        {
            use std::os::windows::fs::{symlink_dir, symlink_file};
            symlink_file(&file, &links[0]).unwrap();
            symlink_dir(&target_dir, &links[1]).unwrap();
            symlink_file(directory.path().join("missing-file"), &links[2]).unwrap();
            symlink_dir(directory.path().join("missing-dir"), &links[3]).unwrap();
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::symlink;
            symlink(&file, &links[0]).unwrap();
            symlink(&target_dir, &links[1]).unwrap();
            symlink(directory.path().join("missing-file"), &links[2]).unwrap();
            symlink(directory.path().join("missing-dir"), &links[3]).unwrap();
        }
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, _) = accept_control(&listener, &mut events).await;
        open_file_stream(&mut control, "delete-links").await;
        let mut peer = accept(&listener).await;
        for link in links {
            assert_eq!(
                delete(&mut peer, &link).await,
                serde_json::json!({"type":"done"})
            );
            assert_eq!(
                fs::symlink_metadata(link).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
        }
        assert_eq!(fs::read(file).unwrap(), b"file-target");
        assert_eq!(fs::read(protected).unwrap(), b"directory-target");
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn file_delete_channel_is_unavailable_when_command_execution_is_disabled() {
    timeout(Duration::from_secs(5), async {
        let (listener, mut config, directory) = setup().await;
        config.disable_command_execute = true;
        let file = directory.path().join("retained.bin");
        fs::write(&file, b"retained").unwrap();
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, _) = accept_control(&listener, &mut events).await;
        open_file_stream(&mut control, "delete-disabled").await;
        let Payload::StreamError(error) = read(&mut control).await else {
            panic!("预期 StreamError");
        };
        assert_eq!(error.token, "delete-disabled");
        assert_eq!(error.code, StreamErrorCode::StreamErrorDisabled as i32);
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());
        assert_eq!(fs::read(file).unwrap(), b"retained");
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn file_delete_removes_directory_junction_without_touching_target() {
    timeout(Duration::from_secs(10), async {
        let (listener, config, directory) = setup().await;
        let target = directory.path().join("junction-target");
        let protected = target.join("protected.bin");
        let junction = directory.path().join("junction");
        fs::create_dir(&target).unwrap();
        fs::write(&protected, b"retained").unwrap();
        let created = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .output()
            .unwrap();
        assert!(
            created.status.success(),
            "{}",
            String::from_utf8_lossy(&created.stderr)
        );
        let (tx, mut events) = mpsc::unbounded_channel();
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(config, Handler(tx), shutdown));
        let (mut control, _, _) = accept_control(&listener, &mut events).await;
        open_file_stream(&mut control, "delete-junction").await;
        let mut peer = accept(&listener).await;
        assert_eq!(
            delete(&mut peer, &junction).await,
            serde_json::json!({"type":"done"})
        );
        assert_eq!(
            fs::symlink_metadata(junction).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        assert_eq!(fs::read(protected).unwrap(), b"retained");
        stop.send(true).unwrap();
        agent.await.unwrap();
    })
    .await
    .unwrap();
}
