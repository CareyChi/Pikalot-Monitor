use super::TrafficRecorder;
use crate::service::{
    account::{AdminUser, AuthContext, AuthUser},
    extensions,
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    snapshot::{respond_encoded, EncodedBody},
    theme,
};
use axum::{
    extract::Path,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::Response,
    routing::get,
    Extension, Router,
};
use chrono::NaiveDate;
use pikalot_core::storage::Result as StorageResult;
use pikalot_ext_traffic::{self as traffic, Config, Direction};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

#[cfg(test)]
mod tests;

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/api/v1/ext/traffic/nodes", get(list_nodes))
        .route(
            "/api/v1/ext/traffic/nodes/{id}",
            axum::routing::put(write_config).delete(delete_config),
        )
        .route(
            "/api/v1/ext/traffic/nodes/{id}/calibration",
            axum::routing::put(write_calibration).delete(delete_calibration),
        )
        .route("/data/v1/ext/traffic.json", get(public_summary))
        .route("/api/v1/ext/traffic/summary", get(auth_summary))
}

fn internal<T>(result: StorageResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        tracing::error!(%error, "流量与到期操作失败");
        ApiError::new(ErrorCode::Internal, "流量与到期操作失败")
    })
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "节点不存在或未配置流量")
}

fn not_open() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "流量与到期未开放")
}

fn node_id(id: &str) -> Result<i64, ApiError> {
    id.parse().ok().filter(|id| *id > 0).ok_or_else(not_found)
}

fn validation(fields: BTreeMap<String, String>) -> ApiError {
    ApiError::validation("流量字段校验失败", fields)
}

fn parse_config(value: &Value) -> Result<Config, ApiError> {
    let mut fields = BTreeMap::new();
    let quota = &value["quota_bytes"];
    let quota_bytes = quota.as_i64().filter(|n| *n > 0);
    if !quota.is_null() && quota_bytes.is_none() {
        fields.insert("quota_bytes".into(), "invalid".into());
    }
    let direction = value["direction"].as_str().and_then(Direction::parse);
    if direction.is_none() {
        fields.insert("direction".into(), "invalid".into());
    }
    let reset_day = value["reset_day"].as_u64().filter(|n| (1..=31).contains(n));
    if reset_day.is_none() {
        fields.insert("reset_day".into(), "invalid".into());
    }
    let expires = &value["expires_on"];
    let expires_on = expires.as_str().filter(|date| {
        NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .is_ok_and(|parsed| date.len() == 10 && parsed.format("%Y-%m-%d").to_string() == *date)
    });
    if !expires.is_null() && expires_on.is_none() {
        fields.insert("expires_on".into(), "invalid".into());
    }
    let count_from = value["count_from"].as_i64();
    if count_from.is_none() {
        fields.insert("count_from".into(), "invalid".into());
    }
    if !fields.is_empty() {
        return Err(validation(fields));
    }
    Ok(Config {
        quota_bytes,
        direction: direction.unwrap(),
        reset_day: reset_day.unwrap() as u8,
        expires_on: expires_on.map(str::to_owned),
        count_from: count_from.unwrap(),
    })
}

#[derive(Serialize)]
struct ConfigBody {
    quota_bytes: Option<i64>,
    direction: &'static str,
    reset_day: u8,
    expires_on: Option<String>,
    count_from: i64,
}

#[derive(Serialize)]
struct CalibrationBody {
    used_bytes: i64,
    measured_bytes: i64,
    period_start: String,
}

#[derive(Serialize)]
struct AdminNode {
    id: i64,
    name: String,
    config: Option<ConfigBody>,
    used_bytes: Option<u64>,
    period_start: Option<String>,
    calibration: Option<CalibrationBody>,
}

