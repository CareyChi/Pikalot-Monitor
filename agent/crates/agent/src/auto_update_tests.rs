use std::{collections::HashMap, sync::Mutex};

use pikalot_protocol::{NodeConfig, Uninstall, UpdateAgent};
use serde_json::{json, Value};
use tokio::{task::yield_now, time::advance};

use super::*;
use crate::lifecycle::{
    asset_name,
    tests::{build_archive, observed_http_server, sha256_hex, MockLauncher},
};

const FIRST: &str = "/releases?per_page=100&page=1";

fn release(tag: &str, prerelease: bool, draft: bool, published: &str) -> Value {
    json!({
        "tag_name": tag,
        "prerelease": prerelease,
        "draft": draft,
        "published_at": published,
    })
}

fn manifest_path(version: &str) -> String {
    format!(
        "/releases/download/agent-v{}/agent-manifest.json",
        version.replace('+', "%2B")
    )
}

#[tokio::test]
async fn selects_newer_versions_by_channel() {
    for (current, channel, target, expected) in [
        ("2.1.0+a", "stable", "2.1.0", true),
        ("2.2.0+a", "stable", "2.1.0", false),
        ("2.0.0", "dev", "2.1.0+Ab123456789", true),
        ("2.1.0", "dev", "2.1.0+b", false),
        ("2.1.0+a", "dev", "2.1.0+b", true),
        ("2.2.0+a", "dev", "2.1.0+b", false),
        ("2.1.0+b", "dev", "2.1.0+b", false),
    ] {
        let dev = channel == "dev";
        let mut releases = vec![
            release("master-v99.0.0", dev, false, "2026-01-01T00:00:00Z"),
            release("agent-v99.0.0", dev, true, "2026-01-01T00:00:00Z"),
            release("agent-v2.0.0", false, false, "2026-01-01T00:00:00Z"),
        ];
        if dev {
            releases.extend([
                release("agent-v2.1.0+a", true, false, "2026-01-01T00:00:00Z"),
                release("agent-v2.0.0+b", true, false, "2026-02-01T00:00:00Z"),
                release("agent-v99.0.0+f", true, true, "2026-02-01T00:00:00Z"),
                release("master-v99.0.0+f", true, false, "2026-02-01T00:00:00Z"),
            ]);
        }
        releases.resize(100, release("other", false, false, ""));
        let path = manifest_path(target);
        let (base, requests) = observed_http_server(HashMap::from([
            (FIRST.into(), (200, serde_json::to_vec(&releases).unwrap())),
            (
                "/releases?per_page=100&page=2".into(),
                (
                    200,
                    serde_json::to_vec(&[release(
                        &format!("agent-v{target}"),
                        dev,
                        false,
                        "2026-01-02T00:00:00Z",
                    )])
                    .unwrap(),
                ),
            ),
            (
                path.clone(),
                (
                    200,
                    json!({"version": target, "protocol_version": 1})
                        .to_string()
                        .into_bytes(),
                ),
            ),
        ]))
        .await;
        assert_eq!(
            find_target(&base, &base, current, channel, 1)
                .await
                .unwrap(),
            expected.then(|| target.to_owned()),
            "{current} -> {target}"
        );
        assert_eq!(requests.lock().unwrap().contains(&path), expected);
        assert_eq!(requests.lock().unwrap().len(), if expected { 3 } else { 2 });
        if expected {
            assert_eq!(
                find_target(&base, &base, current, channel, 2)
                    .await
                    .unwrap(),
                None
            );
        }
    }
}

struct Fixture {
    lifecycle: Arc<LifecycleManager>,
    launcher: Arc<MockLauncher>,
    requests: Arc<Mutex<Vec<String>>>,
    settings: watch::Sender<NodeConfig>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    async fn new(list_status: u16, protocol: u32) -> Self {
        let version = "2.1.0";
        let asset = asset_name().unwrap();
        let archive = build_archive(b"fixture");
        let sums = format!("{}  {asset}\n", sha256_hex(&archive));
        let (base, requests) = observed_http_server(HashMap::from([
            (
                FIRST.into(),
                (
                    list_status,
                    serde_json::to_vec(&[release("agent-v2.1.0", false, false, "")]).unwrap(),
                ),
            ),
            (
                manifest_path(version),
                (
                    200,
                    json!({"version": version, "protocol_version": protocol})
                        .to_string()
                        .into_bytes(),
                ),
            ),
            (
                format!("/releases/download/agent-v{version}/SHA256SUMS"),
                (200, sums.into_bytes()),
            ),
            (
                format!("/releases/download/agent-v{version}/{asset}"),
                (200, archive),
            ),
        ]))
        .await;
        let launcher = Arc::new(MockLauncher::default());
        let dir = tempfile::tempdir().unwrap();
        Self {
            lifecycle: Arc::new(LifecycleManager::for_test(
                base,
                "2.1.0+a".into(),
                dir.path().join("agent"),
                dir.path().join("update-result.toml"),
                launcher.clone(),
            )),
            launcher,
            requests,
            settings: watch::Sender::new(NodeConfig {
                disable_force_update: true,
                ..NodeConfig::default()
            }),
            _dir: dir,
        }
    }

