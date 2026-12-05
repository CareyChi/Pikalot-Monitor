use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

#[cfg(windows)]
#[test]
fn windows_supervisor_test_helper() {
    if let Some(stage) = std::env::var_os("PIKALOT_LIFECYCLE_STAGE") {
        if super::wait_for_windows_supervisor().is_ok() {
            let marker = std::path::PathBuf::from(stage).with_extension("applied");
            std::fs::write(marker, b"applied").unwrap();
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_supervisor_cleans_after_commit_and_cancel() {
    use std::io::{BufRead, BufReader};

    for commit in [true, false] {
        let stage = tempfile::Builder::new()
            .prefix("pikalot-lifecycle-test-")
            .tempdir()
            .unwrap();
        let marker = stage.path().with_extension("applied");
        std::fs::create_dir(stage.path().join("extracted")).unwrap();
        std::fs::write(stage.path().join("extracted/asset"), b"asset").unwrap();
        let args = [
            "--exact".into(),
            "lifecycle::tests::windows_supervisor_test_helper".into(),
        ];
        let mut supervisor = super::start_windows_supervisor("test", &stage, &args).unwrap();
        if commit {
            super::confirm_windows_supervisor(&mut supervisor).unwrap();
        } else {
            let mut output = BufReader::new(supervisor.stdout.take().unwrap());
            let mut confirmation = String::new();
            output.read_line(&mut confirmation).unwrap();
            assert_eq!(confirmation.trim_end(), "started");
            assert!(stage.path().join("pikalot-agent-test.exe").is_file());
            assert!(!marker.exists());
            drop(supervisor.stdin.take());
        }
        assert!(supervisor.wait().unwrap().success());
        let applied = marker.exists();
        if applied {
            std::fs::remove_file(marker).unwrap();
        }
        assert_eq!(applied, commit);
        assert!(!stage.path().exists());
    }
}

#[cfg(windows)]
#[test]
fn windows_supervisor_rejects_staging_outside_temp_root() {
    let parent = tempfile::tempdir().unwrap();
    let stage = tempfile::tempdir_in(parent.path()).unwrap();
    let error = super::start_windows_supervisor("test", &stage, &[]).unwrap_err();
    assert!(error.to_string().contains("暂存目录不在系统临时目录下"));
    assert!(stage.path().is_dir());
    assert!(!stage.path().join("pikalot-agent-test.exe").exists());
}

use futures_util::{SinkExt, StreamExt};
use pikalot_protocol::{
    envelope::Payload, Envelope, Uninstall, UninstallStatus, UpdateAgent, UpdateResult,
    UpdateStatus, Welcome,
};
use prost::Message as _;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::watch,
    time::timeout,
};
use tokio_tungstenite::{accept_async, tungstenite::Message};

use super::*;
use crate::{control::run_with_shutdown, Agent, Config};

const TEST_UUID: &str = "12345678-1234-4123-8123-123456789abc";

#[allow(dead_code)]
pub(crate) struct UpdateCall {
    pub(crate) version: String,
    new_bin: PathBuf,
    target_bin: PathBuf,
    result_file: PathBuf,
    pub(crate) staging_dir: PathBuf,
}

#[derive(Default)]
pub(crate) struct MockLauncher {
    pub(crate) updates: Mutex<Vec<UpdateCall>>,
    finished_updates: Arc<AtomicUsize>,
    uninstall_count: AtomicUsize,
    fail_uninstall: bool,
}

struct MockUpdateProcess {
    finished_updates: Arc<AtomicUsize>,
    sequence: usize,
}

impl UpdateProcess for MockUpdateProcess {
    fn has_exited(&mut self) -> Result<bool, AgentError> {
        Ok(self.finished_updates.load(Ordering::SeqCst) >= self.sequence)
    }
}

impl ProcessLauncher for MockLauncher {
    fn spawn_update_apply(
        &self,
        version: &str,
        new_bin: &Path,
        target_bin: &Path,
        result_file: &Path,
        staging_dir: &tempfile::TempDir,
    ) -> Result<Box<dyn UpdateProcess>, AgentError> {
        let mut updates = self.updates.lock().unwrap();
        updates.push(UpdateCall {
            version: version.to_owned(),
            new_bin: new_bin.to_path_buf(),
            target_bin: target_bin.to_path_buf(),
            result_file: result_file.to_path_buf(),
            staging_dir: staging_dir.path().to_path_buf(),
        });
        Ok(Box::new(MockUpdateProcess {
            finished_updates: self.finished_updates.clone(),
            sequence: updates.len(),
        }))
    }

    fn spawn_uninstall_apply(&self) -> Result<(), AgentError> {
        self.uninstall_count.fetch_add(1, Ordering::SeqCst);
        if self.fail_uninstall {
            return Err("模拟启动失败".into());
        }
        Ok(())
    }
}

struct MockService {
    running: bool,
    start_calls: usize,
    stop_calls: usize,
    fail_first_start: bool,
    exit_after_polls: Option<usize>,
    polls: usize,
}

impl MockService {
    fn new() -> Self {
        Self {
            running: true,
            start_calls: 0,
            stop_calls: 0,
            fail_first_start: false,
            exit_after_polls: None,
            polls: 0,
        }
    }
}

impl ServiceControl for MockService {
    fn stop(&mut self) -> Result<(), AgentError> {
        self.stop_calls += 1;
        self.running = false;
        Ok(())
    }

    fn start(&mut self) -> Result<(), AgentError> {
        self.start_calls += 1;
        if self.fail_first_start && self.start_calls == 1 {
            return Err("模拟服务启动报错".into());
        }
        self.running = true;
        Ok(())
    }

    fn is_running(&mut self) -> Result<bool, AgentError> {
        self.polls += 1;
        if let Some(limit) = self.exit_after_polls {
            if self.polls >= limit {
                self.running = false;
            }
        }
        Ok(self.running)
    }
}

async fn start_http_server(routes: HashMap<String, (u16, Vec<u8>)>) -> String {
    observed_http_server(routes).await.0
}

pub(crate) async fn observed_http_server(
    routes: HashMap<String, (u16, Vec<u8>)>,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = Arc::new(routes);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let routes = Arc::clone(&routes);
            let requests = observed.clone();
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let first_line = String::from_utf8_lossy(&req)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let path = first_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_owned();
                requests.lock().unwrap().push(path.clone());
                let (status, body) = routes
                    .get(&path)
                    .cloned()
                    .unwrap_or_else(|| (404, b"not found".to_vec()));
                let reason = if status == 200 { "OK" } else { "Not Found" };
                let header = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });
    (format!("http://{addr}"), requests)
}

