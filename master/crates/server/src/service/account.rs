mod api_auth;
pub(super) use api_auth::{ApiAuth, TokenAccess};

use super::http::{ok_data, ApiError, ApiJson, ClientIp, ErrorCode, IsHttps};
use super::{rate_limit, relay::Relays};
use axum::{
    extract::FromRequestParts,
    http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Router,
};
use pikalot_core::{
    account::{
        self, LoginError, ProfileUpdate, ProfileUpdateError, SessionInfo, SessionLookup,
        SessionUser,
    },
    storage::Database,
    waf::{self, Failure},
};
use serde::{Deserialize, Serialize};
use std::{
    net::IpAddr,
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;
use tokio_util::task::TaskTracker;

pub const SESSION_COOKIE_NAME: &str = "pikalot_session";
const CSRF_HEADER_NAME: &str = "x-csrf-token";
const LOGIN_VERIFICATION_LIMIT: usize = 2;

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

#[derive(Clone)]
pub struct AuthContext {
    database: Arc<Database>,
    clock: Clock,
    login_locks: Arc<rate_limit::LoginLocks>,
    login_verifications: Arc<Semaphore>,
    login_tasks: TaskTracker,
    login_admission: Arc<Mutex<()>>,
    relays: Relays,
    #[cfg(test)]
    verification_counts: Arc<tests::VerificationCounts>,
}

impl AuthContext {
    pub fn new(database: Arc<Database>) -> Self {
        Self::with_clock(database, Arc::new(|| chrono::Utc::now().timestamp_millis()))
    }

    pub fn with_clock(database: Arc<Database>, clock: Clock) -> Self {
        Self {
            database,
            clock,
            login_locks: Arc::default(),
            login_verifications: Arc::new(Semaphore::new(LOGIN_VERIFICATION_LIMIT)),
            login_tasks: TaskTracker::new(),
            login_admission: Arc::default(),
            relays: Relays::default(),
            #[cfg(test)]
            verification_counts: Arc::default(),
        }
    }

    pub(super) fn with_relays(mut self, relays: Relays) -> Self {
        self.relays = relays;
        self
    }

    pub(super) fn login_tasks(&self) -> TaskTracker {
        self.login_tasks.clone()
    }

    pub(super) fn stop_login_admission(&self) {
        let _admission = self.login_admission.lock().unwrap();
        self.login_verifications.close();
        self.login_tasks.close();
    }

    pub(super) fn relays(&self) -> &Relays {
        &self.relays
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    pub fn now_ms(&self) -> i64 {
        (self.clock)()
    }
}

/// 已登录管理员。
///
/// 对 `POST`、`PUT`、`PATCH`、`DELETE` 自动校验请求头 `X-CSRF-Token`。
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub session: SessionInfo,
}

impl AuthUser {
    pub fn user(&self) -> &SessionUser {
        &self.session.user
    }
}

/// 游客级可选认证：携带有效会话时为 `Some(AuthUser)`，否则为 `None`。
/// 不拒绝未登录请求，不校验 CSRF。
#[derive(Clone, Debug)]
pub struct OptionalAuth(pub Option<AuthUser>);

/// 管理员级认证，沿用会话与 CSRF 校验。
#[derive(Clone, Debug)]
pub struct AdminUser(pub AuthUser);

impl<S: Send + Sync> FromRequestParts<S> for OptionalAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let context = parts
            .extensions
            .get::<AuthContext>()
            .ok_or_else(|| ApiError::new(ErrorCode::Internal, "缺少认证上下文"))?;
        let client_ip = parts
            .extensions
            .get::<ClientIp>()
            .ok_or_else(|| ApiError::new(ErrorCode::Internal, "缺少来源 IP"))?;

        let Some(token) = extract_session_cookie(&parts.headers) else {
            return Ok(Self(None));
        };
        let ip = client_ip.0.to_string();
        match account::authenticate_session(context.database(), token, &ip, context.now_ms()).await
        {
            Ok(SessionLookup::Valid(session)) => {
                waf::clear_token(context.database(), &ip)
                    .await
                    .map_err(rate_limit::database_error)?;
                Ok(Self(Some(AuthUser { session })))
            }
            Ok(SessionLookup::InvalidOrExpired) => {
                waf::record_failure(context.database(), &ip, Failure::Token, context.now_ms())
                    .await
                    .map_err(rate_limit::database_error)?;
                Ok(Self(None))
            }
            Ok(SessionLookup::IpMismatch) => Ok(Self(None)),
            Err(error) => {
                tracing::error!(%error, "查询会话失败");
                Err(ApiError::new(ErrorCode::Internal, "主控内部错误"))
            }
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        api_auth::reject_bearer(parts).await?;
        let OptionalAuth(Some(auth)) = OptionalAuth::from_request_parts(parts, state).await? else {
            return Err(ApiError::new(
                ErrorCode::Unauthenticated,
                "未登录或会话已过期",
            ));
        };
        if requires_csrf(&parts.method) {
            let provided = parts
                .headers
                .get(CSRF_HEADER_NAME)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("");
            if !constant_time_eq(provided.as_bytes(), auth.session.csrf_token.as_bytes()) {
                return Err(ApiError::new(ErrorCode::CsrfInvalid, "CSRF 令牌无效"));
            }
        }
        Ok(auth)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        AuthUser::from_request_parts(parts, state).await.map(Self)
    }
}

