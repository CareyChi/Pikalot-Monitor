use super::{
    account::AdminUser,
    agent::AgentHub,
    http::{ok_data, ApiError, ApiJson, ErrorCode},
};
use axum::{
    response::Response,
    routing::{get, patch},
    Extension, Router,
};
use pikalot_core::{settings::update_channels, storage::Database};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path, process::Command, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time};

const ROOT: &str = "/opt/pikalot/master-update";
const REQUEST: &str = "/opt/pikalot/master-update/requests/update";
const AUTO_ON: &str = "/opt/pikalot/master-update/requests/auto-on";
const AUTO_OFF: &str = "/opt/pikalot/master-update/requests/auto-off";
const AUTO_ON_CLAIMED: &str = "/opt/pikalot/master-update/auto-on.claimed";
const AUTO_OFF_CLAIMED: &str = "/opt/pikalot/master-update/auto-off.claimed";
const AUTO_RESULT: &str = "/opt/pikalot/master-update/timer-result";
const STATUS: &str = "/opt/pikalot/master-update/status";
const UPDATE_PATH: &str = "pikalot-master-update.path";
const UPDATE_SERVICE: &str = "pikalot-master-update.service";
const UPDATE_TIMER: &str = "pikalot-master-update.timer";
const UNIT_DIR: &str = "/etc/systemd/system";
const OPENRC_UPDATE_SERVICE: &str = "pikalot-master-update";
const OPENRC_UNIT: &str = "/etc/init.d/pikalot-master-update";
static AUTO_CHANGE: Mutex<()> = Mutex::const_new(());

#[derive(Clone)]
pub(super) struct UpdateChannel(pub String, pub Arc<Database>);

fn storage_error(error: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    tracing::error!(%error, "读取或保存更新设置失败");
    ApiError::new(ErrorCode::Internal, "更新设置操作失败")
}

impl UpdateChannel {
    async fn read(&self) -> Result<update_channels::Channels, ApiError> {
        update_channels::load(&self.1, self.0.clone())
            .await
            .map_err(storage_error)
    }
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/settings/update",
            get(status).patch(set_auto).post(update),
        )
        .route("/api/v1/settings/update/check", get(check))
        .route("/api/v1/settings/update/channels", patch(set_channels))
}

#[derive(Serialize)]
struct UpdateStatus {
    version: &'static str,
    channel: String,
    default_agent_channel: String,
    default_agent_automatic: bool,
    github_mirrors: Vec<String>,
    available: bool,
    automatic: bool,
    automatic_state: &'static str,
    state: String,
}

async fn unit_has(unit: &'static str, properties: &'static [&str]) -> bool {
    if !cfg!(target_os = "linux") || !Path::new(UNIT_DIR).join(unit).is_file() {
        return false;
    }
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args([
                "2",
                "systemctl",
                "show",
                "--property=LoadState,ActiveState,UnitFileState",
                unit,
            ])
            .output()
            .is_ok_and(|output| {
                output.status.success()
                    && std::str::from_utf8(&output.stdout).is_ok_and(|values| {
                        properties
                            .iter()
                            .all(|property| values.lines().any(|line| line == *property))
                    })
            })
    })
    .await
    .unwrap_or(false)
}

fn uses_openrc() -> bool {
    cfg!(target_os = "linux")
        && !Path::new("/run/systemd/system").is_dir()
        && Path::new(OPENRC_UNIT).is_file()
}

async fn openrc_running() -> bool {
    tokio::task::spawn_blocking(|| {
        Command::new("timeout")
            .args(["2", "rc-service", OPENRC_UPDATE_SERVICE, "status"])
            .output()
            .is_ok_and(|output| output.status.success())
    })
    .await
    .unwrap_or(false)
}

async fn automatic_enabled() -> bool {
    if uses_openrc() {
        return Path::new(ROOT).join("automatic").is_file() && openrc_running().await;
    }
    unit_has(
        UPDATE_TIMER,
        &[
            "LoadState=loaded",
            "ActiveState=active",
            "UnitFileState=enabled",
        ],
    )
    .await
}

async fn update_running() -> bool {
    if uses_openrc() {
        return openrc_running().await;
    }
    unit_has(UPDATE_SERVICE, &["ActiveState=activating"]).await
}