#[cfg(windows)]
pub(crate) fn build_archive(binary_bytes: &[u8]) -> Vec<u8> {
    let cursor = io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(cursor);
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file(BIN_NAME, options).unwrap();
    writer.write_all(binary_bytes).unwrap();
    writer.finish().unwrap().into_inner()
}

#[cfg(target_os = "linux")]
pub(crate) fn build_archive(binary_bytes: &[u8]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_size(binary_bytes.len() as u64);
    header.set_mode(0o755);
    header.set_cksum();
    builder
        .append_data(&mut header, BIN_NAME, binary_bytes)
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap()
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_lower(&hasher.finalize())
}

async fn setup_ws(
    disable_force_update: bool,
    disable_remote_uninstall: bool,
) -> (TcpListener, Config, tempfile::TempDir) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent.toml");
    fs::write(
        &path,
        format!(
            "server = '{}'\nsecret = 'fixture-secret'\nuuid = '{TEST_UUID}'\ndisable_force_update = {disable_force_update}\ndisable_remote_uninstall = {disable_remote_uninstall}\ndisable_auto_update = true\n",
            listener.local_addr().unwrap()
        ),
    )
    .unwrap();
    let config = Config::load_at(&path, [], Err(env::VarError::NotPresent)).unwrap();
    (listener, config, dir)
}

async fn send_proto(
    peer: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    payload: Payload,
) {
    let bytes = Envelope {
        payload: Some(payload),
    }
    .encode_to_vec();
    peer.send(Message::Binary(bytes.into())).await.unwrap();
}