fn admin_node(conn: &Connection, id: i64, name: String, now: i64) -> rusqlite::Result<AdminNode> {
    let mut node = AdminNode {
        id,
        name,
        config: None,
        used_bytes: None,
        period_start: None,
        calibration: None,
    };
    if let Some(config) = traffic::load_config(conn, id)? {
        let usage = traffic::usage(conn, id, now, &config)?;
        node.used_bytes = usage.used_bytes;
        node.period_start = Some(usage.period_start);
        node.calibration = usage.calibration.map(|value| CalibrationBody {
            used_bytes: value.used_bytes,
            measured_bytes: value.measured_bytes,
            period_start: value.period_start,
        });
        node.config = Some(ConfigBody {
            quota_bytes: config.quota_bytes,
            direction: config.direction.as_str(),
            reset_day: config.reset_day,
            expires_on: config.expires_on,
            count_from: config.count_from,
        });
    }
    Ok(node)
}

fn node_name(conn: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT name FROM nodes WHERE id = ?1", [id], |row| {
        row.get(0)
    })
    .optional()
}

async fn list_nodes(
    _admin: AdminUser,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    let now = context.now_ms();
    let nodes = internal(
        context
            .database()
            .read(move |conn| {
                let tx = conn.unchecked_transaction()?;
                let mut stmt = tx.prepare("SELECT id, name FROM nodes ORDER BY weight DESC, id")?;
                let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                let mut nodes = Vec::new();
                for row in rows {
                    let (id, name) = row?;
                    nodes.push(admin_node(&tx, id, name, now)?);
                }
                Ok(nodes)
            })
            .await,
    )?;
    Ok(ok_data(nodes))
}

async fn write_config(
    _admin: AdminUser,
    Extension(context): Extension<AuthContext>,
    Path(id): Path<String>,
    ApiJson(value): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    let id = node_id(&id)?;
    let result = internal(
        context
            .database()
            .write(move |tx| {
                if node_name(tx, id)?.is_none() {
                    return Ok(Err(not_found()));
                }
                let config = match parse_config(&value) {
                    Ok(config) => config,
                    Err(error) => return Ok(Err(error)),
                };
                traffic::save_config(tx, id, &config)?;
                Ok(Ok(StatusCode::NO_CONTENT))
            })
            .await,
    )?;
    result
}

async fn delete_config(
    _admin: AdminUser,
    Extension(context): Extension<AuthContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = node_id(&id)?;
    let deleted = internal(
        context
            .database()
            .write(move |tx| {
                if node_name(tx, id)?.is_none() {
                    return Ok(false);
                }
                traffic::delete_config(tx, id)?;
                Ok(true)
            })
            .await,
    )?;
    deleted
        .then_some(StatusCode::NO_CONTENT)
        .ok_or_else(not_found)
}

async fn write_calibration(
    _admin: AdminUser,
    Extension(context): Extension<AuthContext>,
    Extension(recorder): Extension<Arc<TrafficRecorder>>,
    Path(id): Path<String>,
    ApiJson(value): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    change_calibration(context, node_id(&id)?, Some((recorder, value))).await
}

async fn delete_calibration(
    _admin: AdminUser,
    Extension(context): Extension<AuthContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    change_calibration(context, node_id(&id)?, None).await
}

async fn change_calibration(
    context: AuthContext,
    id: i64,
    entry: Option<(Arc<TrafficRecorder>, Value)>,
) -> Result<StatusCode, ApiError> {
    let database = context.clone();
    internal(
        database
            .database()
            .write_with_completion(move |tx| {
                let mut pending = None;
                let result = (|| {
                    let config = if node_name(tx, id)?.is_some() {
                        traffic::load_config(tx, id)?
                    } else {
                        None
                    };
                    let Some(config) = config else {
                        return Ok(Err(not_found()));
                    };
                    if let Some((recorder, value)) = &entry {
                        let Some(used) = value["used_bytes"].as_i64().filter(|n| *n >= 0) else {
                            return Ok(Err(validation(BTreeMap::from([(
                                "used_bytes".into(),
                                "invalid".into(),
                            )]))));
                        };
                        pending = recorder.write_pending_in_tx(tx)?;
                        traffic::save_calibration(tx, id, context.now_ms(), &config, used)?;
                    } else {
                        traffic::clear_calibration(tx, id)?;
                    }
                    Ok(Ok(StatusCode::NO_CONTENT))
                })();
                (result, move |committed| {
                    if let (true, Some(batch), Some((recorder, _))) = (committed, pending, entry) {
                        recorder.commit_pending(batch);
                    }
                })
            })
            .await,
    )?
}