fn automatic_marker() -> std::path::PathBuf {
    if uses_openrc() {
        Path::new(ROOT).join("automatic")
    } else {
        Path::new(UNIT_DIR).join(UPDATE_TIMER)
    }
}

async fn supported() -> bool {
    if !Path::new(ROOT).join("manager.sh").is_file()
        || !fs::read_to_string(Path::new(ROOT).join("run.sh"))
            .is_ok_and(|script| script.contains("# auto-request-protocol: claim-v1"))
        || !Path::new(ROOT).join("timer.sh").is_file()
        || !Path::new(ROOT).join("requests").is_dir()
    {
        return false;
    }
    if uses_openrc() {
        return Path::new(ROOT).join("worker.sh").is_file() && openrc_running().await;
    }
    let (path, service) = tokio::join!(
        unit_has(UPDATE_PATH, &["LoadState=loaded", "ActiveState=active"]),
        unit_has(UPDATE_SERVICE, &["LoadState=loaded"]),
    );
    path && service
}

async fn state() -> String {
    if Path::new(REQUEST).exists() {
        return "pending".into();
    }
    let state = fs::read_to_string(STATUS)
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| "idle".into());
    if state == "running" && !update_running().await {
        return fs::read_to_string(STATUS)
            .map(|s| match s.trim() {
                "running" => "failed".into(),
                latest => latest.to_owned(),
            })
            .unwrap_or_else(|_| "failed".into());
    }
    state
}

fn automatic_state() -> &'static str {
    if Path::new(AUTO_ON).exists() || Path::new(AUTO_OFF).exists() {
        "pending"
    } else if Path::new(AUTO_ON_CLAIMED).exists() || Path::new(AUTO_OFF_CLAIMED).exists() {
        "running"
    } else {
        match fs::read_to_string(AUTO_RESULT).as_deref().map(str::trim) {
            Ok("on" | "off") => "succeeded",
            Ok("failed") => "failed",
            _ => "idle",
        }
    }
}

async fn current(channel: UpdateChannel) -> Result<UpdateStatus, ApiError> {
    let channels = channel.read().await?;
    let automatic_state = automatic_state();
    let (available, automatic, state) = tokio::join!(supported(), automatic_enabled(), state(),);
    Ok(UpdateStatus {
        version: crate::PANEL_VERSION,
        channel: channels.master,
        default_agent_channel: channels.default_agent,
        default_agent_automatic: channels.default_agent_automatic,
        github_mirrors: channels.github_mirrors,
        available,
        automatic,
        automatic_state,
        state,
    })
}

async fn require_supported() -> Result<(), ApiError> {
    if supported().await {
        Ok(())
    } else {
        Err(ApiError::new(
            ErrorCode::Conflict,
            "主控升级服务未安装，请先使用管理脚本升级主控",
        ))
    }
}

fn io_error(error: io::Error) -> ApiError {
    tracing::error!(%error, "主控升级状态写入失败");
    ApiError::new(ErrorCode::Internal, "主控升级状态写入失败")
}

async fn status(
    _admin: AdminUser,
    Extension(channel): Extension<UpdateChannel>,
) -> Result<Response, ApiError> {
    Ok(ok_data(current(channel).await?))
}

#[derive(Deserialize)]
struct ChannelPatch {
    channel: Option<String>,
    default_agent_channel: Option<String>,
    default_agent_automatic: Option<bool>,
    github_mirrors: Option<Vec<String>>,
}

async fn set_channels(
    _admin: AdminUser,
    Extension(channel): Extension<UpdateChannel>,
    Extension(hub): Extension<AgentHub>,
    ApiJson(body): ApiJson<ChannelPatch>,
) -> Result<Response, ApiError> {
    let mut fields = std::collections::BTreeMap::new();
    for (name, value) in [
        ("channel", &body.channel),
        ("default_agent_channel", &body.default_agent_channel),
    ] {
        if value
            .as_deref()
            .is_some_and(|value| !update_channels::valid_channel(value))
        {
            fields.insert(name.into(), "invalid".into());
        }
    }
    let mirrors = body
        .github_mirrors
        .map(crate::github::normalize_mirrors)
        .transpose()
        .unwrap_or_else(|_| {
            fields.insert("github_mirrors".into(), "invalid".into());
            None
        });
    if !fields.is_empty() {
        return Err(ApiError::validation("请检查更新设置", fields));
    }
    let _change = AUTO_CHANGE.try_lock().map_err(|_| auto_busy())?;
    if body.channel.is_some()
        && (auto_pending()? || matches!(state().await.as_str(), "pending" | "running"))
    {
        return Err(auto_busy());
    }
    let notify = body.default_agent_channel.is_some()
        || mirrors.is_some()
        || body.default_agent_automatic.is_some();
    update_channels::save(
        &channel.1,
        body.channel,
        body.default_agent_channel,
        mirrors,
        body.default_agent_automatic,
    )
    .await
    .map_err(storage_error)?;
    if notify {
        hub.notify_update_policy();
    }
    Ok(ok_data(current(channel).await?))
}

