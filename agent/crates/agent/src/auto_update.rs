use std::{sync::Arc, time::Duration};

use serde::Deserialize;
use tokio::{
    sync::watch,
    time::{sleep_until, timeout, Instant},
};

use crate::{
    lifecycle::{download_text, release_url, LifecycleManager, PrepareError},
    AgentError, Session,
};

pub(crate) const RELEASE_API: &str = "https://api.github.com/repos/CareyChi/Pikalot-Monitor";
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const PAGE_SIZE: usize = 100;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
}

fn parse_version(version: &str) -> Option<([u64; 3], bool)> {
    let (base, dev) = match version.split_once('+') {
        Some((base, commit))
            if !commit.is_empty() && commit.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            (base, true)
        }
        Some(_) => return None,
        None => (version, false),
    };
    let mut parts = base.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some((numbers, dev))
}

async fn fetch_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    resource: &str,
    limit: usize,
) -> Result<T, AgentError> {
    let text = download_text(client, url, resource, limit)
        .await
        .map_err(|error| match error {
            PrepareError::Download(message) | PrepareError::Verify(message) => message,
        })?;
    Ok(serde_json::from_str(&text)?)
}

async fn find_target(
    api_base: &str,
    download_base: &str,
    current: &str,
    channel: &str,
    mirrors: &[String],
) -> Result<Option<String>, AgentError> {
    let (current_base, current_dev) = parse_version(current).ok_or("当前程序版本号格式无效")?;
    let client = reqwest::Client::builder()
        .user_agent("Pikalot-Agent")
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .retry(reqwest::retry::never())
        .build()?;
    let prefixes = crate::github::prefixes_for(&client, api_base, mirrors).await;
    let dev = channel == "dev";
    let mut best = None;
    for page in 1.. {
        let client = &client;
        let releases: Vec<Release> = crate::github::try_prefixes(&prefixes, |prefix| async move {
            let url = format!("{prefix}{api_base}/releases?per_page={PAGE_SIZE}&page={page}");
            fetch_json(client, &url, "发布列表", 16 * 1024 * 1024).await
        })
        .await?;
        let last_page = releases.len() < PAGE_SIZE;
        for release in releases {
            if release.draft || release.prerelease != dev {
                continue;
            }
            let Some(version) = release.tag_name.strip_prefix("agent-v") else {
                continue;
            };
            let Some((base, version_dev)) = parse_version(version) else {
                continue;
            };
            if version_dev != dev {
                continue;
            }
            let published_at = if dev {
                let Some(time) = release.published_at.filter(|time| !time.is_empty()) else {
                    continue;
                };
                time
            } else {
                String::new()
            };
            let key = (base, published_at);
            if best.as_ref().is_none_or(|(previous, _)| &key > previous) {
                best = Some((key, version.to_owned()));
            }
        }
        if last_page {
            break;
        }
    }
    let Some(((base, _), version)) = best else {
        return Ok(None);
    };
    if base < current_base || (base == current_base && (!current_dev || version == current)) {
        return Ok(None);
    }

    let url = release_url(download_base, &version, "agent-manifest.json")?;
    let manifest: Manifest = crate::github::try_prefixes(&prefixes, |prefix| {
        let url = format!("{prefix}{url}");
        let client = &client;
        async move { fetch_json(client, &url, "agent-manifest.json", 1024 * 1024).await }
    })
    .await?;
    if manifest.version != version {
        return Err("节点端发布清单版本不一致".into());
    }
    Ok(Some(version))
}

fn period(minutes: u32) -> Duration {
    let minutes = if minutes == 0 {
        // UUID 的前 16 位均为随机位，取其中 11 位，拒绝区间外的样本。
        loop {
            let id = uuid::Uuid::new_v4();
            let bytes = id.as_bytes();
            let sample = u16::from_be_bytes([bytes[0], bytes[1]]) & 2047;
            if sample < 1440 {
                break 1440 + u32::from(sample);
            }
        }
    } else {
        minutes
    };
    Duration::from_secs(u64::from(minutes) * 60)
}

pub(crate) async fn run(
    mut sessions: watch::Receiver<Option<Session>>,
    lifecycle: Arc<LifecycleManager>,
    channel: String,
    minutes: u32,
) {
    // 首次建立会话后开始计时，断开和重连不重置周期。
    let mut session = match sessions.wait_for(Option::is_some).await {
        Ok(session) => session.clone(),
        Err(_) => return,
    };
    loop {
        let deadline = Instant::now() + period(minutes);
        if let Some(session) = session {
            tokio::select! {
                biased;
                changed = sessions.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                () = check(&lifecycle, &session, &channel) => {}
            }
        }

        tokio::select! {
            biased;
            () = sleep_until(deadline) => {}
            Err(_) = sessions.wait_for(|_| false) => return,
        }
        session = sessions.borrow_and_update().clone();
    }
}

async fn check(lifecycle: &Arc<LifecycleManager>, session: &Session, channel: &str) {
    if session.node_config().disable_auto_update || !lifecycle.is_idle() {
        return;
    }

    let policy = session.update_policy();
    let (channel, mirrors) = match &policy {
        Some(policy) => (policy.channel.as_str(), policy.github_mirrors.clone()),
        None => (channel, vec![crate::github::DEFAULT_MIRROR.into()]),
    };
    let target = timeout(
        CHECK_TIMEOUT.saturating_mul(mirrors.len().max(1) as u32),
        find_target(
            lifecycle.release_api(),
            lifecycle.download_base(),
            lifecycle.current_version(),
            channel,
            &mirrors,
        ),
    )
    .await;
    match target {
        Ok(Ok(Some(version))) => lifecycle.handle_auto_update(session, version),
        Ok(Ok(None)) => {}
        Ok(Err(error)) => tracing::warn!(%error, "检查节点端自动更新失败"),
        Err(_) => tracing::warn!("检查节点端自动更新超时"),
    }
}

#[cfg(test)]
#[path = "auto_update_tests.rs"]
mod tests;