    fn session(&self, compatible: bool) -> Session {
        Session::for_auto_update_test(compatible, self.settings.clone())
    }

    fn start(&self) -> watch::Sender<Option<Session>> {
        let (writer, reader) = watch::channel(None);
        tokio::spawn(run(reader, self.lifecycle.clone(), "stable".into(), 1));
        writer
    }

    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

async fn wait_until(mut ready: impl FnMut() -> bool) {
    // 回环 I/O 等待时保持任务可运行，防止暂停的时钟自动前进。
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(std::time::Instant::now() < deadline, "等待回环请求超时");
        yield_now().await;
    }
}

async fn tick() {
    advance(period(1)).await;
    yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn checks_on_first_compatible_connection_and_keeps_period_across_reconnects() {
    let fixture = Fixture::new(200, 2).await;
    let connections = fixture.start();

    connections.send_replace(Some(fixture.session(false)));
    tick().await;
    assert_eq!(fixture.request_count(), 0);

    connections.send_replace(Some(fixture.session(true)));
    wait_until(|| fixture.request_count() == 2).await;
    connections.send_replace(None);
    tick().await;
    assert_eq!(fixture.request_count(), 2);

    connections.send_replace(Some(fixture.session(false)));
    tick().await;
    assert_eq!(fixture.request_count(), 2);

    connections.send_replace(Some(fixture.session(true)));
    yield_now().await;
    assert_eq!(fixture.request_count(), 2);
    tick().await;
    wait_until(|| fixture.request_count() >= 4).await;
    assert_eq!(fixture.request_count(), 4);
    assert!(fixture.launcher.updates.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn reads_live_auto_update_flag_and_waits_for_next_period_after_failure() {
    let fixture = Fixture::new(500, 1).await;
    fixture
        .settings
        .send_modify(|config| config.disable_auto_update = true);
    let connections = fixture.start();
    connections.send_replace(Some(fixture.session(true)));
    yield_now().await;
    assert_eq!(fixture.request_count(), 0);

    fixture
        .settings
        .send_modify(|config| config.disable_auto_update = false);
    tick().await;
    wait_until(|| fixture.request_count() == 1).await;

    advance(Duration::from_secs(59)).await;
    assert_eq!(fixture.request_count(), 1);
    advance(Duration::from_secs(1)).await;
    wait_until(|| fixture.request_count() == 2).await;

    fixture
        .settings
        .send_modify(|config| config.disable_auto_update = true);
    tick().await;
    assert_eq!(fixture.request_count(), 2);
}

#[tokio::test(start_paused = true)]
async fn downloads_and_verifies_then_skips_while_updating_or_uninstalling() {
    let auto = Fixture::new(200, 1).await;
    let connections = auto.start();
    connections.send_replace(Some(auto.session(true)));
    wait_until(|| !auto.launcher.updates.lock().unwrap().is_empty()).await;
    {
        let updates = auto.launcher.updates.lock().unwrap();
        assert_eq!(updates[0].version, "2.1.0");
        std::fs::remove_dir_all(&updates[0].staging_dir).unwrap();
    }
    tick().await;
    assert_eq!(auto.request_count(), 4);

    let manual = Fixture::new(200, 1).await;
    manual.lifecycle.handle_update(
        manual.session(true),
        false,
        UpdateAgent {
            version: "2.1.0".into(),
        },
    );
    let connections = manual.start();
    connections.send_replace(Some(manual.session(true)));
    wait_until(|| !manual.launcher.updates.lock().unwrap().is_empty()).await;
    {
        let updates = manual.launcher.updates.lock().unwrap();
        assert_eq!(updates.len(), 1);
        std::fs::remove_dir_all(&updates[0].staging_dir).unwrap();
    }
    assert_eq!(manual.request_count(), 2);

    let uninstall = Fixture::new(200, 1).await;
    uninstall.lifecycle.handle_uninstall(
        uninstall.session(true),
        false,
        Uninstall { request_id: 1 },
    );
    let connections = uninstall.start();
    connections.send_replace(Some(uninstall.session(true)));
    yield_now().await;
    tick().await;
    assert_eq!(uninstall.request_count(), 0);
    assert!(uninstall.launcher.updates.lock().unwrap().is_empty());
}

#[test]
fn random_period_is_in_documented_range() {
    assert_eq!(period(7), Duration::from_secs(420));
    for _ in 0..256 {
        let seconds = period(0).as_secs();
        assert_eq!(seconds % 60, 0);
        assert!((1440..=2879).contains(&(seconds / 60)));
    }
}