fn requires_csrf(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn extract_session_cookie(headers: &HeaderMap) -> Option<&str> {
    for header_value in headers.get_all(header::COOKIE) {
        let Ok(raw) = header_value.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            if name.trim() == SESSION_COOKIE_NAME {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

pub(super) fn build_session_cookie(token: &str, secure: bool) -> HeaderValue {
    let mut value = format!("{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/");
    if secure {
        value.push_str("; Secure");
    }
    HeaderValue::from_str(&value).expect("会话 Cookie 仅含 ASCII 字符")
}

fn clear_session_cookie(secure: bool) -> HeaderValue {
    let mut value = format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0");
    if secure {
        value.push_str("; Secure");
    }
    HeaderValue::from_str(&value).expect("清除 Cookie 仅含 ASCII 字符")
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct SessionUserResponse<'a> {
    id: i64,
    username: &'a str,
    role: &'static str,
}

#[derive(Serialize)]
struct SessionResponse<'a> {
    user: SessionUserResponse<'a>,
    csrf_token: &'a str,
    expires_at: i64,
}

#[derive(Serialize)]
struct RefreshResponse {
    expires_at: i64,
}

#[derive(Serialize)]
struct ProfileResponse {
    id: i64,
    username: String,
    role: &'static str,
    ip: String,
    server_count: i64,
    reject_password: bool,
    oauth_bindings: Vec<String>,
}

#[derive(Deserialize)]
struct UpdateProfileRequest {
    old_password: String,
    username: Option<String>,
    new_password: Option<String>,
    reject_password: Option<bool>,
}

fn session_response(session: &SessionInfo) -> Response {
    ok_data(SessionResponse {
        user: SessionUserResponse {
            id: session.user.id,
            username: &session.user.username,
            role: session.user.role.as_str(),
        },
        csrf_token: &session.csrf_token,
        expires_at: session.expires_at,
    })
}

/// API09 登录：`POST /api/v1/session`
async fn login(
    Extension(context): Extension<AuthContext>,
    Extension(client_ip): Extension<ClientIp>,
    Extension(is_https): Extension<IsHttps>,
    ApiJson(payload): ApiJson<LoginRequest>,
) -> Result<Response, ApiError> {
    let lock = context.login_locks.lock(client_ip.0).await;
    rate_limit::check(&context, client_ip).await?;
    #[cfg(test)]
    context
        .verification_counts
        .queued
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let permit = Arc::new(
        context
            .login_verifications
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| login_stopping())?,
    );
    let task = {
        let _admission = context.login_admission.lock().unwrap();
        if context.login_tasks.is_closed() {
            return Err(login_stopping());
        }
        let token = context.login_tasks.token();
        let verification_permit = permit.clone();
        #[cfg(test)]
        let counts = context.verification_counts.clone();
        #[cfg(test)]
        let begin_verification = move || (verification_permit, counts.enter());
        #[cfg(not(test))]
        let begin_verification = move || verification_permit;
        let context = context.clone();
        tokio::spawn(async move {
            // 按声明的逆序释放，先结束任务跟踪，再交还许可。
            let _permit = permit;
            let _token = token;
            let _lock = lock;
            complete_login(context, client_ip.0, is_https, payload, begin_verification).await
        })
    };
    task.await.map_err(|error| {
        tracing::error!(%error, "登录任务异常结束");
        ApiError::new(ErrorCode::Internal, "主控内部错误")
    })?
}

fn login_stopping() -> ApiError {
    ApiError::new(ErrorCode::Internal, "主控内部错误")
}

async fn complete_login<G>(
    context: AuthContext,
    client_ip: IpAddr,
    is_https: IsHttps,
    payload: LoginRequest,
    begin_verification: impl FnOnce() -> G + Send + 'static,
) -> Result<Response, ApiError> {
    let ip = client_ip.to_string();
    match account::login_with_permit(
        context.database(),
        &payload.username,
        &payload.password,
        &ip,
        context.now_ms(),
        begin_verification,
    )
    .await
    {
        Ok(created) => {
            waf::clear_login(context.database(), &ip, created.session.user.id)
                .await
                .map_err(rate_limit::database_error)?;
            let mut response = session_response(&created.session);
            response.headers_mut().insert(
                header::SET_COOKIE,
                build_session_cookie(&created.token, is_https.0),
            );
            Ok(response)
        }
        Err(LoginError::Failed { user_id }) => {
            waf::record_failure(
                context.database(),
                &ip,
                Failure::Login(user_id),
                context.now_ms(),
            )
            .await
            .map_err(rate_limit::database_error)?;
            Err(ApiError::new(ErrorCode::LoginFailed, "用户名或密码错误"))
        }
        Err(LoginError::Internal(error)) => {
            tracing::error!(%error, "登录处理失败");
            Err(ApiError::new(ErrorCode::Internal, "主控内部错误"))
        }
    }
}

/// API10 当前会话：`GET /api/v1/session`
async fn current_session(auth: AuthUser) -> Response {
    session_response(&auth.session)
}

/// API11 会话续期：`POST /api/v1/session/refresh`
async fn refresh_session(
    Extension(context): Extension<AuthContext>,
    auth: AuthUser,
) -> Result<Response, ApiError> {
    match account::refresh_session(
        context.database(),
        &auth.session.token_hash,
        context.now_ms(),
    )
    .await
    {
        Ok(Some(expires_at)) => Ok(ok_data(RefreshResponse { expires_at })),
        Ok(None) => Err(ApiError::new(ErrorCode::Unauthenticated, "会话已过期")),
        Err(error) => {
            tracing::error!(%error, "续期会话失败");
            Err(ApiError::new(ErrorCode::Internal, "主控内部错误"))
        }
    }
}

/// API12 登出：`DELETE /api/v1/session`
async fn logout(
    Extension(context): Extension<AuthContext>,
    Extension(is_https): Extension<IsHttps>,
    auth: AuthUser,
) -> Result<Response, ApiError> {
    let relays = context.relays.clone();
    let hash = auth.session.token_hash;
    let revoked_hash = hash.clone();
    account::delete_session_with_completion(context.database(), &hash, move || {
        relays.revoke_login(&revoked_hash);
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "删除会话失败");
        ApiError::new(ErrorCode::Internal, "主控内部错误")
    })?;
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, clear_session_cookie(is_https.0));
    Ok(response)
}

