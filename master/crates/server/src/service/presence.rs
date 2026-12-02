use super::{
    account::{ApiAuth, AuthContext, TokenAccess, SESSION_COOKIE_NAME},
    http::{ok_data, ApiError, ClientIp, ErrorCode},
    rate_limit::database_error,
    waf_management::{is_manually_blocked, page_value},
};
use axum::{
    body::Bytes,
    extract::{FromRequest, RawQuery, Request},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Router,
};
use pikalot_core::account::{authenticate_session, SessionLookup};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const PAGE_TTL: Duration = Duration::from_secs(90);
const RATE_WINDOW: Duration = Duration::from_secs(60);
const PAGE_LIMIT: usize = 50;
const REQUEST_LIMIT: usize = 300;

#[derive(Clone, Default)]
pub(super) struct Presence(Arc<Mutex<HashMap<IpAddr, Source>>>);

#[derive(Default)]
struct Source {
    pages: HashMap<u128, Page>,
    requests: Vec<Instant>,
}

struct Page {
    user_id: Option<i64>,
    connected_at: i64,
    last_seen: Instant,
}

#[derive(Serialize)]
struct OnlineUser {
    ip: IpAddr,
    user_id: Option<i64>,
    connected_at: i64,
}

#[derive(Serialize)]
struct OnlineUsers {
    total: usize,
    items: Vec<OnlineUser>,
}

impl Source {
    fn expire(&mut self, now: Instant) {
        self.pages
            .retain(|_, page| now.duration_since(page.last_seen) < PAGE_TTL);
        self.requests
            .retain(|&at| now.duration_since(at) < RATE_WINDOW);
    }
}

fn expire(sources: &mut HashMap<IpAddr, Source>, now: Instant) {
    sources.retain(|_, source| {
        source.expire(now);
        !source.pages.is_empty() || !source.requests.is_empty()
    });
}

fn limited() -> ApiError {
    ApiError::new(ErrorCode::RateLimited, "在线心跳超过限制")
}

impl Presence {
    fn admit(&self, ip: IpAddr, now: Instant) -> Result<(), ApiError> {
        let mut sources = self.0.lock().unwrap();
        let source = sources.entry(ip).or_default();
        source.expire(now);
        let requests = &mut source.requests;
        if requests.len() == REQUEST_LIMIT {
            return Err(limited());
        }
        requests.push(now);
        Ok(())
    }

    fn update(
        &self,
        ip: IpAddr,
        page_id: u128,
        leave: bool,
        user_id: Option<i64>,
        connected_at: i64,
        now: Instant,
    ) -> Result<(), ApiError> {
        let mut sources = self.0.lock().unwrap();
        let Some(source) = sources.get_mut(&ip) else {
            // 已获准处理的请求可能在查询会话期间被封禁或过期。
            return Ok(());
        };
        source.expire(now);
        if leave {
            source.pages.remove(&page_id);
            return Ok(());
        }
        if let Some(page) = source.pages.get_mut(&page_id) {
            page.last_seen = page.last_seen.max(now);
            return Ok(());
        }
        if source.pages.len() >= PAGE_LIMIT {
            return Err(limited());
        }
        if sources.values().any(|source| {
            source
                .pages
                .get(&page_id)
                .is_some_and(|page| now.duration_since(page.last_seen) < PAGE_TTL)
        }) {
            // 页面 ID 全局去重，其他来源不能刷新或注销已经登记的页面。
            return Ok(());
        }
        sources.get_mut(&ip).unwrap().pages.insert(
            page_id,
            Page {
                user_id,
                connected_at,
                last_seen: now,
            },
        );
        Ok(())
    }

    pub(super) fn remove_ips(&self, ips: &[IpAddr]) {
        let mut sources = self.0.lock().unwrap();
        for ip in ips {
            sources.remove(ip);
        }
    }

