use super::{
    account::{AuthContext, AuthUser},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    mcp::McpContext,
};
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get},
    Router,
};
use pikalot_core::{
    api_token::{self, TokenCreate, TokenError},
    storage::Result as StorageResult,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/api/v1/api-tokens", get(list).post(create))
        .route("/api/v1/api-tokens/{id}", delete(revoke))
}

fn response<T>(result: StorageResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| match error.downcast::<TokenError>() {
        Ok(error) => match *error {
            TokenError::Validation(fields) => ApiError::validation("请检查令牌字段", fields),
            TokenError::Forbidden => ApiError::new(ErrorCode::Forbidden, "没有令牌操作权限"),
            TokenError::NotFound => ApiError::new(ErrorCode::NotFound, "令牌不存在"),
        },
        Err(error) => {
            tracing::error!(%error, "令牌存储操作失败");
            ApiError::new(ErrorCode::Internal, "主控内部错误")
        }
    })
}

async fn list(
    auth: AuthUser,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(response(
        api_token::list(context.database(), auth.user().id).await,
    )?))
}

async fn create(
    auth: AuthUser,
    Extension(context): Extension<AuthContext>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let input: TokenCreate = serde_json::from_value(value).map_err(|_| {
        ApiError::validation(
            "请检查令牌字段",
            BTreeMap::from([("body".into(), "invalid".into())]),
        )
    })?;
    let created = response(
        api_token::create(context.database(), auth.user().id, input, context.now_ms()).await,
    )?;
    Ok((StatusCode::CREATED, ok_data(created)).into_response())
}

async fn revoke(
    auth: AuthUser,
    Extension(context): Extension<AuthContext>,
    Path(id): Path<String>,
    mcp: Option<Extension<McpContext>>,
) -> Result<StatusCode, ApiError> {
    let id = id
        .parse()
        .ok()
        .filter(|&id| id > 0)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "令牌不存在"))?;
    let relays = context.relays().clone();
    response(
        api_token::revoke(context.database(), auth.user().id, id, move || {
            relays.revoke_api_token(id);
            if let Some(Extension(mcp)) = mcp {
                mcp.revoke_token(id);
            }
        })
        .await,
    )?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod permissions;
