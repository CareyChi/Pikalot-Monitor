use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    agent::AgentHub,
    http::{ok_data, ApiError, ApiJson, ErrorCode},
};
use axum::{
    extract::{Extension, Path},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Router,
};
use pikalot_core::{
    nat::{self, NatConfig, NatError, NatWrite},
    storage::Result as CoreResult,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/nat",
            get(list)
                .layer(Extension(TokenAccess(&["pikalot:nat:read"])))
                .merge(post(create).layer(Extension(TokenAccess(&["pikalot:nat:write"])))),
        )
        .route(
            "/api/v1/nat/{id}",
            put(replace).layer(Extension(TokenAccess(&["pikalot:nat:write"]))),
        )
        .route(
            "/api/v1/nat/batch-delete",
            post(delete).layer(Extension(TokenAccess(&["pikalot:nat:delete"]))),
        )
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "穿透规则不存在")
}

fn response<T>(result: CoreResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| match error.downcast::<NatError>() {
        Ok(error) => match *error {
            NatError::NotFound => not_found(),
            NatError::Forbidden => ApiError::new(ErrorCode::Forbidden, "节点超出 API 令牌范围"),
            NatError::Conflict => ApiError::new(ErrorCode::Conflict, "绑定域名已被使用或保留"),
            NatError::Validation(fields) => ApiError::validation("请检查穿透规则字段", fields),
        },
        Err(error) => {
            tracing::error!(%error, "穿透规则存储操作失败");
            ApiError::new(ErrorCode::Internal, "穿透规则存储操作失败")
        }
    })
}

fn parse_config(value: Value) -> Result<NatConfig, ApiError> {
    if !value.is_object() {
        return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象"));
    }
    fn field<T: DeserializeOwned>(
        value: &Value,
        key: &str,
        fields: &mut BTreeMap<String, String>,
    ) -> Option<T> {
        let Some(value) = value.get(key) else {
            fields.insert(key.into(), "required".into());
            return None;
        };
        match serde_json::from_value(value.clone()) {
            Ok(value) => Some(value),
            Err(_) => {
                fields.insert(key.into(), "invalid".into());
                None
            }
        }
    }
    let mut fields = BTreeMap::new();
    let name = field(&value, "name", &mut fields);
    let server_id = field(&value, "server_id", &mut fields);
    let local_address = field(&value, "local_address", &mut fields);
    let domain = field(&value, "domain", &mut fields);
    let enabled = if value.get("enabled").is_some() {
        field(&value, "enabled", &mut fields)
    } else {
        Some(true)
    };
    match (name, server_id, local_address, domain, enabled) {
        (Some(name), Some(server_id), Some(local_address), Some(domain), Some(enabled)) => {
            Ok(NatConfig {
                name,
                server_id,
                local_address,
                domain,
                enabled,
            })
        }
        _ => Err(ApiError::validation("请检查穿透规则字段", fields)),
    }
}

fn request_host(headers: &HeaderMap) -> Option<String> {
    headers.get(header::HOST)?.to_str().ok().map(str::to_owned)
}

async fn list(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(response(
        nat::list(context.database(), auth.node_access().clone()).await,
    )?))
}

async fn create(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    headers: HeaderMap,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let relays = hub.relays().clone();
    let rule = response(
        nat::save(
            context.database(),
            NatWrite::Create {
                owner_id: auth.user().id,
            },
            auth.node_access().clone(),
            parse_config(value)?,
            request_host(&headers),
            context.now_ms(),
            move |id| relays.disconnect_nat_rules(&[id]),
        )
        .await,
    )?;
    Ok((StatusCode::CREATED, ok_data(rule)).into_response())
}

async fn replace(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let id = id.parse().ok().filter(|id| *id > 0).ok_or_else(not_found)?;
    let config = match parse_config(value) {
        Ok(config) => config,
        Err(error) => {
            if !response(
                nat::is_accessible(context.database(), id, auth.node_access().clone()).await,
            )? {
                return Err(not_found());
            }
            return Err(error);
        }
    };
    let relays = hub.relays().clone();
    Ok(ok_data(response(
        nat::save(
            context.database(),
            NatWrite::Replace { id },
            auth.node_access().clone(),
            config,
            request_host(&headers),
            context.now_ms(),
            move |id| relays.disconnect_nat_rules(&[id]),
        )
        .await,
    )?))
}

async fn delete(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    ApiJson(value): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    let mut ids: Vec<i64> = value
        .get("ids")
        .and_then(|ids| serde_json::from_value(ids.clone()).ok())
        .filter(|ids: &Vec<i64>| !ids.is_empty() && ids.iter().all(|id| *id > 0))
        .ok_or_else(|| {
            ApiError::validation(
                "请检查穿透规则字段",
                BTreeMap::from([("ids".into(), "invalid".into())]),
            )
        })?;
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(*id));
    let relays = hub.relays().clone();
    response(
        nat::delete(
            context.database(),
            ids,
            auth.node_access().clone(),
            move |ids| {
                relays.disconnect_nat_rules(&ids);
            },
        )
        .await,
    )?;
    Ok(StatusCode::NO_CONTENT)
}