    pub(super) fn count(&self) -> u64 {
        let mut sources = self.0.lock().unwrap();
        expire(&mut sources, Instant::now());
        sources
            .values()
            .map(|source| source.pages.len() as u64)
            .sum()
    }

    fn list(&self, limit: usize, offset: usize, now: Instant) -> OnlineUsers {
        let mut sources = self.0.lock().unwrap();
        expire(&mut sources, now);
        let mut rows: Vec<_> = sources
            .iter()
            .flat_map(|(&ip, source)| {
                source
                    .pages
                    .iter()
                    .map(move |(&id, page)| (Reverse(page.connected_at), ip, id, page.user_id))
            })
            .collect();
        drop(sources);
        rows.sort_unstable();
        OnlineUsers {
            total: rows.len(),
            items: rows
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|(Reverse(connected_at), ip, _, user_id)| OnlineUser {
                    ip,
                    user_id,
                    connected_at,
                })
                .collect(),
        }
    }
}

#[derive(Deserialize)]
struct Heartbeat {
    #[serde(default)]
    page_id: serde_json::Value,
    #[serde(default)]
    leave: bool,
}

fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.split_once('='))
        .find_map(|(name, value)| {
            let value = value.trim();
            (name.trim() == SESSION_COOKIE_NAME && !value.is_empty()).then_some(value)
        })
}

async fn heartbeat(
    Extension(presence): Extension<Presence>,
    Extension(auth): Extension<AuthContext>,
    Extension(client_ip): Extension<ClientIp>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let ip = client_ip.0.to_canonical();
    presence.admit(ip, Instant::now())?;
    let token = session_cookie(request.headers()).map(str::to_owned);
    let body = Bytes::from_request(request, &()).await.map_err(|error| {
        if error.into_response().status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::new(ErrorCode::PayloadTooLarge, "请求体超过上限")
        } else {
            ApiError::new(ErrorCode::BadRequest, "请求体无法解析")
        }
    })?;
    // sendBeacon 使用 text/plain，内容仍按 JSON 解析。
    let body: Heartbeat = serde_json::from_slice(&body)
        .map_err(|_| ApiError::new(ErrorCode::BadRequest, "请求体无法解析"))?;
    let page_id = body
        .page_id
        .as_str()
        .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .and_then(|id| u128::from_str_radix(id, 16).ok())
        .ok_or_else(|| {
            ApiError::validation("参数无效", [("page_id".into(), "invalid".into())].into())
        })?;
    // 在内存登记限速后复查，避免并发封禁与 HTTP 检查之间的请求重建页面。
    if is_manually_blocked(auth.database(), ip)
        .await
        .map_err(database_error)?
    {
        return Err(ApiError::new(ErrorCode::Blocked, "来源 IP 处于封禁期"));
    }
    let now_ms = auth.now_ms();
    let user_id = match token.filter(|_| !body.leave) {
        Some(token) => match authenticate_session(auth.database(), &token, &ip.to_string(), now_ms)
            .await
            .map_err(database_error)?
        {
            SessionLookup::Valid(session) => Some(session.user.id),
            SessionLookup::InvalidOrExpired | SessionLookup::IpMismatch => None,
        },
        None => None,
    };
    presence.update(ip, page_id, body.leave, user_id, now_ms, Instant::now())?;
    Ok(StatusCode::NO_CONTENT)
}

async fn online_users(
    _auth: ApiAuth,
    Extension(presence): Extension<Presence>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let query = query.as_deref().unwrap_or_default();
    let limit = page_value(query, "limit", 25, 1..=100)? as usize;
    let offset = page_value(query, "offset", 0, 0..=i64::MAX)?;
    let offset = usize::try_from(offset).unwrap_or(usize::MAX);
    Ok(ok_data(presence.list(limit, offset, Instant::now())))
}

pub(super) fn mount(router: Router) -> Router {
    router.route("/api/v1/presence", post(heartbeat)).route(
        "/api/v1/online-users",
        get(online_users).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
    )
}

#[cfg(test)]
mod tests;