async fn recv_proto(
    peer: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
) -> Payload {
    loop {
        match peer.next().await.unwrap().unwrap() {
            Message::Binary(bytes) => {
                let payload = Envelope::decode(bytes.as_ref()).unwrap().payload.unwrap();
                match payload {
                    Payload::HostInfo(_) | Payload::Metrics(_) | Payload::PublicIp(_) => continue,
                    _ => return payload,
                }
            }
            Message::Ping(data) => {
                peer.send(Message::Pong(data)).await.unwrap();
            }
            other => panic!("意外的 WebSocket 帧：{other:?}"),
        }
    }
}

#[test]
fn version_line_matches_documented_format() {
    assert_eq!(version_line(), format!("pikalot-agent {AGENT_VERSION}"));
    assert!(!version_line().contains('\n'));
}

#[test]
fn release_url_encodes_plus_and_rejects_invalid_version() {
    assert_eq!(
        release_url(
            "https://example.com/repo",
            "0.2.0+abc1234",
            "pikalot-agent-windows-amd64.zip"
        )
        .unwrap(),
        "https://example.com/repo/releases/download/agent-v0.2.0%2Babc1234/pikalot-agent-windows-amd64.zip"
    );
    assert!(release_url("https://example.com/repo", "../evil", "a").is_err());
    assert!(release_url("https://example.com/repo", "1.0/2", "a").is_err());
    assert!(release_url("https://example.com/repo", "", "a").is_err());
}

#[test]
fn sha256sums_parser_handles_standard_and_binary_formats() {
    let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let upper = hash.to_ascii_uppercase();
    let text = format!(
        "{upper}  pikalot-agent-linux-amd64.tar.gz\n{hash} *pikalot-agent-windows-amd64.zip\n"
    );
    assert_eq!(
        parse_sha256sums(&text, "pikalot-agent-linux-amd64.tar.gz").as_deref(),
        Some(hash)
    );
    assert_eq!(
        parse_sha256sums(&text, "pikalot-agent-windows-amd64.zip").as_deref(),
        Some(hash)
    );
    assert_eq!(parse_sha256sums(&text, "missing.zip"), None);
}

#[tokio::test]
async fn download_verify_and_extract_succeeds_over_loopback() {
    let asset = asset_name().unwrap();
    let payload_bytes = b"fixture-new-agent-binary";
    let archive_bytes = build_archive(payload_bytes);
    let digest = sha256_hex(&archive_bytes);
    let sums = format!("{digest}  {asset}\n").into_bytes();

    let mut routes = HashMap::new();
    routes.insert(
        format!("/releases/download/agent-v1.2.3%2Bdev1/{CHECKSUMS_NAME}"),
        (200, sums),
    );
    routes.insert(
        format!("/releases/download/agent-v1.2.3%2Bdev1/{asset}"),
        (200, archive_bytes),
    );
    let base = start_http_server(routes).await;

    let prepared = download_and_prepare(&base, "1.2.3+dev1", asset, &[])
        .await
        .unwrap();
    assert_eq!(fs::read(&prepared.new_bin).unwrap(), payload_bytes);
}

#[tokio::test]
async fn sha256sums_missing_or_mismatch_rejects_without_replacing() {
    let asset = asset_name().unwrap();
    let archive_bytes = build_archive(b"fixture-binary");
    let wrong_hash = "f".repeat(64);

    let mut routes_missing = HashMap::new();
    routes_missing.insert(
        format!("/releases/download/agent-v2.0.0/{CHECKSUMS_NAME}"),
        (200, format!("{wrong_hash}  other-file.zip\n").into_bytes()),
    );
    routes_missing.insert(
        format!("/releases/download/agent-v2.0.0/{asset}"),
        (200, archive_bytes.clone()),
    );
    let base_missing = start_http_server(routes_missing).await;
    assert!(matches!(
        download_and_prepare(&base_missing, "2.0.0", asset, &[]).await,
        Err(PrepareError::Verify(_))
    ));

    let mut routes_mismatch = HashMap::new();
    routes_mismatch.insert(
        format!("/releases/download/agent-v2.0.1/{CHECKSUMS_NAME}"),
        (200, format!("{wrong_hash}  {asset}\n").into_bytes()),
    );
    routes_mismatch.insert(
        format!("/releases/download/agent-v2.0.1/{asset}"),
        (200, archive_bytes),
    );
    let base_mismatch = start_http_server(routes_mismatch).await;
    assert!(matches!(
        download_and_prepare(&base_mismatch, "2.0.1", asset, &[]).await,
        Err(PrepareError::Verify(_))
    ));
}

