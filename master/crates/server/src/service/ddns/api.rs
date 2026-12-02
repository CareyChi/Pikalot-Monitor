use super::webhook;
use crate::service::{
    account::{ApiAuth, AuthContext, TokenAccess},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
};
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Router,
};
use pikalot_core::{
    ddns::{self, DdnsConfig, DdnsError},
    storage::Result as StorageResult,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub(in crate::service) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/ddns",
            get(list)
                .layer(Extension(TokenAccess(&["pikalot:ddns:read"])))
                .merge(post(create).layer(Extension(TokenAccess(&["pikalot:ddns:write"])))),
        )
        .route(
            "/api/v1/ddns/{id}",
            put(replace).layer(Extension(TokenAccess(&["pikalot:ddns:write"]))),
        )
        .route(
            "/api/v1/ddns/batch-delete",
            post(delete).layer(Extension(TokenAccess(&["pikalot:ddns:delete"]))),
        )
}

fn result<T>(value: StorageResult<T>) -> Result<T, ApiError> {
    value.map_err(|error| match error.downcast::<DdnsError>() {
        Ok(error) => match *error {
            DdnsError::NotFound => not_found(),
            DdnsError::Validation(fields) => ApiError::validation("请检查 DDNS 字段", fields),
        },
        Err(_) => ApiError::new(ErrorCode::Internal, "DDNS 存储操作失败"),
    })
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "DDNS 配置不存在")
}

fn id(value: &str) -> Result<i64, ApiError> {
    value
        .parse()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(not_found)
}

fn object(value: Value) -> Result<Map<String, Value>, ApiError> {
    match value {
        Value::Object(value) => Ok(value),
        _ => Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    }
}

fn field<T: DeserializeOwned>(
    body: &mut Map<String, Value>,
    key: &str,
    default: T,
    fields: &mut BTreeMap<String, String>,
) -> T {
    match body.remove(key) {
        None => default,
        Some(value) => match serde_json::from_value(value) {
            Ok(value) => value,
            Err(_) => {
                fields.insert(key.into(), "invalid".into());
                default
            }
        },
    }
}

fn parse(body: Value) -> Result<(DdnsConfig, Option<String>), ApiError> {
    let mut body = object(body)?;
    let mut fields = BTreeMap::new();
    let defaults = DdnsConfig::default();
    let config = DdnsConfig {
        name: field(&mut body, "name", defaults.name, &mut fields),
        provider: field(&mut body, "provider", defaults.provider, &mut fields),
        domains: field(&mut body, "domains", defaults.domains, &mut fields),
        access_id: field(&mut body, "access_id", None, &mut fields),
        max_retries: field(&mut body, "max_retries", defaults.max_retries, &mut fields),
        enable_ipv4: field(&mut body, "enable_ipv4", defaults.enable_ipv4, &mut fields),
        enable_ipv6: field(&mut body, "enable_ipv6", defaults.enable_ipv6, &mut fields),
        webhook_url: field(&mut body, "webhook_url", None, &mut fields),
        webhook_method: field(&mut body, "webhook_method", None, &mut fields),
        webhook_content_type: field(&mut body, "webhook_content_type", None, &mut fields),
        webhook_headers: field(&mut body, "webhook_headers", None, &mut fields),
        webhook_body: field(&mut body, "webhook_body", None, &mut fields),
    };
    let secret = body.remove("access_secret").and_then(|value| match value {
        Value::String(value) => Some(value),
        _ => {
            fields.insert("access_secret".into(), "invalid".into());
            None
        }
    });
    if fields.is_empty() {
        Ok((config, secret))
    } else {
        Err(ApiError::validation("请检查 DDNS 字段", fields))
    }
}

fn validate_webhook(config: &DdnsConfig, secret: Option<&str>) -> StorageResult<()> {
    if config.provider == "webhook" {
        webhook::request(config, secret, "example.com", "A", "192.0.2.1").map_err(|field| {
            DdnsError::Validation(BTreeMap::from([(
                format!("webhook_{field}"),
                "invalid".into(),
            )]))
        })?;
    }
    Ok(())
}

async fn list(
    _auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(result(ddns::list(context.database()).await)?))
}

async fn create(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let (config, secret) = parse(body)?;
    let profile = result(
        ddns::save_with_validation(
            context.database(),
            None,
            auth.user().id,
            config,
            secret,
            context.now_ms(),
            validate_webhook,
        )
        .await,
    )?;
    Ok((StatusCode::CREATED, ok_data(profile)).into_response())
}

async fn replace(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Path(value): Path<String>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let id = id(&value)?;
    if result(ddns::get(context.database(), id).await)?.is_none() {
        return Err(not_found());
    }
    let (config, secret) = parse(body)?;
    Ok(ok_data(result(
        ddns::save_with_validation(
            context.database(),
            Some(id),
            auth.user().id,
            config,
            secret,
            context.now_ms(),
            validate_webhook,
        )
        .await,
    )?))
}

async fn delete(
    _auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let mut body = object(body)?;
    let mut fields = BTreeMap::new();
    let mut ids: Vec<i64> = field(&mut body, "ids", Vec::new(), &mut fields);
    if ids.is_empty() || ids.iter().any(|id| *id <= 0) {
        fields.insert("ids".into(), "invalid".into());
    }
    if !fields.is_empty() {
        return Err(ApiError::validation("请检查请求字段", fields));
    }
    ids.sort_unstable();
    ids.dedup();
    result(ddns::delete(context.database(), ids).await)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
