use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    agent::{AgentHub, FlushReason, MetricsSample, MetricsSink},
    http::{ok_data, ApiError, ErrorCode},
};
use axum::{
    extract::{rejection::QueryRejection, Path, Query},
    response::Response,
    routing::get,
    Extension, Router,
};
use pikalot_core::{
    history::{self, Record, Store},
    snapshot,
    storage::{Database, Result},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Pending {
    samples: HashMap<i64, MetricsSample>,
    removed: HashSet<i64>,
}

struct Inner {
    store: Arc<Store>,
    pending: Mutex<Pending>,
    changed: Notify,
}

#[derive(Clone, Default)]
pub(super) struct ResourceHistory {
    inner: Option<Arc<Inner>>,
}

impl ResourceHistory {
    pub(super) fn open(path: Option<PathBuf>) -> Result<Self> {
        Ok(Self {
            inner: path
                .map(|path| {
                    Ok::<_, Box<dyn std::error::Error + Send + Sync>>(Arc::new(Inner {
                        store: Arc::new(Store::open(path)?),
                        pending: Mutex::default(),
                        changed: Notify::new(),
                    }))
                })
                .transpose()?,
        })
    }

    pub(super) fn storage(&self) -> Option<Arc<Store>> {
        self.inner.as_ref().map(|inner| inner.store.clone())
    }

    pub(super) fn sink(&self) -> Option<Arc<dyn MetricsSink>> {
        self.inner
            .as_ref()
            .map(|inner| inner.clone() as Arc<dyn MetricsSink>)
    }

    pub(super) async fn run(self, hub: AgentHub, stop: CancellationToken) {
        let Some(inner) = &self.inner else {
            return;
        };
        let mut interval = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(30),
            Duration::from_secs(30),
        );
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = inner.changed.notified() => {}
                _ = interval.tick() => {
                    self.cleanup_removed(&stop).await;
                    if let Err(error) = self.flush(&hub, hub.now_ms()).await {
                        tracing::warn!(%error, "写入资源历史失败");
                    }
                }
            }
            self.cleanup_removed(&stop).await;
        }
    }

    async fn flush(&self, hub: &AgentHub, now_ms: i64) -> Result<()> {
        let Some(inner) = &self.inner else {
            return Ok(());
        };
        let samples = std::mem::take(&mut inner.pending.lock().unwrap().samples);
        let samples: Vec<_> = samples
            .into_values()
            .filter(|sample| {
                hub.node_state(sample.node_id)
                    .is_some_and(|state| state.is_public_online(now_ms))
            })
            .collect();
        if samples.is_empty() {
            return Ok(());
        }
        let records = samples
            .iter()
            .map(|sample| record(sample, now_ms))
            .collect();
        if let Err(error) = inner.store.write(records).await {
            let mut pending = inner.pending.lock().unwrap();
            for sample in samples {
                if !pending.removed.contains(&sample.node_id) {
                    pending.samples.entry(sample.node_id).or_insert(sample);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    async fn cleanup_removed(&self, stop: &CancellationToken) {
        let Some(inner) = &self.inner else {
            return;
        };
        let removed = std::mem::take(&mut inner.pending.lock().unwrap().removed);
        for id in removed {
            if let Err(error) = inner.store.delete_node(id, || stop.is_cancelled()).await {
                inner.pending.lock().unwrap().removed.insert(id);
                tracing::warn!(node_id = id, %error, "清理已删除节点资源历史失败");
            }
        }
    }

    pub(super) async fn close(self) -> Result<()> {
        if let Some(inner) = self.inner {
            let inner = Arc::try_unwrap(inner).map_err(|_| "资源历史仍被后台任务持有")?;
            let store = Arc::try_unwrap(inner.store).map_err(|_| "资源历史库仍被后台任务持有")?;
            store.close().await?;
        }
        Ok(())
    }
}

fn record(sample: &MetricsSample, now_ms: i64) -> Record {
    let m = &sample.metrics;
    Record {
        node_id: sample.node_id,
        ts: now_ms / 30_000 * 30_000,
        cpu: Some(m.cpu),
        mem_used: i64::try_from(m.mem_used).ok(),
        swap_used: i64::try_from(m.swap_used).ok(),
        disk_used: i64::try_from(m.disk_used).ok(),
        process_count: m.process_count.and_then(|value| value.try_into().ok()),
        net_up_speed: Some(m.net_up_speed),
        net_down_speed: Some(m.net_down_speed),
        tcp_count: m.tcp_count.and_then(|value| value.try_into().ok()),
        udp_count: m.udp_count.and_then(|value| value.try_into().ok()),
    }
}

impl MetricsSink for Inner {
    fn on_metrics(&self, sample: &MetricsSample) {
        self.pending
            .lock()
            .unwrap()
            .samples
            .insert(sample.node_id, sample.clone());
    }

    fn flush_in_tx(
        &self,
        _tx: &pikalot_core::storage::Transaction<'_>,
        _now: i64,
        _reason: FlushReason,
    ) -> Result<()> {
        Ok(())
    }

    fn on_flush_committed(&self, _now: i64, _reason: FlushReason) {}

    fn on_node_removed(&self, id: i64) {
        let mut pending = self.pending.lock().unwrap();
        pending.samples.remove(&id);
        pending.removed.insert(id);
        drop(pending);
        self.changed.notify_one();
    }
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/data/v1/node/{id}/metrics-1d.json", get(read_public_day))
        .route(
            "/api/v1/nodes/{id}/metrics",
            get(read).layer(Extension(TokenAccess(&["pikalot:server:read"]))),
        )
}

async fn read_public_day(
    Extension(context): Extension<AuthContext>,
    Extension(history): Extension<ResourceHistory>,
    Path(id): Path<String>,
) -> std::result::Result<Response, ApiError> {
    let not_found = || ApiError::new(ErrorCode::NotFound, "节点不存在或资源历史未启用");
    let inner = history.inner.as_ref().ok_or_else(not_found)?;
    let id = id
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(not_found)?;
    if !snapshot::is_public_node(context.database(), id)
        .await
        .map_err(internal)?
    {
        return Err(not_found());
    }
    let payload = inner
        .store
        .query_public_day(id, context.now_ms())
        .await
        .map_err(internal)?;
    let mut response = ok_data(payload);
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("public, max-age=0, s-maxage=300"),
    );
    Ok(response)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    range: Option<String>,
}

async fn read(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(history): Extension<ResourceHistory>,
    Path(id): Path<String>,
    query: std::result::Result<Query<HistoryQuery>, QueryRejection>,
) -> std::result::Result<Response, ApiError> {
    let not_found = || ApiError::new(ErrorCode::NotFound, "节点不存在或资源历史未启用");
    let inner = history.inner.as_ref().ok_or_else(not_found)?;
    let id = id
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(not_found)?;
    if !auth.node_access().allows(id)
        || !snapshot::auth_node_exists(context.database(), id)
            .await
            .map_err(internal)?
    {
        return Err(not_found());
    }
    let invalid = || {
        ApiError::validation(
            "历史范围非法",
            BTreeMap::from([("range".into(), "invalid".into())]),
        )
    };
    let Query(query) = query.map_err(|_| invalid())?;
    let range =
        history::Range::parse(query.range.as_deref().unwrap_or("1d")).ok_or_else(invalid)?;
    let payload = inner
        .store
        .query(id, range, context.now_ms())
        .await
        .map_err(internal)?;
    Ok(ok_data(payload))
}

fn internal(error: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    tracing::error!(%error, "资源历史读取失败");
    ApiError::new(ErrorCode::Internal, "资源历史读取失败")
}

pub(super) async fn cleanup(
    store: Option<&Store>,
    main: &Database,
    now: i64,
    stop: &CancellationToken,
) -> Result<()> {
    if let Some(store) = store {
        store.cleanup(main, now, || stop.is_cancelled()).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