#[test]
fn apply_update_replaces_on_success_and_rolls_back_on_startup_failure() {
    let dir = tempfile::tempdir().unwrap();
    let target_bin = dir.path().join(BIN_NAME);
    let new_bin = dir.path().join("staged-new");
    let result_file = dir.path().join("update-result.toml");
    fs::write(&target_bin, b"old-version-binary").unwrap();
    fs::write(&new_bin, b"new-version-binary").unwrap();

    // 场景 1：新版本启动后 30 秒内退出 -> 回滚旧版本并写 rolled_back 结果文件。
    let mut service = MockService::new();
    service.exit_after_polls = Some(2);
    let opts = UpdateApplyOptions {
        version: "2.0.0".into(),
        new_bin: new_bin.clone(),
        target_bin: target_bin.clone(),
        result_file: result_file.clone(),
        staging_dir: None,
    };
    let outcome = apply_update(
        &opts,
        &mut service,
        Duration::from_millis(80),
        Duration::from_millis(15),
    )
    .unwrap();
    assert!(matches!(outcome, ApplyOutcome::RolledBack(_)));
    assert_eq!(fs::read(&target_bin).unwrap(), b"old-version-binary");
    assert!(service.running);
    assert_eq!(service.start_calls, 2);
    let recorded = read_update_result(&result_file).unwrap().unwrap();
    assert_eq!(recorded.version, "2.0.0");
    assert_eq!(recorded.status, UpdateStatus::RolledBack as i32);
    assert!(!recorded.error.is_empty());

    // 场景 2：start() 直接报错 -> 回滚旧版本。
    let mut failing_start = MockService::new();
    failing_start.fail_first_start = true;
    let outcome = apply_update(
        &opts,
        &mut failing_start,
        Duration::from_millis(40),
        Duration::from_millis(15),
    )
    .unwrap();
    assert!(
        matches!(outcome, ApplyOutcome::RolledBack(ref msg) if msg.contains("模拟服务启动报错"))
    );
    assert_eq!(fs::read(&target_bin).unwrap(), b"old-version-binary");
    assert!(failing_start.running);

    // 场景 3：正常启动并保持运行 -> 保留新版本，删除 .old，写 succeeded 结果文件。
    let mut healthy = MockService::new();
    let outcome = apply_update(
        &opts,
        &mut healthy,
        Duration::from_millis(40),
        Duration::from_millis(15),
    )
    .unwrap();
    assert_eq!(outcome, ApplyOutcome::Succeeded);
    assert_eq!(fs::read(&target_bin).unwrap(), b"new-version-binary");
    assert!(!backup_path(&target_bin).exists());
    let recorded = read_update_result(&result_file).unwrap().unwrap();
    assert_eq!(
        recorded,
        UpdateResult {
            version: "2.0.0".into(),
            status: UpdateStatus::Succeeded as i32,
            error: String::new(),
        }
    );
}

