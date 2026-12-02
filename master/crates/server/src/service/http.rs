mod assets;

use super::{account::AuthContext, rate_limit, theme};
use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Request, State},
    http::{header, Extensions, HeaderMap, HeaderName, HeaderValue, StatusCode, Version},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use ipnet::IpNet;
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    convert::Infallible,
    net::{IpAddr, SocketAddr},
    sync::{Arc, RwLock},
};
use tower::{Layer, ServiceExt};
use tower_http::{compression::CompressionLayer, limit::RequestBodyLimitLayer};

const PRIVATE: HeaderValue = HeaderValue::from_static("private, no-store");
const NO_STORE: HeaderValue = HeaderValue::from_static("no-store");

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    BadRequest,
    Unauthenticated,
    LoginFailed,
    Forbidden,
    CsrfInvalid,
    Blocked,
    NotFound,
    Conflict,
    NodeOffline,
    NodeDisabled,
    NodeUnsupported,
    NodeReleaseUnavailable,
    LengthRequired,
    PayloadTooLarge,
    ValidationFailed,
    RateLimited,
    UpstreamFailed,
    NodeTimeout,
    Internal,
}

impl ErrorCode {
    pub fn status(self) -> StatusCode {
        match self {
            Self::BadRequest => StatusCode::BAD_REQUEST,
            Self::Unauthenticated | Self::LoginFailed => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::CsrfInvalid | Self::Blocked => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Conflict | Self::NodeOffline | Self::NodeDisabled | Self::NodeUnsupported => {
                StatusCode::CONFLICT
            }
            Self::LengthRequired => StatusCode::LENGTH_REQUIRED,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::ValidationFailed => StatusCode::UNPROCESSABLE_ENTITY,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::UpstreamFailed => StatusCode::BAD_GATEWAY,
            Self::NodeReleaseUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::NodeTimeout => StatusCode::GATEWAY_TIMEOUT,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

#[derive(Serialize)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip)]
    pub(super) set_cookie: Option<Box<HeaderValue>>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            fields: None,
            detail: None,
            set_cookie: None,
        }
    }

    pub fn validation(message: impl Into<String>, fields: BTreeMap<String, String>) -> Self {
        Self {
            code: ErrorCode::ValidationFailed,
            message: message.into(),
            fields: Some(fields),
            detail: None,
            set_cookie: None,
        }
    }
}

pub fn ok_data<T: Serialize>(data: T) -> Response {
    #[derive(Serialize)]
    struct Envelope<T> {
        data: T,
    }
    Json(Envelope { data }).into_response()
}

pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                Err(ApiError::new(ErrorCode::PayloadTooLarge, "请求体超过上限"))
            }
            Err(_) => Err(ApiError::new(ErrorCode::BadRequest, "请求体无法解析")),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(mut self) -> Response {
        #[derive(Serialize)]
        struct Envelope {
            error: ApiError,
        }
        let cookie = self.set_cookie.take();
        let mut response = (self.code.status(), Json(Envelope { error: self })).into_response();
        if let Some(cookie) = cookie {
            response.headers_mut().append(header::SET_COOKIE, *cookie);
        }
        response
    }
}

pub fn public_etag(body: &[u8]) -> HeaderValue {
    let digest = Sha256::digest(body);
    let prefix = u64::from_be_bytes(digest[..8].try_into().unwrap());
    HeaderValue::from_str(&format!(r#"W/"{prefix:016x}""#)).unwrap()
}

pub fn etag_matches(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let etag = etag.to_str().unwrap();
    let etag = etag.strip_prefix("W/").unwrap_or(etag);
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|line| {
            line.split(',')
                .map(str::trim)
                .any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == etag)
        })
}

pub(super) struct IpSource {
    header: Option<HeaderName>,
}

impl IpSource {
    pub(super) fn new(
        direct: bool,
        header: String,
    ) -> Result<Self, axum::http::header::InvalidHeaderName> {
        let header = (!direct && !header.is_empty())
            .then(|| header.parse())
            .transpose()?;
        Ok(Self { header })
    }

    fn resolve(&self, peer: IpAddr, headers: &HeaderMap, trusted: &[IpNet]) -> IpAddr {
        let peer = peer.to_canonical();
        if let Some(name) = &self.header {
            if trusted.iter().any(|network| network.contains(&peer)) {
                let mut values = headers.get_all(name).iter();
                if let Some(value) = values.next() {
                    if values.next().is_none() {
                        if let Some(ip) = value
                            .to_str()
                            .ok()
                            .and_then(|value| value.trim().parse::<IpAddr>().ok())
                        {
                            return ip.to_canonical();
                        }
                    }
                }
            }
        }
        peer
    }
}

