use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    notify::{self, Notifier},
};
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Router,
};
use pikalot_core::{
    notification::{self, GroupConfig, NotificationConfig, NotificationError},
    storage::Result as StorageResult,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/notifications",
            get(list_notifications)
                .layer(Extension(TokenAccess(&["pikalot:notification:read"])))
                .merge(
                    post(create_notification)
                        .layer(Extension(TokenAccess(&["pikalot:notification:write"]))),
                ),
        )
        .route(
            "/api/v1/notifications/{id}",
            put(replace_notification)
                .layer(Extension(TokenAccess(&["pikalot:notification:write"]))),
        )
        .route(
            "/api/v1/notifications/batch-delete",
            post(delete_notifications)
                .layer(Extension(TokenAccess(&["pikalot:notification:delete"]))),
        )
        .route(
            "/api/v1/notification-groups",
            get(list_groups)
                .layer(Extension(TokenAccess(&["pikalot:notification-group:read"])))
                .merge(post(create_group).layer(Extension(TokenAccess(&[
                    "pikalot:notification-group:write",
                ])))),
        )
        .route(
            "/api/v1/notification-groups/{id}",
            put(replace_group).layer(Extension(TokenAccess(&[
                "pikalot:notification-group:write",
            ]))),
        )
        .route(
            "/api/v1/notification-groups/batch-delete",
            post(delete_groups).layer(Extension(TokenAccess(&[
                "pikalot:notification-group:delete",
            ]))),
        )
}

fn result<T>(value: StorageResult<T>) -> Result<T, ApiError> {
    value.map_err(|error| match error.downcast::<NotificationError>() {
        Ok(error) => match *error {
            NotificationError::NotFound => not_found(),
            NotificationError::Referenced => ApiError::new(ErrorCode::Conflict, "通知组仍被引用"),
            NotificationError::Validation(fields) => ApiError::validation("请检查通知字段", fields),
        },
        Err(_) => ApiError::new(ErrorCode::Internal, "通知存储操作失败"),
    })
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "通知或通知组不存在")
}

fn id(value: &str) -> Result<i64, ApiError> {
    value
        .parse()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(not_found)
}

fn parse<T: serde::de::DeserializeOwned>(body: Value) -> Result<T, ApiError> {
    if !body.is_object() {
        return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象"));
    }
    serde_json::from_value(body).map_err(|_| {
        ApiError::validation(
            "请检查通知字段",
            BTreeMap::from([("body".into(), "invalid".into())]),
        )
    })
}

fn ids(body: Value) -> Result<Vec<i64>, ApiError> {
    #[derive(Deserialize)]
    struct Batch {
        ids: Vec<i64>,
    }
    let mut ids = parse::<Batch>(body)?.ids;
    if ids.is_empty() || ids.iter().any(|id| *id <= 0) {
        return Err(ApiError::validation(
            "请检查请求字段",
            BTreeMap::from([("ids".into(), "invalid".into())]),
        ));
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

#[derive(Deserialize)]
struct NotificationInput {
    #[serde(flatten)]
    config: NotificationConfig,
    #[serde(default)]
    skip_test: bool,
}

async fn list_notifications(
    _auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(result(
        notification::list_notifications(context.database()).await,
    )?))
}

async fn save_notification(
    auth: ApiAuth,
    context: AuthContext,
    notifier: Notifier,
    id: Option<i64>,
    body: Value,
) -> Result<Response, ApiError> {
    if let Some(id) = id {
        if result(notification::get_notification(context.database(), id).await)?.is_none() {
            return Err(not_found());
        }
    }
    let input: NotificationInput = parse(body)?;
    result(notify::validate(&input.config))?;
    if !input.skip_test {
        notifier
            .test(&input.config)
            .await
            .map_err(|error| ApiError::new(ErrorCode::UpstreamFailed, error.to_string()))?;
    }
    let notification = result(
        notification::save_notification(
            context.database(),
            id,
            auth.user().id,
            input.config,
            context.now_ms(),
        )
        .await,
    )?;
    Ok((
        if id.is_some() {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        ok_data(notification),
    )
        .into_response())
}

async fn create_notification(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(notifier): Extension<Notifier>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    save_notification(auth, context, notifier, None, body).await
}

async fn replace_notification(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(notifier): Extension<Notifier>,
    Path(path): Path<String>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    save_notification(auth, context, notifier, Some(id(&path)?), body).await
}

async fn delete_notifications(
    _auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    result(notification::delete_notifications(context.database(), ids(body)?).await)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_groups(
    _auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(result(
        notification::list_groups(context.database()).await,
    )?))
}

async fn create_group(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let config: GroupConfig = parse(body)?;
    let group = result(
        notification::save_group(
            context.database(),
            None,
            auth.user().id,
            config,
            context.now_ms(),
        )
        .await,
    )?;
    Ok((StatusCode::CREATED, ok_data(group)).into_response())
}

async fn replace_group(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Path(path): Path<String>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let config: GroupConfig = parse(body)?;
    let group = result(
        notification::save_group(
            context.database(),
            Some(id(&path)?),
            auth.user().id,
            config,
            context.now_ms(),
        )
        .await,
    )?;
    Ok(ok_data(group))
}

async fn delete_groups(
    _auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    result(notification::delete_groups(context.database(), ids(body)?).await)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
