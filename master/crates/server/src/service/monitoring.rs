use super::agent::AgentHub;
use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    snapshot::SnapshotStore,
};
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Router,
};
use pikalot_core::{
    monitoring::{self, MonitoringEvents, ServiceConfig, ServiceError, ServiceWrite},
    storage::Result as CoreResult,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/services",
            get(list)
                .layer(Extension(TokenAccess(&["pikalot:service:read"])))
                .merge(post(create).layer(Extension(TokenAccess(&["pikalot:service:write"])))),
        )
        .route(
            "/api/v1/services/{id}",
            put(replace).layer(Extension(TokenAccess(&["pikalot:service:write"]))),
        )
        .route(
            "/api/v1/services/batch-delete",
            post(delete).layer(Extension(TokenAccess(&["pikalot:service:delete"]))),
        )
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "监测服务不存在")
}

fn response<T>(result: CoreResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| match error.downcast::<ServiceError>() {
        Ok(error) => match *error {
            ServiceError::NotFound => not_found(),
            ServiceError::Forbidden => {
                ApiError::new(ErrorCode::Forbidden, "监测覆盖范围超出 API 令牌授权")
            }
            ServiceError::Validation(fields) => validation(fields),
        },
        Err(error) => {
            tracing::error!(%error, "监测服务存储操作失败");
            ApiError::new(ErrorCode::Internal, "监测服务存储操作失败")
        }
    })
}

type Fields = BTreeMap<String, String>;

fn validation(fields: Fields) -> ApiError {
    ApiError::validation("请检查请求字段", fields)
}

fn object(body: Value) -> Result<Map<String, Value>, ApiError> {
    match body {
        Value::Object(body) => Ok(body),
        _ => Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    }
}

fn field<T: DeserializeOwned>(
    body: &mut Map<String, Value>,
    name: &str,
    fields: &mut Fields,
) -> Option<T> {
    match serde_json::from_value(body.remove(name)?) {
        Ok(value) => Some(value),
        Err(_) => {
            fields.insert(name.into(), "invalid".into());
            None
        }
    }
}

fn parse_config(body: Value) -> Result<ServiceConfig, ApiError> {
    let mut body = object(body)?;
    let mut fields = Fields::new();
    let mut config = ServiceConfig::default();
    if body.contains_key("interval_secs") && !body.contains_key("use_default_interval") {
        config.use_default_interval = false;
    }
    for required in ["name", "target"] {
        if !body.contains_key(required) {
            fields.insert(required.into(), "required".into());
        }
    }
    macro_rules! read_fields {
        ($($member:ident => $key:literal),+ $(,)?) => {
            $(if let Some(value) = field(&mut body, $key, &mut fields) {
                config.$member = value;
            })+
        };
    }
    read_fields!(
        name => "name", weight => "weight", kind => "type", target => "target",
        operator => "operator", ip_family => "ip_family",
        interval_secs => "interval_secs", use_default_interval => "use_default_interval", probe_mode => "probe_mode",
        packet_size => "packet_size", cover => "cover", server_ids => "server_ids",
        hidden_for_guest => "hidden_for_guest", notification_group_id => "notification_group_id",
        notify_failure => "notify_failure", max_latency_ms => "max_latency_ms",
        min_latency_ms => "min_latency_ms", notify_latency => "notify_latency",
        enable_trigger_tasks => "enable_trigger_tasks", failure_task_ids => "failure_task_ids",
        recover_task_ids => "recover_task_ids",
    );
    if fields.is_empty() {
        Ok(config)
    } else {
        Err(validation(fields))
    }
}

async fn list(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
) -> Result<Response, ApiError> {
    let mut services =
        response(monitoring::list(context.database(), None, hub.large_packet_support()).await)?;
    services.retain(|service| {
        auth.node_access()
            .allows_cover(&service.config.cover, &service.config.server_ids)
    });
    Ok(ok_data(services))
}

async fn create(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    Extension(events): Extension<MonitoringEvents>,
    Extension(snapshot): Extension<SnapshotStore>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let write = ServiceWrite::Create {
        owner_id: auth.user().id,
    };
    let service = response(
        monitoring::save_with_completion(
            context.database(),
            &events,
            write,
            auth.node_access().clone(),
            parse_config(body)?,
            context.now_ms(),
            hub.large_packet_support(),
            move || snapshot.evict_service_history(),
        )
        .await,
    )?;
    Ok((StatusCode::CREATED, ok_data(service)).into_response())
}

async fn replace(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    Extension(events): Extension<MonitoringEvents>,
    Extension(snapshot): Extension<SnapshotStore>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let id = id.parse().ok().filter(|&id| id > 0).ok_or_else(not_found)?;
    let database = context.database();
    let config = match parse_config(body) {
        Ok(config) => config,
        Err(error) => {
            if !response(
                monitoring::is_accessible(database, id, None, auth.node_access().clone()).await,
            )? {
                return Err(not_found());
            }
            return Err(error);
        }
    };
    let write = ServiceWrite::Replace { id, scope: None };
    Ok(ok_data(response(
        monitoring::save_with_completion(
            database,
            &events,
            write,
            auth.node_access().clone(),
            config,
            context.now_ms(),
            hub.large_packet_support(),
            move || snapshot.evict_service_history(),
        )
        .await,
    )?))
}

async fn delete(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(events): Extension<MonitoringEvents>,
    Extension(snapshot): Extension<SnapshotStore>,
    Extension(cleanup): Extension<super::probe_scheduler::ProbeCleanup>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    let mut body = object(body)?;
    let mut fields = Fields::new();
    if !body.contains_key("ids") {
        fields.insert("ids".into(), "required".into());
    }
    let mut ids: Vec<i64> = field(&mut body, "ids", &mut fields).unwrap_or_default();
    if fields.is_empty() && (ids.is_empty() || ids.iter().any(|&id| id <= 0)) {
        fields.insert("ids".into(), "invalid".into());
    }
    if !fields.is_empty() {
        return Err(validation(fields));
    }
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(*id));
    response(
        monitoring::delete_with_completion(
            context.database(),
            &events,
            None,
            auth.node_access().clone(),
            ids,
            move || {
                snapshot.evict_service_history();
                cleanup.trigger();
            },
        )
        .await,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
