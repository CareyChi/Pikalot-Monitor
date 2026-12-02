use super::{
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
    alert::{self, AlertChanges, AlertConfig, AlertError},
    storage::Result as StorageResult,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/alert-rules",
            get(list)
                .layer(Extension(TokenAccess(&["pikalot:alertrule:read"])))
                .merge(post(create).layer(Extension(TokenAccess(&["pikalot:alertrule:write"])))),
        )
        .route(
            "/api/v1/alert-rules/{id}",
            put(replace).layer(Extension(TokenAccess(&["pikalot:alertrule:write"]))),
        )
        .route(
            "/api/v1/alert-rules/batch-delete",
            post(delete).layer(Extension(TokenAccess(&["pikalot:alertrule:delete"]))),
        )
}

fn result<T>(value: StorageResult<T>) -> Result<T, ApiError> {
    value.map_err(|error| match error.downcast::<AlertError>() {
        Ok(error) => match *error {
            AlertError::NotFound => ApiError::new(ErrorCode::NotFound, "警报规则不存在"),
            AlertError::Forbidden => {
                ApiError::new(ErrorCode::Forbidden, "警报规则超出API令牌节点范围")
            }
            AlertError::Validation(fields) => ApiError::validation("请检查警报规则字段", fields),
        },
        Err(_) => ApiError::new(ErrorCode::Internal, "警报规则存储操作失败"),
    })
}

fn parse<T: serde::de::DeserializeOwned>(body: Value) -> Result<T, ApiError> {
    if !body.is_object() {
        return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象"));
    }
    serde_json::from_value(body).map_err(|_| {
        ApiError::validation(
            "请检查警报规则字段",
            BTreeMap::from([("body".into(), "invalid".into())]),
        )
    })
}

async fn list(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(result(
        alert::list(context.database(), auth.node_access().clone()).await,
    )?))
}

async fn create(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(changes): Extension<AlertChanges>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let config: AlertConfig = parse(body)?;
    let rule = result(
        alert::save(
            context.database(),
            &changes,
            auth.user().id,
            None,
            auth.node_access().clone(),
            config,
            context.now_ms(),
        )
        .await,
    )?;
    Ok((StatusCode::CREATED, ok_data(rule)).into_response())
}

async fn replace(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(changes): Extension<AlertChanges>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let id = id
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "警报规则不存在"))?;
    let config: AlertConfig = parse(body)?;
    let rule = result(
        alert::save(
            context.database(),
            &changes,
            auth.user().id,
            Some(id),
            auth.node_access().clone(),
            config,
            context.now_ms(),
        )
        .await,
    )?;
    Ok(ok_data(rule))
}

async fn delete(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(changes): Extension<AlertChanges>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    #[derive(Deserialize)]
    struct Batch {
        ids: Vec<i64>,
    }
    let request: Batch = parse(body)?;
    result(
        alert::delete(
            context.database(),
            &changes,
            auth.node_access().clone(),
            request.ids,
        )
        .await,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
