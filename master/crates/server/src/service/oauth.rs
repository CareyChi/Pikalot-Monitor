mod config;
mod exchange;
mod state;

pub(crate) use config::ConfigError;

use super::{
    account::{build_session_cookie, AuthContext, AuthUser},
    http::{ok_data, ApiError, ClientIp, ErrorCode, IsHttps},
    outbound,
};
use axum::{
    extract::{rejection::QueryRejection, FromRequestParts, Path, Query, Request},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Router,
};
use futures_util::{future::BoxFuture, FutureExt};
use oauth2::{CsrfToken, RedirectUrl};
use pikalot_core::{
    account::hash_token,
    nat::host_from_authority,
    oauth,
    waf::{self, Failure},
};
use serde::Deserialize;
use serde_json::json;
use state::{Flow, Pending, States};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};

use tokio::sync::Semaphore;

const EXCHANGE_LIMIT: usize = 8;
const COOKIE_NAME: &str = "pikalot_oauth_state";
const COOKIE_PATH: &str = "/api/v1/oauth2/callback";

#[derive(Clone)]
pub(super) struct OAuth {
    providers: Arc<BTreeMap<String, config::Provider>>,
    outbound: outbound::Outbound,
    states: Arc<Mutex<States>>,
    exchanges: Arc<Semaphore>,
}

impl OAuth {
    pub(super) fn new(
        definitions: BTreeMap<String, toml::Table>,
        outbound: outbound::Outbound,
    ) -> Result<Self, ConfigError> {
        Ok(Self {
            providers: Arc::new(config::providers(&definitions)?),
            outbound,
            states: Arc::default(),
            exchanges: Arc::new(Semaphore::new(EXCHANGE_LIMIT)),
        })
    }
}

pub(crate) fn validate_config(
    definitions: &BTreeMap<String, toml::Table>,
) -> Result<(), ConfigError> {
    config::providers(definitions).map(|_| ())
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/api/v1/oauth2", get(list))
        .route("/api/v1/oauth2/callback", get(callback))
        .route("/api/v1/oauth2/{provider}", get(start))
        .route("/api/v1/oauth2/{provider}/unbind", post(unbind))
}

async fn list(Extension(oauth): Extension<OAuth>) -> Response {
    ok_data(json!({ "providers": oauth.providers.keys().collect::<Vec<_>>() }))
}

#[derive(Default, Deserialize)]
struct StartQuery {
    #[serde(rename = "type")]
    kind: Option<String>,
}

async fn start(
    Extension(oauth): Extension<OAuth>,
    Extension(auth): Extension<AuthContext>,
    Extension(https): Extension<IsHttps>,
    Path(provider): Path<String>,
    Query(query): Query<StartQuery>,
    request: Request,
) -> Result<Response, ApiError> {
    let provider_config = oauth.providers.get(&provider).ok_or_else(not_found)?;
    let kind = query.kind.as_deref().unwrap_or("login");
    if !matches!(kind, "login" | "bind") {
        return Err(ApiError::validation(
            "认证类型无效",
            BTreeMap::from([("type".into(), "invalid".into())]),
        ));
    }
    let host = single_host(request.headers())
        .ok_or_else(|| ApiError::new(ErrorCode::BadRequest, "请求 Host 无效"))?;
    host_from_authority(host)
        .ok_or_else(|| ApiError::new(ErrorCode::BadRequest, "请求 Host 无效"))?;
    let configured = auth
        .database()
        .read(|connection| {
            let value: String = connection.query_row(
                "SELECT value FROM settings WHERE key = 'oauth2_callback_host'",
                [],
                |row| row.get(0),
            )?;
            Ok(serde_json::from_str::<String>(&value)?)
        })
        .await
        .map_err(|_| database_error())?;
    let authority = if configured.is_empty() {
        host
    } else {
        &configured
    };
    host_from_authority(authority).ok_or_else(database_error)?;
    let scheme = if https.0 { "https" } else { "http" };
    let mut callback_url = reqwest::Url::parse(&format!("{scheme}://{authority}{COOKIE_PATH}"))
        .map_err(|_| database_error())?;
    let request_url = reqwest::Url::parse(&format!("{scheme}://{host}"))
        .map_err(|_| ApiError::new(ErrorCode::BadRequest, "请求 Host 无效"))?;
    if callback_url.host() != request_url.host() {
        callback_url.set_path(request.uri().path());
        callback_url.set_query(request.uri().query());
        return Ok(redirect(callback_url.as_str()));
    }
    let flow = if kind == "bind" {
        let (mut parts, _) = request.into_parts();
        let user = AuthUser::from_request_parts(&mut parts, &()).await?;
        Flow::Bind(user.user().id)
    } else {
        Flow::Login
    };
    let callback = callback_url.to_string();
    let client = provider_config
        .client
        .clone()
        .set_redirect_uri(RedirectUrl::from_url(callback_url));
    let (url, state) = client
        .authorize_url(CsrfToken::new_random)
        .add_scopes(provider_config.scopes.iter().cloned())
        .url();
    oauth.states.lock().unwrap().insert(
        state.secret().clone(),
        Pending {
            provider,
            flow,
            callback,
        },
        Instant::now(),
    );
    let mut response = redirect(url.as_str());
    response.headers_mut().insert(
        header::SET_COOKIE,
        state_cookie(state.secret(), https.0, false),
    );
    Ok(response)
}

fn single_host(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::HOST).iter();
    let host = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(host)
}

