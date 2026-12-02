use super::{
    account::AdminUser,
    http::{ok_data, ApiError, ApiJson, ErrorCode},
};
use axum::{response::Response, routing::get, Extension, Router};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path, time::Duration};

const ROOT: &str = "/opt/pikalot/master-update";
const REQUEST: &str = "/opt/pikalot/master-update/requests/update";
const AUTO: &str = "/opt/pikalot/master-update/requests/auto";
const STATUS: &str = "/opt/pikalot/master-update/status";

#[derive(Clone)]
pub(super) struct UpdateChannel(pub String);

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/settings/update",
            get(status).patch(set_auto).post(update),
        )
        .route("/api/v1/settings/update/check", get(check))
}

#[derive(Serialize)]
struct UpdateStatus {
    version: &'static str,
    channel: String,
    available: bool,
    automatic: bool,
    state: String,
}

fn supported() -> bool {
    cfg!(target_os = "linux")
        && Path::new(ROOT).join("manager.sh").is_file()
        && Path::new(ROOT).join("requests").is_dir()
}

fn state() -> String {
    if Path::new(REQUEST).exists() {
        "pending".into()
    } else {
        fs::read_to_string(STATUS)
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "idle".into())
    }
}

fn current(channel: UpdateChannel) -> UpdateStatus {
    UpdateStatus {
        version: crate::PANEL_VERSION,
        channel: channel.0,
        available: supported(),
        automatic: Path::new(AUTO).is_file(),
        state: state(),
    }
}

fn require_supported() -> Result<(), ApiError> {
    if supported() {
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

async fn status(_admin: AdminUser, Extension(channel): Extension<UpdateChannel>) -> Response {
    ok_data(current(channel))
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
    require_supported()?;
    if body.automatic {
        fs::write(AUTO, []).map_err(io_error)?;
    } else if let Err(error) = fs::remove_file(AUTO) {
        if error.kind() != io::ErrorKind::NotFound {
            return Err(io_error(error));
        }
    }
    Ok(ok_data(current(channel)))
}

async fn update(
    _admin: AdminUser,
    Extension(channel): Extension<UpdateChannel>,
) -> Result<Response, ApiError> {
    require_supported()?;
    if matches!(state().as_str(), "pending" | "running") {
        return Err(ApiError::new(ErrorCode::Conflict, "主控升级已在进行"));
    }
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(REQUEST)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                ApiError::new(ErrorCode::Conflict, "主控升级已在进行")
            } else {
                io_error(error)
            }
        })?;
    Ok(ok_data(current(channel)))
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
    let mut releases = Vec::new();
    for page in 1u32.. {
        let mut items = client
            .get("https://api.github.com/repos/CareyChi/Pikalot-Monitor/releases")
            .query(&[("per_page", 100), ("page", page)])
            .send()
            .await
            .map_err(upstream)?
            .error_for_status()
            .map_err(upstream)?
            .json::<Vec<Release>>()
            .await
            .map_err(upstream)?;
        let end = items.len() < 100;
        releases.append(&mut items);
        if end {
            break;
        }
    }
    let latest = latest_release(&releases, &channel.0);
    Ok(ok_data(serde_json::json!({
        "latest": latest,
        "update_available": latest.is_some_and(|version| newer(crate::PANEL_VERSION, version)),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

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
