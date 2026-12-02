use super::{is_open, load_settings, NetcardService, SettingsError, StoredGroup};
use crate::service::{
    account::{AdminUser, AuthUser},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    snapshot::{respond_encoded, EncodedBody},
};
use axum::{
    http::{HeaderMap, HeaderValue},
    response::Response,
    routing::get,
    Extension, Router,
};
use pikalot_core::storage::Result as StorageResult;
use pikalot_ext_netcard::{normalize_groups, Group, Settings, Summary};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};

#[cfg(test)]
mod tests;

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/ext/netcard/settings",
            get(read_settings).put(write_settings),
        )
        .route("/data/v1/ext/netcard.json", get(public_summary))
        .route("/api/v1/ext/netcard/summary", get(auth_summary))
}

#[derive(Deserialize, Serialize)]
struct SettingsBody {
    #[serde(default = "default_auto_by_operator")]
    auto_by_operator: bool,
    groups: Vec<StoredGroup>,
    window_start: String,
    window_hours: serde_json::Number,
    reference_service_id: Option<i64>,
}

fn default_auto_by_operator() -> bool {
    true
}

impl From<Settings> for SettingsBody {
    fn from(settings: Settings) -> Self {
        Self {
            auto_by_operator: settings.auto_by_operator,
            groups: settings
                .groups
                .into_iter()
                .map(|group| StoredGroup {
                    key: group.key,
                    name: group.name,
                    service_ids: group.service_ids,
                })
                .collect(),
            window_start: settings.window_start,
            window_hours: settings.window_hours.into(),
            reference_service_id: settings.reference_service_id,
        }
    }
}

fn validation(error: SettingsError) -> ApiError {
    let (field, reason) = match error {
        SettingsError::DuplicateGroupKey(index) => (format!("groups.{index}.key"), "duplicate"),
        SettingsError::UnknownGroupKey(index) => (format!("groups.{index}.key"), "invalid"),
        SettingsError::UnknownGroupService(group, service) => {
            (format!("groups.{group}.service_ids.{service}"), "not_found")
        }
        SettingsError::UnknownReferenceService => ("reference_service_id".into(), "not_found"),
        SettingsError::InvalidWindowStart => ("window_start".into(), "invalid"),
        SettingsError::InvalidWindowHours => ("window_hours".into(), "invalid"),
    };
    ApiError::validation(error.to_string(), BTreeMap::from([(field, reason.into())]))
}

fn internal<T>(result: StorageResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        tracing::error!(%error, "卡片网络信息操作失败");
        ApiError::new(ErrorCode::Internal, "卡片网络信息操作失败")
    })
}

async fn read_settings(
    _admin: AdminUser,
    Extension(service): Extension<NetcardService>,
) -> Result<Response, ApiError> {
    Ok(ok_data(SettingsBody::from(internal(
        service.settings().await,
    )?)))
}

async fn write_settings(
    _admin: AdminUser,
    Extension(service): Extension<NetcardService>,
    ApiJson(body): ApiJson<SettingsBody>,
) -> Result<Response, ApiError> {
    let window_hours = body
        .window_hours
        .as_u64()
        .filter(|hours| (1..=24).contains(hours))
        .ok_or_else(|| validation(SettingsError::InvalidWindowHours))? as u8;
    let settings = Settings {
        auto_by_operator: body.auto_by_operator,
        groups: body
            .groups
            .into_iter()
            .map(|group| Group {
                key: group.key,
                name: group.name,
                service_ids: group.service_ids,
            })
            .collect(),
        window_start: body.window_start,
        window_hours,
        reference_service_id: body.reference_service_id,
    };
    let result = service.save_settings(settings.clone()).await;
    if let Some(error) = result
        .as_ref()
        .err()
        .and_then(|error| error.downcast_ref::<SettingsError>())
    {
        return Err(validation(*error));
    }
    internal(result)?;
    let mut response_settings = settings;
    response_settings.groups = normalize_groups(response_settings.groups);
    Ok(ok_data(SettingsBody::from(response_settings)))
}

enum Scope {
    Guest,
    Admin,
}

impl Scope {
    fn ids(&self, conn: &Connection) -> rusqlite::Result<Vec<i64>> {
        let sql = match *self {
            Self::Guest => "SELECT id FROM nodes WHERE hidden_for_guest = 0 ORDER BY id",
            Self::Admin => "SELECT id FROM nodes ORDER BY id",
        };
        let mut statement = conn.prepare_cached(sql)?;
        let rows = statement.query_map([], |row| row.get(0))?;
        rows.collect()
    }
}