#[tokio::test]
async fn disabled_flags_reject_update_and_uninstall_and_keep_running() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, dir) = setup_ws(true, true).await;
        let launcher = Arc::new(MockLauncher::default());
        let lifecycle = Arc::new(LifecycleManager::for_test(
            "http://127.0.0.1:1".into(),
            "0.1.0".into(),
            dir.path().join(BIN_NAME),
            dir.path().join("update-result.toml"),
            launcher.clone(),
        ));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(
            config,
            Agent::with_lifecycle(lifecycle),
            shutdown_rx,
        ));

        let mut peer = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let Payload::Hello(hello) = recv_proto(&mut peer).await else {
            panic!("预期 Hello");
        };
        // 故意返回不一致的协议版本，验证基础通道仍处理升级与卸载禁用回报。
        send_proto(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: hello.protocol_version + 1,
                update_policy: None,
            }),
        )
        .await;

        send_proto(
            &mut peer,
            Payload::UpdateAgent(UpdateAgent {
                version: "9.9.9".into(),
            }),
        )
        .await;
        let Payload::UpdateResult(update_res) = recv_proto(&mut peer).await else {
            panic!("预期 UpdateResult");
        };
        assert_eq!(update_res.version, "9.9.9");
        assert_eq!(update_res.status, UpdateStatus::Disabled as i32);

        send_proto(&mut peer, Payload::Uninstall(Uninstall { request_id: 42 })).await;
        let Payload::UninstallResult(uninstall_res) = recv_proto(&mut peer).await else {
            panic!("预期 UninstallResult");
        };
        assert_eq!(uninstall_res.request_id, 42);
        assert_eq!(uninstall_res.status, UninstallStatus::Disabled as i32);
        assert_eq!(launcher.uninstall_count.load(Ordering::SeqCst), 0);
        assert!(launcher.updates.lock().unwrap().is_empty());

        let _ = shutdown_tx.send(true);
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn pending_update_result_reported_on_welcome_and_deleted() {
    timeout(Duration::from_secs(6), async {
        let (listener, config, dir) = setup_ws(false, false).await;
        let result_file = dir.path().join("update-result.toml");
        write_update_result(
            &result_file,
            &UpdateResultRecord {
                version: "1.5.0".into(),
                status: "rolled_back".into(),
                error: "新版本在 2 秒内退出".into(),
            },
        )
        .unwrap();

        let launcher = Arc::new(MockLauncher::default());
        let lifecycle = Arc::new(LifecycleManager::for_test(
            "http://127.0.0.1:1".into(),
            "1.0.0".into(),
            dir.path().join(BIN_NAME),
            result_file.clone(),
            launcher,
        ));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(
            config,
            Agent::with_lifecycle(lifecycle),
            shutdown_rx,
        ));

        let mut peer = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let Payload::Hello(hello) = recv_proto(&mut peer).await else {
            panic!("预期 Hello");
        };
        send_proto(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: hello.protocol_version + 1,
                update_policy: None,
            }),
        )
        .await;

        let Payload::UpdateResult(res) = recv_proto(&mut peer).await else {
            panic!("预期 UpdateResult");
        };
        assert_eq!(res.version, "1.5.0");
        assert_eq!(res.status, UpdateStatus::RolledBack as i32);
        assert_eq!(res.error, "新版本在 2 秒内退出");

        // 等待结果文件被删除。
        for _ in 0..20 {
            if !result_file.exists() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        assert!(!result_file.exists());

        let _ = shutdown_tx.send(true);
        agent.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn update_helper_exit_allows_another_update_and_uninstall() {
    let asset = asset_name().unwrap();
    let archive = build_archive(b"fixture-new-agent-binary");
    let digest = sha256_hex(&archive);
    let base = start_http_server(HashMap::from([
        (
            format!("/releases/download/agent-v2.0.0/{CHECKSUMS_NAME}"),
            (200, format!("{digest}  {asset}\n").into_bytes()),
        ),
        (
            format!("/releases/download/agent-v2.0.0/{asset}"),
            (200, archive),
        ),
    ]))
    .await;
    let (listener, config, dir) = setup_ws(false, false).await;
    let launcher = Arc::new(MockLauncher::default());
    let lifecycle = Arc::new(LifecycleManager::for_test(
        base,
        "1.0.0".into(),
        dir.path().join(BIN_NAME),
        dir.path().join("update-result.toml"),
        launcher.clone(),
    ));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let agent = tokio::spawn(run_with_shutdown(
        config,
        Agent::with_lifecycle(lifecycle.clone()),
        shutdown_rx,
    ));

    timeout(Duration::from_secs(6), async {
        let mut peer = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let Payload::Hello(hello) = recv_proto(&mut peer).await else {
            panic!("预期 Hello");
        };
        send_proto(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: hello.protocol_version + 1,
                update_policy: None,
            }),
        )
        .await;

        let request = UpdateAgent {
            version: "2.0.0".into(),
        };
        send_proto(&mut peer, Payload::UpdateAgent(request.clone())).await;
        while launcher.updates.lock().unwrap().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
        assert!(!lifecycle.is_idle());
        send_proto(&mut peer, Payload::UpdateAgent(request.clone())).await;
        send_proto(&mut peer, Payload::Uninstall(Uninstall { request_id: 1 })).await;
        let Payload::UninstallResult(blocked) = recv_proto(&mut peer).await else {
            panic!("预期 UninstallResult");
        };
        assert_eq!(blocked.status, UninstallStatus::Failed as i32);
        assert_eq!(launcher.updates.lock().unwrap().len(), 1);
        assert_eq!(launcher.uninstall_count.load(Ordering::SeqCst), 0);

        launcher.finished_updates.store(1, Ordering::SeqCst);
        send_proto(&mut peer, Payload::UpdateAgent(request)).await;
        while launcher.updates.lock().unwrap().len() < 2 {
            sleep(Duration::from_millis(10)).await;
        }

        launcher.finished_updates.store(2, Ordering::SeqCst);
        send_proto(&mut peer, Payload::Uninstall(Uninstall { request_id: 2 })).await;
        let Payload::UninstallResult(accepted) = recv_proto(&mut peer).await else {
            panic!("预期 UninstallResult");
        };
        assert_eq!(accepted.status, UninstallStatus::Accepted as i32);
        assert_eq!(launcher.uninstall_count.load(Ordering::SeqCst), 1);
        for update in launcher.updates.lock().unwrap().iter() {
            fs::remove_dir_all(&update.staging_dir).unwrap();
        }
    })
    .await
    .unwrap();

    let _ = shutdown_tx.send(true);
    agent.await.unwrap();
}

