use super::{AuthContext, AuthUser};
use crate::service::{
    http::{ApiError, ClientIp, ErrorCode},
    rate_limit,
};
use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts, HeaderMap},
};
use pikalot_core::{
    account::SessionUser,
    api_token::{self, AuthenticatedToken, NodeAccess},
    waf::{self, Failure},
};

#[derive(Clone, Copy)]
pub(crate) struct TokenAccess(pub &'static [&'static str]);

#[derive(Clone, Debug)]
pub(crate) enum ApiAuth {
    Session(AuthUser),
    Token(AuthenticatedToken),
}

impl ApiAuth {
    pub(crate) async fn authenticate_token(parts: &Parts) -> Result<AuthenticatedToken, ApiError> {
        authenticate_bearer(parts)
            .await?
            .ok_or_else(|| ApiError::new(ErrorCode::Unauthenticated, "该接口只接受API令牌"))
    }

    pub(crate) fn user(&self) -> &SessionUser {
        match self {
            Self::Session(auth) => auth.user(),
            Self::Token(token) => &token.user,
        }
    }

    pub(crate) fn token(&self) -> Option<&AuthenticatedToken> {
        match self {
            Self::Session(_) => None,
            Self::Token(token) => Some(token),
        }
    }

    pub(crate) fn node_access(&self) -> &NodeAccess {
        static ALL: NodeAccess = NodeAccess::All;
        match self {
            Self::Session(_) => &ALL,
            Self::Token(token) => &token.nodes,
        }
    }

    pub(crate) fn require(&self, scopes: &[&str]) -> Result<(), ApiError> {
        if self
            .token()
            .is_some_and(|token| scopes.iter().any(|scope| !token.allows(scope)))
        {
            return Err(ApiError::new(ErrorCode::Forbidden, "API 令牌权限不足"));
        }
        Ok(())
    }

    pub(crate) fn require_nodes(&self, ids: &[i64]) -> Result<(), ApiError> {
        if !self.node_access().allows_all(ids) {
            return Err(ApiError::new(ErrorCode::Forbidden, "节点超出 API 令牌范围"));
        }
        Ok(())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ApiAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Some(token) = authenticate_bearer(parts).await? else {
            return AuthUser::from_request_parts(parts, state)
                .await
                .map(Self::Session);
        };
        let access = parts
            .extensions
            .get::<TokenAccess>()
            .ok_or_else(|| ApiError::new(ErrorCode::Forbidden, "该接口不接受 API 令牌"))?;
        let auth = Self::Token(token);
        auth.require(access.0)?;
        Ok(auth)
    }
}

fn bearer(headers: &HeaderMap) -> Result<Option<&str>, ()> {
    let mut count = 0;
    let mut candidate = None;
    for value in headers.get_all(header::AUTHORIZATION) {
        count += 1;
        let value = value.to_str().map_err(|_| ())?;
        let mut words = value.split_ascii_whitespace();
        if words
            .next()
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("Bearer"))
        {
            candidate = Some((words.next(), words.next()));
        }
    }
    match candidate {
        None => Ok(None),
        Some((Some(value), None)) if count == 1 => Ok(Some(value)),
        _ => Err(()),
    }
}

pub(super) async fn reject_bearer(parts: &Parts) -> Result<(), ApiError> {
    if authenticate_bearer(parts).await?.is_some() {
        return Err(ApiError::new(ErrorCode::Forbidden, "该接口不接受 API 令牌"));
    }
    Ok(())
}

async fn authenticate_bearer(parts: &Parts) -> Result<Option<AuthenticatedToken>, ApiError> {
    let candidate = bearer(&parts.headers);
    if matches!(candidate, Ok(None)) {
        return Ok(None);
    }
    let context = parts
        .extensions
        .get::<AuthContext>()
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "缺少认证上下文"))?;
    let ip = parts
        .extensions
        .get::<ClientIp>()
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "缺少来源 IP"))?
        .0
        .to_string();
    let token = match candidate {
        Ok(Some(value)) => api_token::authenticate(context.database(), value, context.now_ms())
            .await
            .map_err(rate_limit::database_error)?,
        _ => None,
    };
    if let Some(token) = token {
        waf::clear_token(context.database(), &ip)
            .await
            .map_err(rate_limit::database_error)?;
        Ok(Some(token))
    } else {
        waf::record_failure(context.database(), &ip, Failure::Token, context.now_ms())
            .await
            .map_err(rate_limit::database_error)?;
        Err(ApiError::new(
            ErrorCode::Unauthenticated,
            "API 令牌无效或已过期",
        ))
    }
}