enum Scope {
    Guest,
    Admin,
}

fn visible_configs(conn: &Connection, scope: Scope) -> rusqlite::Result<Vec<(i64, Config)>> {
    let filter = match scope {
        Scope::Guest => "WHERE n.hidden_for_guest = 0",
        Scope::Admin => "",
    };
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT n.id FROM nodes n {filter} ORDER BY n.weight DESC, n.id"
    ))?;
    let ids = stmt.query_map([], |row| row.get(0))?;
    let mut configs = Vec::new();
    for id in ids {
        let id = id?;
        if let Some(config) = traffic::load_config(conn, id)? {
            configs.push((id, config));
        }
    }
    Ok(configs)
}

fn is_open(conn: &Connection) -> StorageResult<bool> {
    let manifest = theme::active_manifest(conn)?;
    Ok(extensions::open_modules(conn, manifest.as_ref())?
        .iter()
        .any(|name| name == "traffic"))
}

#[derive(Serialize)]
struct Summary<T> {
    generated_at: i64,
    nodes: Vec<T>,
}

#[derive(Serialize)]
struct DisplayNode<'a> {
    id: i64,
    quota_bytes: Option<i64>,
    direction: &'static str,
    reset_day: u8,
    expires_on: Option<&'a str>,
    used_bytes: Option<u64>,
}

impl<'a> DisplayNode<'a> {
    fn load(conn: &Connection, id: i64, config: &'a Config, now: i64) -> rusqlite::Result<Self> {
        Ok(Self {
            id,
            quota_bytes: config.quota_bytes,
            direction: config.direction.as_str(),
            reset_day: config.reset_day,
            expires_on: config.expires_on.as_deref(),
            used_bytes: traffic::usage(conn, id, now, config)?.used_bytes,
        })
    }
}

#[derive(Serialize)]
#[serde(transparent)]
struct PublicNode<'a>(DisplayNode<'a>);

pub(super) struct PublicCache {
    minute: i64,
    configs: Vec<(i64, Config)>,
    body: Arc<EncodedBody>,
}

async fn public_summary(
    Extension(context): Extension<AuthContext>,
    Extension(recorder): Extension<Arc<TrafficRecorder>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let now = context.now_ms();
    let body = internal(
        context
            .database()
            .read(move |conn| {
                let tx = conn.unchecked_transaction()?;
                if !is_open(&tx)? {
                    *recorder.public_cache.lock().unwrap() = None;
                    return Ok(None);
                }
                let configs = visible_configs(&tx, Scope::Guest)?;
                let minute = now.div_euclid(60_000);
                let mut cache = recorder.public_cache.lock().unwrap();
                if let Some(entry) = cache
                    .as_ref()
                    .filter(|entry| entry.minute == minute && entry.configs == configs)
                {
                    return Ok(Some(entry.body.clone()));
                }
                let nodes = configs
                    .iter()
                    .map(|(id, config)| DisplayNode::load(&tx, *id, config, now).map(PublicNode))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let bytes = serde_json::to_vec(&Summary {
                    generated_at: now,
                    nodes,
                })?;
                let body = Arc::new(EncodedBody::from_json_bytes(bytes));
                *cache = Some(PublicCache {
                    minute,
                    configs,
                    body: body.clone(),
                });
                Ok(Some(body))
            })
            .await,
    )?
    .ok_or_else(not_open)?;
    Ok(respond_encoded(
        &headers,
        &body,
        HeaderValue::from_static("public, max-age=60"),
    ))
}

async fn auth_summary(
    _user: AuthUser,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    let now = context.now_ms();
    internal(
        context
            .database()
            .read(move |conn| {
                let tx = conn.unchecked_transaction()?;
                if !is_open(&tx)? {
                    return Ok(None);
                }
                let configs = visible_configs(&tx, Scope::Admin)?;
                let nodes = configs
                    .iter()
                    .map(|(id, config)| DisplayNode::load(&tx, *id, config, now))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(Some(ok_data(Summary {
                    generated_at: now,
                    nodes,
                })))
            })
            .await,
    )?
    .ok_or_else(not_open)
}