#[test]
fn update_unit_requires_explicit_finished_state() {
    for (load, active, expected) in [
        ("loaded", "inactive", Some(true)),
        ("loaded", "failed", Some(true)),
        ("not-found", "inactive", Some(true)),
        ("loaded", "active", Some(false)),
        ("loaded", "activating", Some(false)),
        ("loaded", "deactivating", Some(false)),
        ("not-found", "activating", None),
        ("loaded", "unknown", None),
    ] {
        let properties = format!("LoadState={load}\nActiveState={active}\n");
        assert_eq!(update_unit_has_exited(&properties), expected);
    }
    assert_eq!(update_unit_has_exited("ActiveState=inactive\n"), None);
}

#[tokio::test]
async fn uninstall_accepted_stops_reconnect_and_deduplicates_requests() {
    timeout(Duration::from_secs(8), async {
        let (listener, config, dir) = setup_ws(false, false).await;
        let launcher = Arc::new(MockLauncher::default());
        let lifecycle = Arc::new(LifecycleManager::for_test(
            "http://127.0.0.1:1".into(),
            "1.0.0".into(),
            dir.path().join(BIN_NAME),
            dir.path().join("update-result.toml"),
            launcher.clone(),
        ));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let agent = tokio::spawn(run_with_shutdown(
            config,
            Agent::with_lifecycle(lifecycle),
            shutdown_rx,
        ));

        let mut peer = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let Payload::Hello(hello) = recv_proto(&mut peer).await else {
            panic!("预期 Hello");
        };
        send_proto(
            &mut peer,
            Payload::Welcome(Welcome {
                protocol_version: hello.protocol_version + 1,
                update_policy: None,
            }),
        )
        .await;

        send_proto(&mut peer, Payload::Uninstall(Uninstall { request_id: 101 })).await;
        let Payload::UninstallResult(first) = recv_proto(&mut peer).await else {
            panic!("预期 UninstallResult");
        };
        assert_eq!(first.request_id, 101);
        assert_eq!(first.status, UninstallStatus::Accepted as i32);
        assert_eq!(launcher.uninstall_count.load(Ordering::SeqCst), 1);

        // 卸载进行中再次收到卸载指令：回报 accepted 且不启动第二个进程。
        send_proto(&mut peer, Payload::Uninstall(Uninstall { request_id: 102 })).await;
        let Payload::UninstallResult(second) = recv_proto(&mut peer).await else {
            panic!("预期 UninstallResult");
        };
        assert_eq!(second.request_id, 102);
        assert_eq!(second.status, UninstallStatus::Accepted as i32);
        assert_eq!(launcher.uninstall_count.load(Ordering::SeqCst), 1);

        // 主控关闭连接后，节点进程保持运行但不再重连（等待超过 1 秒首次重连间隔）。
        peer.close(None).await.unwrap();
        assert!(timeout(Duration::from_millis(1500), listener.accept())
            .await
            .is_err());
        assert!(!agent.is_finished());

        let _ = shutdown_tx.send(true);
        agent.await.unwrap();
    })
    .await
    .unwrap();
}