#[derive(Deserialize)]
struct AutoUpdate {
    automatic: bool,
}

async fn set_auto(
    _admin: AdminUser,
    Extension(channel): Extension<UpdateChannel>,
    ApiJson(body): ApiJson<AutoUpdate>,
) -> Result<Response, ApiError> {
    let _change = AUTO_CHANGE.try_lock().map_err(|_| auto_busy())?;
    require_supported().await?;
    if auto_pending()? || matches!(state().await.as_str(), "pending" | "running") {
        return Err(auto_busy());
    }
    let (request, expected) = if body.automatic {
        (AUTO_ON, "on")
    } else {
        (AUTO_OFF, "off")
    };
    create_request(request, auto_busy)?;
    let mut queued = QueuedAutoRequest(Some(Path::new(request)));
    let completion = time::timeout(Duration::from_secs(10), async {
        while auto_pending()? {
            time::sleep(Duration::from_millis(100)).await;
        }
        Ok::<(), ApiError>(())
    })
    .await;
    match completion {
        Ok(result) => result?,
        Err(_) => {
            if queued.cancel()? {
                return Err(ApiError::new(
                    ErrorCode::UpstreamFailed,
                    "自动更新定时器设置超时",
                ));
            }
            if auto_pending()? {
                return Ok(ok_data(current(channel).await?));
            }
        }
    }
    let result = fs::read_to_string(AUTO_RESULT).map_err(io_error)?;
    if result.trim() == expected {
        let status = current(channel).await?;
        if status.available
            && status.automatic == body.automatic
            && (body.automatic || !request_pending(automatic_marker())?)
        {
            return Ok(ok_data(status));
        }
    }
    Err(ApiError::new(
        ErrorCode::UpstreamFailed,
        "自动更新定时器设置失败",
    ))
}

fn auto_busy() -> ApiError {
    ApiError::new(ErrorCode::Conflict, "主控升级或自动更新定时器设置正在进行")
}

fn request_pending(path: impl AsRef<Path>) -> Result<bool, ApiError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}

fn auto_pending() -> Result<bool, ApiError> {
    Ok(request_pending(AUTO_ON)?
        || request_pending(AUTO_OFF)?
        || request_pending(AUTO_ON_CLAIMED)?
        || request_pending(AUTO_OFF_CLAIMED)?)
}

fn cancel_queued(path: impl AsRef<Path>) -> Result<bool, ApiError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}

struct QueuedAutoRequest(Option<&'static Path>);

impl QueuedAutoRequest {
    fn cancel(&mut self) -> Result<bool, ApiError> {
        let Some(path) = self.0.take() else {
            return Ok(false);
        };
        cancel_queued(path)
    }
}

impl Drop for QueuedAutoRequest {
    fn drop(&mut self) {
        let _ = self.cancel();
    }
}

fn create_request(path: &str, conflict: fn() -> ApiError) -> Result<(), ApiError> {
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map(|_| ())
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                conflict()
            } else {
                io_error(error)
            }
        })
}

async fn update(
    _admin: AdminUser,
    Extension(channel): Extension<UpdateChannel>,
) -> Result<Response, ApiError> {
    require_supported().await?;
    let _change = AUTO_CHANGE.try_lock().map_err(|_| auto_busy())?;
    if auto_pending()? {
        return Err(auto_busy());
    }
    if matches!(state().await.as_str(), "pending" | "running") {
        return Err(ApiError::new(ErrorCode::Conflict, "主控升级已在进行"));
    }
    create_request(REQUEST, || {
        ApiError::new(ErrorCode::Conflict, "主控升级已在进行")
    })?;
    Ok(ok_data(current(channel).await?))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    prerelease: bool,
    draft: bool,
    published_at: Option<String>,
}