#[derive(Clone)]
pub(super) struct ClientIps(Arc<IpSettings>);

struct IpSettings {
    trusted: Vec<IpNet>,
    sources: RwLock<(IpSource, IpSource)>,
}

impl ClientIps {
    pub(super) fn new(trusted: Vec<IpNet>, web: IpSource, agent: IpSource) -> Self {
        Self(Arc::new(IpSettings {
            trusted,
            sources: RwLock::new((web, agent)),
        }))
    }

    pub(super) fn update_sources(&self, web: IpSource, agent: IpSource) {
        *self.0.sources.write().unwrap() = (web, agent);
    }

    fn resolve(&self, group: Namespace, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let sources = self.0.sources.read().unwrap();
        let source = if group == Namespace::Agent {
            &sources.1
        } else {
            &sources.0
        };
        source.resolve(peer, headers, &self.0.trusted)
    }
}

#[derive(Clone, Copy)]
pub struct ClientIp(pub IpAddr);

#[derive(Clone, Copy)]
pub struct IsHttps(pub bool);

fn resolve_is_https(peer: IpAddr, headers: &HeaderMap, trusted: &[IpNet], uri_https: bool) -> bool {
    let peer = peer.to_canonical();
    if trusted.iter().any(|network| network.contains(&peer)) {
        let mut values = headers.get_all("x-forwarded-proto").iter();
        if let Some(value) = values.next() {
            if values.next().is_none() {
                if let Ok(proto) = value.to_str() {
                    let proto = proto.trim();
                    if proto.eq_ignore_ascii_case("https") {
                        return true;
                    }
                    if proto.eq_ignore_ascii_case("http") {
                        return false;
                    }
                }
            }
        }
    }
    uri_https
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Namespace {
    Api,
    Data,
    Agent,
    Themes,
    Mcp,
    Web,
}

fn namespace(path: &str) -> Namespace {
    match path.split('/').nth(1) {
        Some("api") => Namespace::Api,
        Some("data") => Namespace::Data,
        Some("agent") => Namespace::Agent,
        Some("themes") => Namespace::Themes,
        Some("mcp") => Namespace::Mcp,
        _ => Namespace::Web,
    }
}

async fn fallback(request: Request) -> Response {
    if namespace(request.uri().path()) == Namespace::Web {
        return assets::respond(request.method(), request.uri().path(), request.headers());
    }
    ApiError::new(ErrorCode::NotFound, "资源不存在").into_response()
}

pub(super) fn routes() -> Router {
    Router::new()
        .route(
            "/api/v1/health",
            get(|| async { Json(serde_json::json!({"data": {"status": "ok"}})) }),
        )
        .route("/themes/{id}/{revision}/{*path}", get(theme::asset))
        .fallback(fallback)
}

#[derive(Clone, Copy)]
struct CompressJson;

/// 标记响应已自行完成内容协商与预压缩，跳过中间件的实时压缩。
#[derive(Clone, Copy)]
pub(super) struct Precompressed;

pub(super) fn finish(router: Router, ips: ClientIps) -> Router {
    router
        .layer(Extension(ips.clone()))
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn_with_state(ips, common))
        .layer(CompressionLayer::new().compress_when(
            |_: StatusCode, _: Version, headers: &HeaderMap, extensions: &Extensions| {
                extensions.get::<CompressJson>().is_some()
                    && headers
                        .get(header::CONTENT_TYPE)
                        .is_some_and(|value| value.as_bytes().starts_with(b"application/json"))
            },
        ))
}