/// API13 个人信息：`GET /api/v1/profile`
async fn get_profile(
    Extension(context): Extension<AuthContext>,
    Extension(client_ip): Extension<ClientIp>,
    auth: AuthUser,
) -> Result<Response, ApiError> {
    let profile = account::get_profile(context.database(), auth.user().id)
        .await
        .map_err(|error| {
            tracing::error!(%error, "读取个人信息失败");
            ApiError::new(ErrorCode::Internal, "主控内部错误")
        })?
        .ok_or_else(|| ApiError::new(ErrorCode::Unauthenticated, "会话无效"))?;

    Ok(ok_data(ProfileResponse {
        id: profile.id,
        username: profile.username,
        role: profile.role.as_str(),
        ip: client_ip.0.to_string(),
        server_count: profile.server_count,
        reject_password: profile.reject_password,
        oauth_bindings: profile.oauth_bindings,
    }))
}

/// API14 修改个人资料：`PATCH /api/v1/profile`
async fn update_profile(
    Extension(context): Extension<AuthContext>,
    auth: AuthUser,
    ApiJson(payload): ApiJson<UpdateProfileRequest>,
) -> Result<StatusCode, ApiError> {
    let update = ProfileUpdate {
        old_password: payload.old_password,
        username: payload.username,
        new_password: payload.new_password,
        reject_password: payload.reject_password,
    };
    let user_id = auth.user().id;
    let relays = context.relays.clone();
    match account::update_profile_with_completion(context.database(), user_id, update, move || {
        relays.revoke_user(user_id);
    })
    .await
    {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(ProfileUpdateError::Validation(fields)) => {
            Err(ApiError::validation("字段校验失败", fields))
        }
        Err(ProfileUpdateError::UsernameConflict) => {
            Err(ApiError::new(ErrorCode::Conflict, "用户名已存在"))
        }
        Err(ProfileUpdateError::RejectPasswordWithoutOAuth) => Err(ApiError::new(
            ErrorCode::Conflict,
            "未绑定第三方账号时不能禁用密码登录",
        )),
        Err(ProfileUpdateError::UserNotFound) => {
            Err(ApiError::new(ErrorCode::Unauthenticated, "会话无效"))
        }
        Err(ProfileUpdateError::Internal(error)) => {
            tracing::error!(%error, "修改个人资料失败");
            Err(ApiError::new(ErrorCode::Internal, "主控内部错误"))
        }
    }
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/session",
            post(login).get(current_session).delete(logout),
        )
        .route("/api/v1/session/refresh", post(refresh_session))
        .route("/api/v1/profile", get(get_profile).patch(update_profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::http::{self, ClientIps, IpSource};
    use axum::{
        body::{to_bytes, Body},
        extract::ConnectInfo,
        http::Request,
        routing::get as route_get,
    };
    use pikalot_core::{
        account::SESSION_TTL_MS,
        storage::{initialize, migrations, InitOptions, MAIN_DB_FILENAME},
    };
    use std::{
        net::SocketAddr,
        sync::atomic::{AtomicI64, AtomicUsize, Ordering},
        time::Duration,
    };
    use tower::ServiceExt;

    #[derive(Default)]
    pub(super) struct VerificationCounts {
        pub(super) queued: AtomicUsize,
        active: AtomicUsize,
        peak: AtomicUsize,
    }

    impl VerificationCounts {
        pub(super) fn enter(self: Arc<Self>) -> impl Drop {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(active, Ordering::SeqCst);
            VerificationGuard(self)
        }
    }

    struct VerificationGuard(Arc<VerificationCounts>);

    impl Drop for VerificationGuard {
        fn drop(&mut self) {
            self.0.active.fetch_sub(1, Ordering::SeqCst);
        }
    }

    struct TestApp {
        _dir: tempfile::TempDir,
        db: Arc<Database>,
        clock: Arc<AtomicI64>,
        auth: AuthContext,
        router: Router,
    }

    impl TestApp {
        fn new(trusted_proxies: Vec<&str>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(MAIN_DB_FILENAME);
            initialize(
                &path,
                &[migrations::core()],
                InitOptions {
                    panel_port: 8008,
                    agent_address: "example.com:8008",
                    agent_tls: false,
                    site_name: "测试面板",
                    admin_user: "admin",
                    password: Some("adminpass"),
                },
            )
            .unwrap();
            let db = Arc::new(Database::open(path).unwrap());
            let clock = Arc::new(AtomicI64::new(1_700_000_000_000));
            let clock_fn: Clock = {
                let clock = clock.clone();
                Arc::new(move || clock.load(Ordering::SeqCst))
            };
            let trusted = trusted_proxies
                .into_iter()
                .map(|cidr| cidr.parse().unwrap())
                .collect();
            let ips = ClientIps::new(
                trusted,
                IpSource::new(false, "x-real-ip".into()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            );
            let router = mount(http::routes())
                .route(
                    "/api/v1/test-admin",
                    route_get(|AdminUser(auth): AdminUser| async move {
                        ok_data(serde_json::json!({ "id": auth.user().id }))
                    }),
                )
                .route(
                    "/api/v1/test-guest",
                    route_get(|OptionalAuth(auth): OptionalAuth| async move {
                        ok_data(serde_json::json!({
                            "authenticated": auth.is_some(),
                            "user_id": auth.map(|user| user.user().id),
                        }))
                    }),
                );
            let auth = AuthContext::with_clock(db.clone(), clock_fn);
            let router = http::finish(router, ips).layer(Extension(auth.clone()));
            Self {
                _dir: dir,
                db,
                clock,
                auth,
                router,
            }
        }

        async fn add_member(&self, username: &str, password: &str, reject_password: bool) -> i64 {
            let hash = pikalot_core::account::hash_password(password).unwrap();
            let username = username.to_owned();
            let secret = format!("secret-{username:0<25}");
            self.db
                .write(move |tx| {
                    tx.execute(
                        "INSERT INTO users (username, password_hash, role, reject_password, agent_secret)
                         VALUES (?1, ?2, 'member', ?3, ?4)",
                        (username, hash, reject_password, secret),
                    )?;
                    Ok(tx.last_insert_rowid())
                })
                .await
                .unwrap()
        }

        async fn send(&self, peer: &str, mut request: Request<Body>) -> Response {
            let addr: SocketAddr = peer.parse().unwrap();
            request.extensions_mut().insert(ConnectInfo(addr));
            self.router.clone().oneshot(request).await.unwrap()
        }

        async fn waf_records(&self) -> Vec<(String, String, i64, String)> {
            self.db
                .read(|conn| {
                    let mut statement = conn.prepare(
                        "SELECT ip, block_identifier, count, last_reason FROM waf_records
                         ORDER BY ip, block_identifier",
                    )?;
                    let rows = statement.query_map([], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })?;
                    Ok(rows.collect::<Result<_, _>>()?)
                })
                .await
                .unwrap()
        }
    }

    async fn read_json(response: Response) -> serde_json::Value {
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn cookie_pair(set_cookie: &str) -> String {
        set_cookie.split(';').next().unwrap().to_owned()
    }

    fn wrong_login() -> Request<Body> {
        Request::builder()
            .method(Method::POST)
            .uri("/api/v1/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"username":"unknown","password":"wrong"}"#))
            .unwrap()
    }

    async fn wait_until(mut ready: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !ready() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn concurrent_logins_recheck_block_and_cancel_queued_requests() {
        let app = TestApp::new(vec![]);
        let ip = "198.51.100.41".parse().unwrap();
        let peer = "198.51.100.41:6000";
        let permit = app
            .auth
            .login_verifications
            .clone()
            .acquire_many_owned(2)
            .await
            .unwrap();
        let first = app.send(peer, wrong_login());
        tokio::pin!(first);
        tokio::select! {
            _ = wait_until(|| app.auth.verification_counts.queued.load(Ordering::SeqCst) == 1) => {}
            _ = &mut first => panic!("没有许可时不能完成登录"),
        }
        let later = async {
            futures_util::future::join_all((0..3).map(|_| app.send(peer, wrong_login()))).await
        };
        tokio::pin!(later);
        let mut cancelled = Box::pin(app.send(peer, wrong_login()));
        tokio::select! {
            _ = wait_until(|| app.auth.login_locks.users(ip) == 5) => {}
            _ = &mut later => panic!("同一地址必须等待上一次尝试"),
            _ = &mut cancelled => panic!("取消前必须在排队"),
        }
        drop(cancelled);
        assert_eq!(app.auth.login_locks.users(ip), 4);
        assert!(app.auth.login_tasks.is_empty());
        drop(permit);
        let (first, later) = tokio::join!(first, later);
        assert_eq!(first.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(first).await["error"]["code"], "LOGIN_FAILED");
        for response in later {
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert_eq!(read_json(response).await["error"]["code"], "BLOCKED");
        }
        let records = app.waf_records().await;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].2, 1);
        assert_eq!(app.auth.login_locks.users(ip), 0);
    }

    #[tokio::test]
    async fn cancelled_request_leaves_started_login_tracked_until_failure_is_recorded() {
        let app = TestApp::new(vec![]);
        let (started, writer_started) = tokio::sync::oneshot::channel();
        let (release, writer_release) = tokio::sync::oneshot::channel();
        let db = app.db.clone();
        let writer = tokio::spawn(async move {
            db.write(move |_tx| {
                started.send(()).unwrap();
                writer_release.blocking_recv()?;
                Ok(())
            })
            .await
            .unwrap();
        });
        writer_started.await.unwrap();

        let mut request = Box::pin(app.send("198.51.100.42:6000", wrong_login()));
        tokio::select! {
            _ = wait_until(|| app.auth.login_tasks.len() == 1) => {}
            _ = &mut request => panic!("写线程释放前不能完成登录"),
        }
        drop(request);
        app.auth.stop_login_admission();
        let drained = app.auth.login_tasks.wait();
        tokio::pin!(drained);
        assert!(futures_util::poll!(&mut drained).is_pending());
        release.send(()).unwrap();
        writer.await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), drained)
            .await
            .unwrap();
        let records = app.waf_records().await;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "198.51.100.42");
        assert_eq!(records[0].2, 1);
    }

    #[tokio::test]
    async fn cancelled_verification_queue_does_not_start_or_delay_shutdown() {
        let app = TestApp::new(vec![]);
        let counts = &app.auth.verification_counts;
        let permits = app.auth.login_verifications.acquire_many(2).await.unwrap();
        let peers: Vec<_> = (51..67).map(|n| format!("198.51.100.{n}:6000")).collect();
        let mut cancelled = Box::pin(futures_util::future::join_all(
            peers.iter().map(|peer| app.send(peer, wrong_login())),
        ));
        let mut pending = Box::pin(app.send("198.51.100.67:6000", wrong_login()));
        tokio::select! {
            _ = wait_until(|| counts.queued.load(Ordering::SeqCst) == 17) => {}
            _ = &mut cancelled => panic!("口令校验许可已耗尽"),
            _ = &mut pending => panic!("口令校验许可已耗尽"),
        }
        assert!(app.auth.login_tasks.is_empty());
        drop(cancelled);
        for peer in peers {
            let ip = peer.parse::<SocketAddr>().unwrap().ip();
            assert_eq!(app.auth.login_locks.users(ip), 0);
        }

        app.auth.stop_login_admission();
        let drained = app.auth.login_tasks.wait();
        tokio::pin!(drained);
        assert!(futures_util::poll!(&mut drained).is_ready());
        drop(permits);
        assert_eq!(pending.await.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            app.auth.login_locks.users("198.51.100.67".parse().unwrap()),
            0
        );
        assert_eq!(counts.peak.load(Ordering::SeqCst), 0);
        assert!(app.waf_records().await.is_empty());
    }

    #[tokio::test]
    async fn different_addresses_run_at_most_two_password_verifications() {
        let app = TestApp::new(vec![]);
        let peers: Vec<_> = (71..87).map(|n| format!("198.51.100.{n}:6000")).collect();
        let requests =
            futures_util::future::join_all(peers.iter().map(|peer| app.send(peer, wrong_login())));
        for response in requests.await {
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        let counts = &app.auth.verification_counts;
        let peak = counts.peak.load(Ordering::SeqCst);
        assert!((1..=2).contains(&peak), "同时执行的口令校验峰值为 {peak}");
        assert_eq!(counts.active.load(Ordering::SeqCst), 0);
        assert_eq!(app.waf_records().await.len(), peers.len());
    }

    #[tokio::test]
    async fn login_cookie_attributes_and_failures() {
        let app = TestApp::new(vec!["192.0.2.0/24"]);
        let locked_id = app.add_member("locked", "memberpass", true).await;

        // 1. 不存在的用户 -> 401 LOGIN_FAILED
        let res = app
            .send(
                "198.51.100.10:5000",
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"ghost","password":"wrong"}"#))
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(res).await["error"]["code"], "LOGIN_FAILED");
        app.clock.fetch_add(3_000, Ordering::SeqCst);

        // 2. 密码错误 -> 401 LOGIN_FAILED
        let res = app
            .send(
                "198.51.100.10:5000",
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"wrong"}"#))
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(res).await["error"]["code"], "LOGIN_FAILED");
        app.clock.fetch_add(16_000, Ordering::SeqCst);

        // 3. 禁用密码登录的账号 -> 401 LOGIN_FAILED
        let res = app
            .send(
                "198.51.100.10:5000",
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"username":"locked","password":"memberpass"}"#,
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(res).await["error"]["code"], "LOGIN_FAILED");
        app.clock.fetch_add(81_000, Ordering::SeqCst);

        // 4. 非法 JSON -> 400 BAD_REQUEST
        let res = app
            .send(
                "198.51.100.10:5000",
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"admin""#))
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_eq!(read_json(res).await["error"]["code"], "BAD_REQUEST");
        assert_eq!(
            app.waf_records().await,
            [
                (
                    "198.51.100.10".into(),
                    "unknown_user".into(),
                    1,
                    "login_failed".into()
                ),
                (
                    "198.51.100.10".into(),
                    "user:1".into(),
                    1,
                    "login_failed".into()
                ),
                (
                    "198.51.100.10".into(),
                    format!("user:{locked_id}"),
                    1,
                    "login_failed".into()
                ),
            ]
        );

        // 5. 非可信来源伪造 X-Forwarded-Proto: https -> 不带 Secure
        let res = app
            .send(
                "198.51.100.10:5000",
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-forwarded-proto", "https")
                    .body(Body::from(r#"{"username":"admin","password":"adminpass"}"#))
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        let set_cookie = res.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(set_cookie.starts_with("pikalot_session="));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(set_cookie.contains("Path=/"));
        assert!(!set_cookie.contains("Secure"));
        let body = read_json(res).await;
        assert_eq!(body["data"]["user"]["username"], "admin");
        assert_eq!(body["data"]["user"]["role"], "admin");
        assert_eq!(
            body["data"]["expires_at"],
            app.clock.load(Ordering::SeqCst) + SESSION_TTL_MS
        );
        assert_eq!(
            app.waf_records().await,
            [(
                "198.51.100.10".into(),
                format!("user:{locked_id}"),
                1,
                "login_failed".into()
            )]
        );

        // 6. 可信代理带 X-Forwarded-Proto: https -> 带 Secure
        let res = app
            .send(
                "192.0.2.5:5000",
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-forwarded-proto", "https")
                    .header("x-real-ip", "203.0.113.20")
                    .body(Body::from(r#"{"username":"admin","password":"adminpass"}"#))
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        let set_cookie = res.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(set_cookie.contains("Path=/"));
        assert!(set_cookie.contains("Secure"));
    }

    #[tokio::test]
    async fn csrf_expiration_ip_binding_refresh_and_logout() {
        let app = TestApp::new(vec![]);
        let peer = "198.51.100.20:6000";

        let login_res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"adminpass"}"#))
                    .unwrap(),
            )
            .await;
        assert_eq!(login_res.status(), StatusCode::OK);
        let cookie = cookie_pair(login_res.headers()[header::SET_COOKIE].to_str().unwrap());
        let login_body = read_json(login_res).await;
        let csrf = login_body["data"]["csrf_token"]
            .as_str()
            .unwrap()
            .to_owned();

        // GET /api/v1/session 成功且不续期
        app.clock.fetch_add(60_000, Ordering::SeqCst);
        let res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/session")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            read_json(res).await["data"]["expires_at"],
            login_body["data"]["expires_at"]
        );

        // 来源 IP 不一致 -> 401 UNAUTHENTICATED
        let res = app
            .send(
                "198.51.100.21:6000",
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/session")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(res).await["error"]["code"], "UNAUTHENTICATED");

        // 写操作缺少 CSRF -> 403 CSRF_INVALID
        let res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session/refresh")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_eq!(read_json(res).await["error"]["code"], "CSRF_INVALID");

        // 写操作错误 CSRF -> 403 CSRF_INVALID
        let res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session/refresh")
                    .header(header::COOKIE, &cookie)
                    .header("x-csrf-token", "wrong-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_eq!(read_json(res).await["error"]["code"], "CSRF_INVALID");

        // 正确 CSRF 续期 -> 200，到期时间延至当前时间起 1 小时
        let now = app.clock.load(Ordering::SeqCst);
        let res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session/refresh")
                    .header(header::COOKIE, &cookie)
                    .header("x-csrf-token", &csrf)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        let refreshed_exp = now + SESSION_TTL_MS;
        assert_eq!(read_json(res).await["data"]["expires_at"], refreshed_exp);

        // 退出登录 -> 204 并清除 Cookie
        let res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::DELETE)
                    .uri("/api/v1/session")
                    .header(header::COOKIE, &cookie)
                    .header("x-csrf-token", &csrf)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
        let cleared = res.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cleared.contains("pikalot_session=;"));
        assert!(cleared.contains("Max-Age=0"));

        // 退出后原会话失效 -> 401
        let res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/session")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(res).await["error"]["code"], "UNAUTHENTICATED");

        // 过期会话无法访问与续期
        app.clock.fetch_add(3_000, Ordering::SeqCst);
        let login2 = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"adminpass"}"#))
                    .unwrap(),
            )
            .await;
        let cookie2 = cookie_pair(login2.headers()[header::SET_COOKIE].to_str().unwrap());
        let csrf2 = read_json(login2).await["data"]["csrf_token"]
            .as_str()
            .unwrap()
            .to_owned();
        app.clock.fetch_add(SESSION_TTL_MS, Ordering::SeqCst);
        let res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session/refresh")
                    .header(header::COOKIE, &cookie2)
                    .header("x-csrf-token", &csrf2)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(res).await["error"]["code"], "UNAUTHENTICATED");
    }

    #[tokio::test]
    async fn session_failure_uses_trusted_proxy_ip_and_success_clears_token_record() {
        let app = TestApp::new(vec!["192.0.2.0/24"]);
        let proxy = "192.0.2.5:5000";
        let ip = "203.0.113.20";
        let created = account::login(
            &app.db,
            "admin",
            "adminpass",
            ip,
            app.clock.load(Ordering::SeqCst),
        )
        .await
        .unwrap();
        let valid_cookie = format!("{SESSION_COOKIE_NAME}={}", created.token);
        let request = |cookie: &str| {
            Request::builder()
                .uri("/api/v1/session")
                .header("x-real-ip", ip)
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap()
        };
        let invalid_cookie = "pikalot_session=invalid";
        let invalid = app.send(proxy, request(invalid_cookie)).await;
        assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);

        let blocked = app.send(proxy, request(invalid_cookie)).await;
        assert_eq!(blocked.status(), StatusCode::FORBIDDEN);
        assert_eq!(read_json(blocked).await["error"]["code"], "BLOCKED");
        assert_eq!(
            app.waf_records().await,
            [(ip.into(), "token".into(), 1, "token_invalid".into())]
        );

        app.clock.fetch_add(3_000, Ordering::SeqCst);
        let valid = app.send(proxy, request(&valid_cookie)).await;
        assert_eq!(valid.status(), StatusCode::OK);
        assert!(app.waf_records().await.is_empty());

        let (started, writer_started) = tokio::sync::oneshot::channel();
        let (release, writer_release) = tokio::sync::oneshot::channel();
        let db = app.db.clone();
        let writer = tokio::spawn(async move {
            db.write(move |_tx| {
                started.send(()).unwrap();
                writer_release.blocking_recv()?;
                Ok(())
            })
            .await
            .unwrap();
        });
        writer_started.await.unwrap();
        let without_record = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            app.send(proxy, request(&valid_cookie)),
        )
        .await;
        release.send(()).unwrap();
        writer.await.unwrap();
        assert_eq!(without_record.unwrap().status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn profile_update_revokes_admin_sessions_and_rejects_legacy_member() {
        let app = TestApp::new(vec![]);
        let peer = "198.51.100.30:7000";
        let member_id = app.add_member("alice", "alicepass", false).await;

        // 给 alice 挂一个节点以验证 server_count
        app.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO nodes (uuid, owner_id, name)
                     VALUES ('00000000-0000-4000-8000-000000000001', ?1, 'node-1')",
                    [member_id],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        // 游客访问 OptionalAuth 返回 authenticated=false；访问管理员接口返回 401
        let guest_res = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/test-guest")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(guest_res.status(), StatusCode::OK);
        assert_eq!(read_json(guest_res).await["data"]["authenticated"], false);

        let unauth_admin = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/test-admin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(unauth_admin.status(), StatusCode::UNAUTHORIZED);

        let legacy_login = app
            .send(
                "198.51.100.31:7000",
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"alice","password":"alicepass"}"#))
                    .unwrap(),
            )
            .await;
        assert_eq!(legacy_login.status(), StatusCode::UNAUTHORIZED);
        assert!(!legacy_login.headers().contains_key(header::SET_COOKIE));
        assert_eq!(
            read_json(legacy_login).await["error"]["code"],
            "LOGIN_FAILED"
        );

        let legacy_token = "legacy-member-session";
        let now = app.clock.load(Ordering::SeqCst);
        app.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
                     VALUES (?1, ?2, 'legacy-csrf', '198.51.100.30', ?3)",
                    rusqlite::params![account::hash_token(legacy_token), member_id, now + 60_000],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let legacy_cookie = format!("{SESSION_COOKIE_NAME}={legacy_token}");

        // 管理员登录两次（两个会话）
        let admin_login1 = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"adminpass"}"#))
                    .unwrap(),
            )
            .await;
        let admin_cookie1 =
            cookie_pair(admin_login1.headers()[header::SET_COOKIE].to_str().unwrap());
        let admin_csrf1 = read_json(admin_login1).await["data"]["csrf_token"]
            .as_str()
            .unwrap()
            .to_owned();

        let admin_login2 = app
            .send(
                peer,
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"admin","password":"adminpass"}"#))
                    .unwrap(),
            )
            .await;
        let admin_cookie2 =
            cookie_pair(admin_login2.headers()[header::SET_COOKIE].to_str().unwrap());

        let member_admin = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/test-admin")
                    .header(header::COOKIE, &legacy_cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(member_admin.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            read_json(member_admin).await["error"]["code"],
            "UNAUTHENTICATED"
        );

        app.clock.fetch_add(3_000, Ordering::SeqCst);
        let admin_ok = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/test-admin")
                    .header(header::COOKIE, &admin_cookie1)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(admin_ok.status(), StatusCode::OK);

        // OptionalAuth 已登录返回 authenticated=true
        let guest_with_session = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/test-guest")
                    .header(header::COOKIE, &admin_cookie1)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(
            read_json(guest_with_session).await["data"]["authenticated"],
            true
        );

        // GET /api/v1/profile
        let profile = app
            .send(
                peer,
                Request::builder()
                    .method(Method::GET)
                    .uri("/api/v1/profile")
                    .header(header::COOKIE, &admin_cookie1)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(profile.status(), StatusCode::OK);
        let profile_body = read_json(profile).await;
        assert_eq!(profile_body["data"]["username"], "admin");
        assert_eq!(profile_body["data"]["role"], "admin");
        assert_eq!(profile_body["data"]["ip"], "198.51.100.30");
        assert_eq!(profile_body["data"]["server_count"], 0);
        assert_eq!(profile_body["data"]["reject_password"], false);
        assert_eq!(
            profile_body["data"]["oauth_bindings"],
            serde_json::json!([])
        );

        // PATCH /api/v1/profile 校验错误：原密码错 / 新密码短 / 用户名为空 -> 422
        let bad = app
            .send(
                peer,
                Request::builder()
                    .method(Method::PATCH)
                    .uri("/api/v1/profile")
                    .header(header::COOKIE, &admin_cookie1)
                    .header("x-csrf-token", &admin_csrf1)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"old_password":"wrong","username":"   ","new_password":"123"}"#,
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(bad.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bad_body = read_json(bad).await;
        assert_eq!(bad_body["error"]["code"], "VALIDATION_FAILED");
        assert!(bad_body["error"]["fields"]["old_password"].is_string());
        assert!(bad_body["error"]["fields"]["username"].is_string());
        assert!(bad_body["error"]["fields"]["new_password"].is_string());

        // PATCH /api/v1/profile 冲突：无第三方绑定开启 reject_password -> 409
        let conflict_reject = app
            .send(
                peer,
                Request::builder()
                    .method(Method::PATCH)
                    .uri("/api/v1/profile")
                    .header(header::COOKIE, &admin_cookie1)
                    .header("x-csrf-token", &admin_csrf1)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"old_password":"adminpass","reject_password":true}"#,
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(conflict_reject.status(), StatusCode::CONFLICT);
        assert_eq!(
            read_json(conflict_reject).await["error"]["code"],
            "CONFLICT"
        );

        // PATCH /api/v1/profile 冲突：用户名与历史账号重复 -> 409
        let conflict_name = app
            .send(
                peer,
                Request::builder()
                    .method(Method::PATCH)
                    .uri("/api/v1/profile")
                    .header(header::COOKIE, &admin_cookie1)
                    .header("x-csrf-token", &admin_csrf1)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"old_password":"adminpass","username":"alice"}"#,
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(conflict_name.status(), StatusCode::CONFLICT);
        assert_eq!(read_json(conflict_name).await["error"]["code"], "CONFLICT");

        // PATCH /api/v1/profile 成功改密改名 -> 204，且撤销管理员全部会话
        let ok_patch = app
            .send(
                peer,
                Request::builder()
                    .method(Method::PATCH)
                    .uri("/api/v1/profile")
                    .header(header::COOKIE, &admin_cookie1)
                    .header("x-csrf-token", &admin_csrf1)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"old_password":"adminpass","username":"admin2","new_password":"newpass99"}"#,
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(ok_patch.status(), StatusCode::NO_CONTENT);

        for (cookie, duration_ms) in [(&admin_cookie1, 3_000), (&admin_cookie2, 16_000)] {
            let res = app
                .send(
                    peer,
                    Request::builder()
                        .method(Method::GET)
                        .uri("/api/v1/session")
                        .header(header::COOKIE, cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await;
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
            app.clock.fetch_add(duration_ms, Ordering::SeqCst);
        }

        let owner_id = app
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT owner_id FROM nodes WHERE name = 'node-1'",
                    [],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(owner_id, member_id);
    }
}