fn state_cookie(token: &str, secure: bool, clear: bool) -> HeaderValue {
    let age = if clear {
        0
    } else {
        state::STATE_LIFETIME.as_secs()
    };
    let mut value =
        format!("{COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path={COOKIE_PATH}; Max-Age={age}");
    if secure {
        value.push_str("; Secure");
    }
    HeaderValue::from_str(&value).expect("state Cookie 仅含 URL 安全字符")
}

fn cookie_state(headers: &HeaderMap) -> Option<&str> {
    let mut found = None;
    for header in headers.get_all(header::COOKIE) {
        for pair in header.to_str().ok()?.split(';') {
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            if name.trim() == COOKIE_NAME {
                if found.is_some() {
                    return None;
                }
                found = Some(value.trim());
            }
        }
    }
    found.filter(|value| !value.is_empty())
}

#[derive(Default, Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
}

async fn callback(
    Extension(oauth): Extension<OAuth>,
    Extension(auth): Extension<AuthContext>,
    Extension(ip): Extension<ClientIp>,
    Extension(https): Extension<IsHttps>,
    query: Result<Query<CallbackQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let query = query.map(|query| query.0).unwrap_or_default();
    let pending = query
        .state
        .as_deref()
        .zip(cookie_state(&headers))
        .filter(|(query, cookie)| hash_token(query) == hash_token(cookie))
        .and_then(|(token, _)| oauth.states.lock().unwrap().take(token, Instant::now()));
    let code = query.code.filter(|code| !code.is_empty());
    let Some(pending) = pending else {
        if code.is_none() {
            failure(auth, ip, None).await?;
        }
        return Ok(failed(Flow::Login, "invalid_state", https.0));
    };
    let owner = match pending.flow {
        Flow::Login => None,
        Flow::Bind(user) => Some(user),
    };
    let Some(code) = code else {
        failure(auth, ip, owner).await?;
        return Ok(failed(pending.flow, "exchange_failed", https.0));
    };
    let provider = oauth
        .providers
        .get(&pending.provider)
        .ok_or_else(database_error)?;
    let Ok(permit) = oauth.exchanges.clone().try_acquire_owned() else {
        return Ok(failed(pending.flow, "exchange_failed", https.0));
    };
    let exchanged = exchange::external_id(provider, &oauth.outbound, &pending.callback, code).await;
    drop(permit);
    let external_id = match exchanged {
        Ok(id) => id,
        Err(()) => {
            tracing::warn!("OAuth2 提供方请求失败");
            failure(auth, ip, owner).await?;
            return Ok(failed(pending.flow, "exchange_failed", https.0));
        }
    };
    let mut response = match pending.flow {
        Flow::Login => {
            let created = oauth::login(
                auth.database(),
                pending.provider,
                external_id,
                ip.0.to_string(),
                auth.now_ms(),
            )
            .boxed()
            .await
            .map_err(|_| database_error())?;
            let Some(created) = created else {
                return Ok(failed(pending.flow, "not_bound", https.0));
            };
            let ip = ip.0.to_string();
            waf::clear_login(auth.database(), &ip, created.session.user.id)
                .boxed()
                .await
                .map_err(|_| database_error())?;
            let mut response = redirect(pending.flow.success_path());
            response.headers_mut().append(
                header::SET_COOKIE,
                build_session_cookie(&created.token, https.0),
            );
            response
        }
        Flow::Bind(user_id) => {
            match oauth::bind(auth.database(), user_id, pending.provider, external_id)
                .boxed()
                .await
            {
                Ok(()) => redirect(pending.flow.success_path()),
                Err(oauth::BindingError::AlreadyBound) => {
                    return Ok(failed(pending.flow, "already_bound", https.0))
                }
                Err(oauth::BindingError::NotFound) => {
                    return Ok(failed(pending.flow, "not_bound", https.0))
                }
                Err(_) => return Err(database_error()),
            }
        }
    };
    response
        .headers_mut()
        .append(header::SET_COOKIE, state_cookie("", https.0, true));
    Ok(response)
}

fn failure(
    auth: AuthContext,
    ip: ClientIp,
    user_id: Option<i64>,
) -> BoxFuture<'static, Result<(), ApiError>> {
    Box::pin(async move {
        let ip = ip.0.to_string();
        waf::record_failure(auth.database(), &ip, Failure::OAuth(user_id), auth.now_ms())
            .boxed()
            .await
            .map_err(|_| database_error())
    })
}

fn failed(flow: Flow, code: &'static str, secure: bool) -> Response {
    let mut response = redirect(&format!("{}?oauth_error={code}", flow.failure_path()));
    response
        .headers_mut()
        .insert(header::SET_COOKIE, state_cookie("", secure, true));
    response
}

fn redirect(url: &str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, url)]).into_response()
}

async fn unbind(
    Extension(auth): Extension<AuthContext>,
    user: AuthUser,
    Path(provider): Path<String>,
) -> Result<StatusCode, ApiError> {
    match oauth::unbind(auth.database(), user.user().id, provider)
        .boxed()
        .await
    {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(oauth::BindingError::NotFound) => Err(not_found()),
        Err(oauth::BindingError::LastBinding) => Err(ApiError::new(
            ErrorCode::Conflict,
            "禁用密码登录时不能解除最后一个绑定",
        )),
        Err(_) => Err(database_error()),
    }
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "绑定或提供方不存在")
}
fn database_error() -> ApiError {
    tracing::error!("OAuth2 数据访问失败");
    ApiError::new(ErrorCode::Internal, "主控内部错误")
}

#[cfg(test)]
mod tests;
