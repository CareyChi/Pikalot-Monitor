use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    task_runner::TaskRunner,
};
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Router,
};
use pikalot_core::{
    storage::Result as StorageResult,
    task::{self, TaskConfig, TaskError},
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/tasks",
            get(list)
                .layer(Extension(TokenAccess(&["pikalot:cron:read"])))
                .merge(post(create).layer(Extension(TokenAccess(&["pikalot:cron:write"])))),
        )
        .route(
            "/api/v1/tasks/{id}",
            put(replace).layer(Extension(TokenAccess(&["pikalot:cron:write"]))),
        )
        .route(
            "/api/v1/tasks/batch-delete",
            post(delete).layer(Extension(TokenAccess(&["pikalot:cron:delete"]))),
        )
        .route(
            "/api/v1/tasks/{id}/run",
            post(run).layer(Extension(TokenAccess(&["pikalot:cron:exec"]))),
        )
}
fn result<T>(value: StorageResult<T>) -> Result<T, ApiError> {
    value.map_err(|error| match error.downcast::<TaskError>() {
        Ok(error) => match *error {
            TaskError::NotFound => not_found(),
            TaskError::Forbidden => {
                ApiError::new(ErrorCode::Forbidden, "任务超出 API 令牌节点范围")
            }
            TaskError::Conflict => ApiError::new(ErrorCode::Conflict, "任务仍被引用或不支持此操作"),
            TaskError::Validation(fields) => ApiError::validation("请检查任务字段", fields),
        },
        Err(_) => ApiError::new(ErrorCode::Internal, "任务存储操作失败"),
    })
}
fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "任务不存在")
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
            "请检查任务字段",
            BTreeMap::from([("body".into(), "invalid".into())]),
        )
    })
}
async fn list(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(result(
        task::list(context.database(), auth.node_access().clone()).await,
    )?))
}
async fn save(
    auth: ApiAuth,
    context: AuthContext,
    runner: TaskRunner,
    id: Option<i64>,
    body: Value,
) -> Result<Response, ApiError> {
    let config: TaskConfig = parse(body)?;
    let task = result(
        task::save(
            context.database(),
            runner.changes(),
            auth.user().id,
            id,
            auth.node_access().clone(),
            config,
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
        ok_data(task),
    )
        .into_response())
}
async fn create(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(runner): Extension<TaskRunner>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    save(auth, context, runner, None, body).await
}
async fn replace(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(runner): Extension<TaskRunner>,
    Path(path): Path<String>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    save(auth, context, runner, Some(id(&path)?), body).await
}
async fn delete(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(runner): Extension<TaskRunner>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Batch {
        ids: Vec<i64>,
    }
    let batch: Batch = parse(body)?;
    result(
        task::delete(
            context.database(),
            runner.changes(),
            auth.node_access().clone(),
            batch.ids,
        )
        .await,
    )?;
    Ok(StatusCode::NO_CONTENT)
}
async fn run(
    auth: ApiAuth,
    Extension(runner): Extension<TaskRunner>,
    Path(path): Path<String>,
) -> Result<StatusCode, ApiError> {
    result(
        runner
            .run_manually(id(&path)?, auth.node_access().clone())
            .await,
    )?;
    Ok(StatusCode::ACCEPTED)
}