fn version_parts(version: &str) -> Option<([u64; 3], bool)> {
    let (base, dev) = match version.split_once('+') {
        Some((base, hash)) if !hash.is_empty() && hash.bytes().all(|c| c.is_ascii_hexdigit()) => {
            (base, true)
        }
        Some(_) => return None,
        None => (version, false),
    };
    let parts: Vec<u64> = base
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    Some((parts.try_into().ok()?, dev))
}

fn latest_release<'a>(releases: &'a [Release], channel: &str) -> Option<&'a str> {
    releases
        .iter()
        .filter_map(|release| {
            let version = release.tag_name.strip_prefix("master-v")?;
            let (parts, dev) = version_parts(version)?;
            let published = release.published_at.as_deref()?;
            (!release.draft && release.prerelease == dev && dev == (channel == "dev"))
                .then_some((parts, published, version))
        })
        .max()
        .map(|(_, _, version)| version)
}

fn newer(current: &str, latest: &str) -> bool {
    match (version_parts(current), version_parts(latest)) {
        (Some((old, dev)), Some((new, _))) => new > old || (dev && new == old && current != latest),
        _ => false,
    }
}

async fn check(
    _admin: AdminUser,
    Extension(channel): Extension<UpdateChannel>,
) -> Result<Response, ApiError> {
    let upstream = |error: reqwest::Error| {
        tracing::warn!(%error, "获取主控发布版本失败");
        ApiError::new(ErrorCode::UpstreamFailed, "获取主控发布版本失败")
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("Pikalot-Monitor")
        .build()
        .map_err(upstream)?;
    let api = "https://api.github.com/repos/CareyChi/Pikalot-Monitor/releases";
    let channels = channel.read().await?;
    let prefixes = crate::github::prefixes_for(&client, api, &channels.github_mirrors).await;
    let mut releases = Vec::new();
    for page in 1u32.. {
        let client = &client;
        let mut items = crate::github::try_prefixes(&prefixes, |prefix| async move {
            client
                .get(format!("{prefix}{api}?per_page=100&page={page}"))
                .send()
                .await?
                .error_for_status()?
                .json::<Vec<Release>>()
                .await
        })
        .await
        .map_err(upstream)?;
        let end = items.len() < 100;
        releases.append(&mut items);
        if end {
            break;
        }
    }
    let latest = latest_release(&releases, &channels.master);
    Ok(ok_data(serde_json::json!({
        "latest": latest,
        "update_available": latest.is_some_and(|version| newer(crate::PANEL_VERSION, version)),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_only_cancels_unclaimed_request() {
        let dir = tempfile::tempdir().unwrap();
        let queued = dir.path().join("auto-on");
        let claimed = dir.path().join("auto-on.claimed");
        fs::write(&queued, []).unwrap();
        assert!(matches!(cancel_queued(&queued), Ok(true)));
        assert!(!queued.exists());
        fs::write(&queued, []).unwrap();
        fs::rename(&queued, &claimed).unwrap();
        assert!(matches!(cancel_queued(&queued), Ok(false)));
        assert!(claimed.exists());
    }

    #[test]
    fn selects_master_release_by_channel_and_publication_time() {
        let release = |tag: &str, prerelease, date: &str| Release {
            tag_name: tag.into(),
            prerelease,
            draft: false,
            published_at: Some(date.into()),
        };
        let releases = [
            release("agent-v9.0.0", false, "2026-01-01"),
            release("master-v0.9.0", false, "2026-03-01"),
            release("master-v0.10.0", false, "2026-01-01"),
            release("master-v0.11.0+abc", true, "2026-01-01"),
            release("master-v0.11.0+def", true, "2026-02-01"),
        ];
        assert_eq!(latest_release(&releases, "stable"), Some("0.10.0"));
        assert_eq!(latest_release(&releases, "dev"), Some("0.11.0+def"));
        assert!(newer("0.11.0+abc", "0.11.0+def"));
        assert!(!newer("0.11.0", "0.11.0+def"));
        assert!(!newer("0.11.0+abc", "0.10.0+def"));
    }
}