async fn visible_summary(
    service: &NetcardService,
    scope: Scope,
) -> Result<(Arc<Summary>, Vec<i64>), ApiError> {
    let reader = service.clone();
    internal(
        service
            .database
            .read(move |conn| {
                let tx = conn.unchecked_transaction()?;
                if !is_open(&tx)? {
                    return Ok(None);
                }
                let ids = scope.ids(&tx)?;
                let summary = match reader.latest(matches!(scope, Scope::Guest)) {
                    Some(summary) => summary,
                    None => Arc::new(
                        load_settings(&tx)?.empty_summary(chrono::Utc::now().timestamp_millis()),
                    ),
                };
                Ok(Some((summary, ids)))
            })
            .await,
    )?
    .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "卡片网络信息未开放"))
}

#[derive(Serialize)]
struct SummaryBody<'a> {
    generated_at: i64,
    window_start: i64,
    window_start_time: &'a str,
    groups: Vec<GroupLabel<'a>>,
    nodes: BTreeMap<i64, NodeData<'a>>,
}

#[derive(Serialize)]
struct GroupLabel<'a> {
    key: &'a str,
    name: &'a str,
}

#[derive(Serialize)]
struct NodeData<'a> {
    blocked: bool,
    groups: BTreeMap<&'a str, GroupData>,
}

#[derive(Serialize)]
struct GroupData {
    latency_ms: Option<f64>,
    loss: Option<f64>,
}

impl<'a> SummaryBody<'a> {
    fn from_visible_ids(summary: &'a Summary, ids: &[i64]) -> Self {
        Self {
            generated_at: summary.generated_at,
            window_start: summary.window_start,
            window_start_time: &summary.window_start_time,
            groups: summary
                .groups
                .iter()
                .map(|group| GroupLabel {
                    key: &group.key,
                    name: &group.name,
                })
                .collect(),
            nodes: ids
                .iter()
                .filter_map(|id| {
                    let node = summary.nodes.get(id)?;
                    let groups = node
                        .groups
                        .iter()
                        .map(|(key, group)| {
                            (
                                key.as_str(),
                                GroupData {
                                    latency_ms: group.latency_ms,
                                    loss: group.loss,
                                },
                            )
                        })
                        .collect();
                    Some((
                        *id,
                        NodeData {
                            blocked: node.blocked,
                            groups,
                        },
                    ))
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct PublicSummary<'a> {
    generated_at: i64,
    window_start: i64,
    window_start_time: &'a str,
    groups: Vec<PublicGroupLabel<'a>>,
    nodes: BTreeMap<i64, PublicNode<'a>>,
}

#[derive(Serialize)]
struct PublicGroupLabel<'a> {
    key: &'a str,
    name: &'a str,
}

#[derive(Serialize)]
struct PublicNode<'a> {
    blocked: bool,
    groups: BTreeMap<&'a str, PublicGroupData>,
}

#[derive(Serialize)]
struct PublicGroupData {
    latency_ms: Option<f64>,
    loss: Option<f64>,
}

impl<'a> PublicSummary<'a> {
    fn from_visible_ids(summary: &'a Summary, ids: &[i64]) -> Self {
        Self {
            generated_at: summary.generated_at,
            window_start: summary.window_start,
            window_start_time: &summary.window_start_time,
            groups: summary
                .groups
                .iter()
                .map(|group| PublicGroupLabel {
                    key: &group.key,
                    name: &group.name,
                })
                .collect(),
            nodes: ids
                .iter()
                .filter_map(|id| {
                    let node = summary.nodes.get(id)?;
                    let groups = node
                        .groups
                        .iter()
                        .map(|(key, group)| {
                            (
                                key.as_str(),
                                PublicGroupData {
                                    latency_ms: group.latency_ms,
                                    loss: group.loss,
                                },
                            )
                        })
                        .collect();
                    Some((
                        *id,
                        PublicNode {
                            blocked: node.blocked,
                            groups,
                        },
                    ))
                })
                .collect(),
        }
    }
}

pub(super) struct PublicCache {
    summary: Weak<Summary>,
    ids: Vec<i64>,
    body: EncodedBody,
}

async fn public_summary(
    Extension(service): Extension<NetcardService>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (summary, ids) = visible_summary(&service, Scope::Guest).await?;
    let mut cache = service.public_cache.lock().unwrap();
    let key = Arc::downgrade(&summary);
    if cache
        .as_ref()
        .is_none_or(|entry| !entry.summary.ptr_eq(&key) || entry.ids != ids)
    {
        let payload = PublicSummary::from_visible_ids(&summary, &ids);
        let bytes = internal(serde_json::to_vec(&payload).map_err(Into::into))?;
        *cache = Some(PublicCache {
            summary: key,
            ids,
            body: EncodedBody::from_json_bytes(bytes),
        });
    }
    let entry = cache.as_ref().unwrap();
    Ok(respond_encoded(
        &headers,
        &entry.body,
        HeaderValue::from_static("public, max-age=60"),
    ))
}

async fn auth_summary(
    _user: AuthUser,
    Extension(service): Extension<NetcardService>,
) -> Result<Response, ApiError> {
    let (summary, ids) = visible_summary(&service, Scope::Admin).await?;
    Ok(ok_data(SummaryBody::from_visible_ids(&summary, &ids)))
}