async fn common(State(ips): State<ClientIps>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let group = namespace(path);
    let mcp_upload = request.method() == axum::http::Method::POST
        && path
            .strip_prefix("/mcp/upload/")
            .is_some_and(|ticket| !ticket.is_empty() && !ticket.contains('/'));
    let proxy = request
        .extensions()
        .get::<super::nat_proxy::NatProxy>()
        .cloned();
    let nat_rule = match &proxy {
        Some(proxy) => match proxy.matching(request.headers()).await {
            Ok(rule) => rule,
            Err(error) => return error.into_response(),
        },
        None => None,
    };
    let limit = match path {
        // 文件本身上限为 20 MB，额外预留 multipart 包装。
        "/api/v1/themes/import" => theme::PACKAGE_SIZE_LIMIT + 64 * 1024,
        "/mcp" => 8 * 1024 * 1024,
        _ => 1024 * 1024,
    };
    let rejection = if group != Namespace::Data || nat_rule.is_some() {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .expect("监听器提供直连地址")
            .0;
        let ip_group = if nat_rule.is_some() {
            Namespace::Web
        } else {
            group
        };
        let ip = ips.resolve(ip_group, peer.ip(), request.headers());
        let https = resolve_is_https(
            peer.ip(),
            request.headers(),
            &ips.0.trusted,
            request.uri().scheme_str() == Some("https"),
        );
        let client_ip = ClientIp(ip);
        request.extensions_mut().insert(client_ip);
        request.extensions_mut().insert(IsHttps(https));
        let context = request
            .extensions()
            .get::<AuthContext>()
            .expect("路由提供认证上下文");
        rate_limit::check(context, client_ip).await.err()
    } else {
        None
    };
    if let Some(rule) = nat_rule {
        return match rejection {
            Some(error) => error.into_response(),
            None => proxy.expect("已匹配穿透代理").forward(rule, request).await,
        };
    }
    let rejected = rejection.is_some();

    let mut response = if let Some(error) = rejection {
        error.into_response()
    } else if mcp_upload {
        next.run(request).await
    } else {
        let service = RequestBodyLimitLayer::new(limit).layer(tower::service_fn(
            move |request: Request<_>| {
                let next = next.clone();
                async move { Ok::<_, Infallible>(next.run(request.map(Body::new)).await) }
            },
        ));
        service.oneshot(request).await.unwrap().map(Body::new)
    };
    if response.status() == StatusCode::PAYLOAD_TOO_LARGE {
        response = ApiError::new(ErrorCode::PayloadTooLarge, "请求体超过上限").into_response();
    }
    match group {
        Namespace::Api => {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, PRIVATE);
            response.extensions_mut().insert(CompressJson);
        }
        Namespace::Data => {
            if !response.headers().contains_key(header::CACHE_CONTROL) {
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, NO_STORE);
            }
            if response.extensions().get::<Precompressed>().is_none() {
                response.extensions_mut().insert(CompressJson);
            }
        }
        _ if rejected || matches!(group, Namespace::Agent | Namespace::Mcp) => {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, NO_STORE);
        }
        _ => (),
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, http::Method};
    use pikalot_core::{
        storage::{migrations, Database},
        waf,
    };

    async fn test_database() -> (tempfile::TempDir, Arc<Database>) {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("test.db")).unwrap();
        db.migrate(vec![migrations::core()]).await.unwrap();
        (dir, Arc::new(db))
    }

    #[test]
    fn only_configured_and_trusted_proxy_headers_supply_client_ip() {
        let trusted = [
            "192.0.2.0/24".parse().unwrap(),
            "2001:db8::/32".parse().unwrap(),
        ];
        let web = IpSource::new(false, "x-web-ip".into()).unwrap();
        let agent = IpSource::new(false, "x-agent-ip".into()).unwrap();
        let direct = IpSource::new(true, "x-web-ip".into()).unwrap();
        let proxy: IpAddr = "192.0.2.8".parse().unwrap();
        let untrusted: IpAddr = "198.51.100.8".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-web-ip", HeaderValue::from_static("203.0.113.9"));
        headers.insert("x-agent-ip", HeaderValue::from_static("2001:db8::3"));
        assert_eq!(
            web.resolve(proxy, &headers, &trusted).to_string(),
            "203.0.113.9"
        );
        assert_eq!(
            agent.resolve(proxy, &headers, &trusted).to_string(),
            "2001:db8::3"
        );
        assert_eq!(web.resolve(untrusted, &headers, &trusted), untrusted);
        assert_eq!(direct.resolve(proxy, &headers, &trusted), proxy);
        assert_eq!(
            web.resolve("::ffff:192.0.2.8".parse().unwrap(), &headers, &trusted)
                .to_string(),
            "203.0.113.9"
        );
        headers.append("x-web-ip", HeaderValue::from_static("203.0.113.10"));
        assert_eq!(web.resolve(proxy, &headers, &trusted), proxy);
        headers.insert("x-web-ip", HeaderValue::from_static("invalid"));
        assert_eq!(web.resolve(proxy, &headers, &trusted), proxy);
        headers.remove("x-web-ip");
        assert_eq!(web.resolve(proxy, &headers, &trusted), proxy);
    }

    #[test]
    fn only_trusted_proxy_x_forwarded_proto_enables_https() {
        let trusted = ["192.0.2.0/24".parse().unwrap()];
        let proxy: IpAddr = "192.0.2.8".parse().unwrap();
        let untrusted: IpAddr = "198.51.100.8".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-proto", HeaderValue::from_static("HTTPS"));
        assert!(resolve_is_https(proxy, &headers, &trusted, false));
        assert!(!resolve_is_https(untrusted, &headers, &trusted, false));
        assert!(resolve_is_https(untrusted, &headers, &trusted, true));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("http"));
        assert!(!resolve_is_https(proxy, &headers, &trusted, true));
        headers.append("x-forwarded-proto", HeaderValue::from_static("https"));
        assert!(!resolve_is_https(proxy, &headers, &trusted, false));
    }

    #[tokio::test]
    async fn reserved_paths_and_payload_errors_do_not_fall_back_to_index() {
        let (_dir, db) = test_database().await;
        let app = finish(
            routes(),
            ClientIps::new(vec![], IpSource { header: None }, IpSource { header: None }),
        )
        .layer(axum::Extension(AuthContext::new(db)))
        .layer(axum::Extension(ConnectInfo(
            "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
        )));
        for (path, status, cache, length) in [
            (
                "/api/missing",
                StatusCode::NOT_FOUND,
                "private, no-store",
                "0",
            ),
            ("/data/missing", StatusCode::NOT_FOUND, "no-store", "0"),
            ("/agent/missing", StatusCode::NOT_FOUND, "no-store", "0"),
            ("/themes/missing", StatusCode::NOT_FOUND, "", "0"),
            (
                "/api/v1/health",
                StatusCode::PAYLOAD_TOO_LARGE,
                "private, no-store",
                "1048577",
            ),
        ] {
            let request = Request::builder()
                .method(Method::GET)
                .uri(path)
                .header(header::CONTENT_LENGTH, length)
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{path}");
            assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(
                response
                    .headers()
                    .get(header::CACHE_CONTROL)
                    .map(|value| value.to_str().unwrap())
                    .unwrap_or(""),
                cache
            );
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                body["error"]["code"],
                if status == StatusCode::NOT_FOUND {
                    "NOT_FOUND"
                } else {
                    "PAYLOAD_TOO_LARGE"
                }
            );
        }
    }

    #[tokio::test]
    async fn json_body_stream_reports_size_limit_separately_from_parse_errors() {
        let (_dir, db) = test_database().await;
        let app = finish(
            Router::new().route(
                "/api/v1/test-json",
                axum::routing::post(|ApiJson(value): ApiJson<serde_json::Value>| async move {
                    ok_data(value)
                }),
            ),
            ClientIps::new(vec![], IpSource { header: None }, IpSource { header: None }),
        )
        .layer(Extension(AuthContext::new(db)))
        .layer(Extension(ConnectInfo(
            "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
        )));
        let oversized = Body::from_stream(futures_util::stream::iter([
            Ok::<_, Infallible>(vec![b' '; 1024 * 1024]),
            Ok(vec![b'0']),
        ]));
        for (body, status, code) in [
            (
                oversized,
                StatusCode::PAYLOAD_TOO_LARGE,
                "PAYLOAD_TOO_LARGE",
            ),
            (Body::from("{"), StatusCode::BAD_REQUEST, "BAD_REQUEST"),
        ] {
            let request = Request::builder()
                .method(Method::POST)
                .uri("/api/v1/test-json")
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status);
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"]["code"], code);
        }
    }

    #[tokio::test]
    async fn blocked_ip_cannot_access_protected_namespaces_or_page_resources() {
        let (_dir, db) = test_database().await;
        waf::block_ips(&db, vec!["192.0.2.1".parse().unwrap()], 1_000)
            .await
            .unwrap();
        let app = finish(
            routes().route("/data/v1/test", get(|| async { "public" })),
            ClientIps::new(vec![], IpSource { header: None }, IpSource { header: None }),
        )
        .layer(axum::Extension(AuthContext::with_clock(
            db,
            Arc::new(|| 1_000),
        )))
        .layer(axum::Extension(ConnectInfo(
            "192.0.2.1:12345".parse::<SocketAddr>().unwrap(),
        )));
        for path in [
            "/api/v1/health",
            "/agent/v1/ws",
            "/mcp",
            "/",
            "/assets/app.js",
            "/themes/missing",
        ] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
            assert!(response.headers()[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store"));
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["error"]["code"], "BLOCKED", "{path}");
        }
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/data/v1/test")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            to_bytes(response.into_body(), 1024).await.unwrap(),
            "public"
        );
    }
}
