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
};
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    net::IpAddr,
    sync::{Arc, Mutex},
};
use tokio::sync::{Semaphore, TryAcquireError};
use tokio_util::task::TaskTracker;

pub const SESSION_COOKIE_NAME: &str = "pikalot_session";
const CSRF_HEADER_NAME: &str = "x-csrf-token";
const LOGIN_VERIFICATION_LIMIT: usize = 2;
const TOKEN_VERIFICATION_LIMIT: usize = 64;

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

#[derive(Clone)]
pub struct AuthContext {
    database: Arc<Database>,
    clock: Clock,
    login_locks: Arc<rate_limit::LoginLocks>,
    login_verifications: Arc<Semaphore>,
    token_verifications: Arc<Semaphore>,
    auth_tasks: TaskTracker,
    auth_admission: Arc<Mutex<()>>,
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
            token_verifications: Arc::new(Semaphore::new(TOKEN_VERIFICATION_LIMIT)),
            auth_tasks: TaskTracker::new(),
            auth_admission: Arc::default(),
            relays: Relays::default(),
            #[cfg(test)]
            verification_counts: Arc::default(),
        }
    }

    pub(super) fn with_relays(mut self, relays: Relays) -> Self {
        self.relays = relays;
        self
    }

    pub(super) fn auth_tasks(&self) -> TaskTracker {
        self.auth_tasks.clone()
    }

    pub(super) fn stop_auth_admission(&self) {
        let _admission = self.auth_admission.lock().unwrap();
        self.login_verifications.close();
        self.token_verifications.close();
        self.auth_tasks.close();
    }

    pub(super) fn relays(&self) -> &Relays {
        &self.relays
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    pub(super) async fn verify_token<T: Send + 'static>(
        &self,
        verify: impl Future<Output = pikalot_core::storage::Result<T>> + Send + 'static,
    ) -> Result<T, ApiError> {
        let task = {
            let _admission = self.auth_admission.lock().unwrap();
            let permit = self
                .token_verifications
                .clone()
                .try_acquire_owned()
                .map_err(|error| match error {
                    TryAcquireError::Closed => login_stopping(),
                    TryAcquireError::NoPermits => rate_limit::limited(),
                })?;
            let token = self.auth_tasks.token();
            tokio::spawn(async move {
                let _permit = permit;
                let _token = token;
                verify.await
            })
        };
        task.await
            .map_err(|error| {
                tracing::error!(%error, "令牌校验任务异常结束");
                ApiError::new(ErrorCode::Internal, "主控内部错误")
            })?
            .map_err(rate_limit::database_error)
    }

    pub(super) async fn lookup_session(
        &self,
        token: String,
        ip: IpAddr,
    ) -> Result<SessionLookup, ApiError> {
        let db = self.database.clone();
        let now = self.now_ms();
        self.verify_token(async move {
            account::authenticate_session(&db, &token, &ip.to_string(), now).await
        })
        .await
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
        match context
            .lookup_session(token.to_owned(), client_ip.0)
            .await?
        {
            SessionLookup::Valid(session) => Ok(Self(Some(AuthUser { session }))),
            SessionLookup::InvalidOrExpired | SessionLookup::IpMismatch => Ok(Self(None)),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        api_auth::reject_bearer(parts).await?;
        let OptionalAuth(Some(auth)) = OptionalAuth::from_request_parts(parts, state).await? else {
            let mut error = ApiError::new(ErrorCode::Unauthenticated, "未登录或会话已过期");
            if matches!(
                parts.uri.path(),
                "/api/v1/session" | "/api/v1/session/refresh"
            ) && extract_session_cookie(&parts.headers).is_some()
            {
                let secure = parts
                    .extensions
                    .get::<IsHttps>()
                    .is_some_and(|https| https.0);
                error.set_cookie = Some(Box::new(clear_session_cookie(secure)));
            }
            return Err(error);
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
    rate_limit::check(&context, client_ip).await?;
    let lock = context
        .login_locks
        .try_lock(client_ip.0)
        .ok_or_else(rate_limit::limited)?;
    if context
        .database()
        .waf()
        .login_limited(client_ip.0, context.now_ms())
    {
        return Err(rate_limit::limited());
    }
    let permit = Arc::new(
        context
            .login_verifications
            .clone()
            .try_acquire_owned()
            .map_err(|error| match error {
                TryAcquireError::Closed => login_stopping(),
                TryAcquireError::NoPermits => rate_limit::limited(),
            })?,
    );
    let task = {
        let _admission = context.auth_admission.lock().unwrap();
        if context.auth_tasks.is_closed() {
            return Err(login_stopping());
        }
        let token = context.auth_tasks.token();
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
            let mut response = session_response(&created.session);
            response.headers_mut().insert(
                header::SET_COOKIE,
                build_session_cookie(&created.token, is_https.0),
            );
            Ok(response)
        }
        Err(LoginError::Failed { .. }) => {
            context
                .database()
                .waf()
                .record_login_failure(client_ip, context.now_ms());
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
    Extension(is_https): Extension<IsHttps>,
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
        Ok(None) => {
            let mut error = ApiError::new(ErrorCode::Unauthenticated, "会话已过期");
            error.set_cookie = Some(Box::new(clear_session_cookie(is_https.0)));
            Err(error)
        }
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

        fn waf_records(&self) -> Vec<pikalot_core::waf::Record> {
            self.db.waf().list_records(self.auth.now_ms(), 100, 0).items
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
    async fn login_cooldown_is_fixed_and_does_not_block_other_requests() {
        let app = TestApp::new(vec![]);
        let peer = "198.51.100.41:6000";
        let ip = "198.51.100.41".parse().unwrap();
        let held = app.auth.login_locks.try_lock(ip).unwrap();
        assert_eq!(
            app.send(peer, wrong_login()).await.status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        drop(held);
        let first = app.send(peer, wrong_login()).await;
        assert_eq!(first.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(read_json(first).await["error"]["code"], "LOGIN_FAILED");
        let started = app.auth.now_ms();
        app.clock.fetch_add(9_999, Ordering::SeqCst);
        let later = app.send(peer, wrong_login()).await;
        assert_eq!(later.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(read_json(later).await["error"]["code"], "RATE_LIMITED");
        let guest = app
            .send(
                peer,
                Request::builder()
                    .uri("/api/v1/test-guest")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(guest.status(), StatusCode::OK);
        let records = app.waf_records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].expires_at, Some(started + 10_000));
        assert_eq!(records[0].kind, "login_cooldown");
        app.clock.fetch_add(1, Ordering::SeqCst);
        assert_eq!(
            app.send(peer, wrong_login()).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(app.waf_records()[0].expires_at, Some(started + 20_000));
        assert_eq!(app.auth.login_locks.users(ip), 0);
    }

    #[tokio::test]
    async fn cancelled_request_leaves_started_login_tracked_until_failure_is_recorded() {
        let app = TestApp::new(vec![]);
        let mut request = Box::pin(app.send("198.51.100.42:6000", wrong_login()));
        tokio::select! {
            _ = wait_until(|| app.auth.auth_tasks.len() == 1) => {}
            _ = &mut request => panic!("登录任务应先进入跟踪"),
        }
        drop(request);
        app.auth.stop_auth_admission();
        tokio::time::timeout(Duration::from_secs(5), app.auth.auth_tasks.wait())
            .await
            .unwrap();
        let records = app.waf_records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].ip.to_string(), "198.51.100.42");
        assert_eq!(records[0].kind, "login_cooldown");
    }

    #[tokio::test]
    async fn saturated_verification_capacity_rejects_without_queueing() {
        let app = TestApp::new(vec![]);
        let permits = app.auth.login_verifications.acquire_many(2).await.unwrap();
        let peers: Vec<_> = (51..67).map(|n| format!("198.51.100.{n}:6000")).collect();
        let results =
            futures_util::future::join_all(peers.iter().map(|peer| app.send(peer, wrong_login())))
                .await;
        for response in results {
            assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        }
        for peer in peers {
            assert_eq!(
                app.auth
                    .login_locks
                    .users(peer.parse::<SocketAddr>().unwrap().ip()),
                0
            );
        }
        assert!(app.auth.auth_tasks.is_empty());
        assert!(app.waf_records().is_empty());
        assert_eq!(app.auth.verification_counts.peak.load(Ordering::SeqCst), 0);
        app.auth.stop_auth_admission();
        drop(permits);
        assert_eq!(
            app.send("198.51.100.67:6000", wrong_login()).await.status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[tokio::test]
    async fn cancelled_token_verification_keeps_capacity_until_database_work_finishes() {
        let app = TestApp::new(vec![]);
        let held = app
            .auth
            .token_verifications
            .acquire_many((TOKEN_VERIFICATION_LIMIT - 1) as u32)
            .await
            .unwrap();
        let (started, running) = tokio::sync::oneshot::channel();
        let (release, finish) = tokio::sync::oneshot::channel();
        let mut request = Box::pin(app.auth.verify_token(async move {
            started.send(()).unwrap();
            finish.await.unwrap();
            Ok(())
        }));
        tokio::select! {
            _ = running => {},
            _ = &mut request => panic!("校验任务应等待释放"),
        }
        drop(request);
        assert!(matches!(
            app.auth.verify_token(async { Ok(()) }).await,
            Err(ApiError {
                code: ErrorCode::RateLimited,
                ..
            })
        ));
        assert_eq!(app.auth.auth_tasks.len(), 1);
        release.send(()).unwrap();
        app.auth.stop_auth_admission();
        tokio::time::timeout(Duration::from_secs(5), app.auth.auth_tasks.wait())
            .await
            .unwrap();
        drop(held);
        assert!(app.auth.auth_tasks.is_empty());
    }

    #[tokio::test]
    async fn different_addresses_run_at_most_two_password_verifications() {
        let app = TestApp::new(vec![]);
        let peers: Vec<_> = (71..87).map(|n| format!("198.51.100.{n}:6000")).collect();
        let requests =
            futures_util::future::join_all(peers.iter().map(|peer| app.send(peer, wrong_login())));
        let mut verified = 0;
        for response in requests.await {
            match response.status() {
                StatusCode::UNAUTHORIZED => verified += 1,
                StatusCode::TOO_MANY_REQUESTS => {}
                status => panic!("unexpected status {status}"),
            }
        }
        let counts = &app.auth.verification_counts;
        let peak = counts.peak.load(Ordering::SeqCst);
        assert!((1..=2).contains(&peak), "同时执行的口令校验峰值为 {peak}");
        assert_eq!(counts.active.load(Ordering::SeqCst), 0);
        assert_eq!(app.waf_records().len(), verified);
        assert!((1..=2).contains(&verified));
    }

    #[tokio::test]
    async fn login_cookie_attributes_and_failures() {
        let app = TestApp::new(vec!["192.0.2.0/24"]);
        app.add_member("locked", "memberpass", true).await;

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
        app.clock.fetch_add(10_000, Ordering::SeqCst);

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
        app.clock.fetch_add(10_000, Ordering::SeqCst);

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
        app.clock.fetch_add(10_000, Ordering::SeqCst);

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
        assert!(app.waf_records().is_empty());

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
        assert!(app.waf_records().is_empty());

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
        app.clock.fetch_add(10_000, Ordering::SeqCst);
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
    async fn invalid_session_clears_cookie_without_blocking_same_ip() {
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
        for _ in 0..3 {
            let invalid = app.send(proxy, request(invalid_cookie)).await;
            assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
            assert!(invalid.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("Max-Age=0"));
        }
        let valid = app.send(proxy, request(&valid_cookie)).await;
        assert_eq!(valid.status(), StatusCode::OK);
        assert!(app.waf_records().is_empty());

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

        app.clock.fetch_add(10_000, Ordering::SeqCst);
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
