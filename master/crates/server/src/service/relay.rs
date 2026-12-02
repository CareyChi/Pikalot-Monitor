mod mcp;
mod nat;
pub(super) use mcp::{McpFile, MCP_TEXT_LIMIT};
pub(super) use nat::{NatFailure, NatLease, NatTunnel};

use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    agent::{AgentHub, CommandError},
    http::{ok_data, ApiError, ApiJson, ClientIp, ErrorCode, IsHttps},
    listeners::{LocalPort, PortClosing},
    rate_limit::check,
    remote_node::check_remote_node,
};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Extension, Path,
    },
    http::{header, uri::Authority, HeaderMap, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use futures_util::{FutureExt, Sink, SinkExt, Stream, StreamExt};
use pikalot_core::{account, api_token};
use pikalot_protocol::{OpenStream, StreamError, StreamErrorCode, StreamKind};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    net::IpAddr,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    sync::oneshot,
    time::{sleep, timeout_at, Instant},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

const FRAME_LIMIT: usize = 1024 * 1024;
const FILE_TEXT_LIMIT: usize = 64 * FRAME_LIMIT;
const TOKEN_TTL: Duration = Duration::from_secs(30);
const AUTH_CHECK_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub(super) struct Relays {
    registry: Arc<Mutex<Registry>>,
    tasks: TaskTracker,
    node_wait: Duration,
    nat_wait: Duration,
    browser_wait: Duration,
    token_ttl: Duration,
}

impl Default for Relays {
    fn default() -> Self {
        Self {
            registry: Arc::default(),
            tasks: TaskTracker::new(),
            node_wait: Duration::from_secs(10),
            nat_wait: Duration::from_secs(30),
            browser_wait: Duration::from_secs(30),
            token_ttl: TOKEN_TTL,
        }
    }
}

#[derive(Default)]
struct Registry {
    stopped: bool,
    sessions: HashMap<String, Entry>,
    tokens: HashMap<String, String>,
    nats: HashMap<String, nat::NatEntry>,
    mcps: HashMap<String, mcp::McpEntry>,
}

struct Entry {
    relay: Arc<Relay>,
    token: Option<String>,
    token_deadline: Instant,
    ready: Option<oneshot::Sender<Result<(), StreamError>>>,
    browser: Option<oneshot::Sender<Browser>>,
    admission: Option<NodeAdmission>,
    browser_deadline: Option<Instant>,
    paired: bool,
    node_endpoint: Option<Endpoint>,
    browser_endpoint: Option<Endpoint>,
    browser_login: Option<ApiAuth>,
}

struct Relay {
    id: String,
    node_id: i64,
    connection: u64,
    kind: StreamKind,
    creator: ApiAuth,
    create_endpoint: Endpoint,
    stopped: CancellationToken,
    reason: OnceLock<ErrorCode>,
}

impl Relay {
    fn stop(&self, reason: ErrorCode) {
        let _ = self.reason.set(reason);
        self.stopped.cancel();
    }

    fn error(&self) -> ApiError {
        match self.reason.get().copied() {
            Some(ErrorCode::Unauthenticated) => unauthenticated(),
            Some(ErrorCode::Blocked) => ApiError::new(ErrorCode::Blocked, "来源 IP 处于封禁期"),
            _ => offline(),
        }
    }
}

#[derive(Clone)]
struct Endpoint {
    ip: IpAddr,
    port: u16,
    closing: CancellationToken,
}

impl Endpoint {
    fn new(ip: ClientIp, port: LocalPort, closing: PortClosing) -> Self {
        Self {
            ip: ip.0.to_canonical(),
            port: port.0,
            closing: closing.0,
        }
    }
}

impl Registry {
    fn remove(&mut self, id: &str, reason: ErrorCode) {
        if let Some(entry) = self.sessions.remove(id) {
            if let Some(token) = entry.token {
                self.tokens.remove(&token);
            }
            entry.relay.stop(reason);
        }
    }

    fn revoke(&mut self, predicate: impl Fn(&Entry) -> bool, reason: ErrorCode) {
        let ids: Vec<_> = self
            .sessions
            .iter()
            .filter(|(_, entry)| predicate(entry))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            self.remove(id, reason);
        }
    }
}

struct Lease {
    relays: Relays,
    relay: Arc<Relay>,
    armed: bool,
}

impl Lease {
    fn relay(&self) -> &Relay {
        &self.relay
    }

    fn mark_paired(&self) -> bool {
        let mut registry = self.relays.registry.lock().unwrap();
        let Some(entry) = registry.sessions.get_mut(&self.relay.id) else {
            return false;
        };
        if entry
            .endpoints()
            .any(|endpoint| endpoint.closing.is_cancelled())
        {
            return false;
        }
        entry.paired = true;
        true
    }

    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.armed {
            self.relays
                .registry
                .lock()
                .unwrap()
                .remove(&self.relay.id, ErrorCode::NodeOffline);
        }
    }
}

impl Relays {
    pub(super) fn disconnect_node(&self, node_id: i64) {
        let mut registry = self.registry.lock().unwrap();
        registry.revoke(
            |entry| entry.relay.node_id == node_id,
            ErrorCode::NodeOffline,
        );
        registry.revoke_nat(
            |entry| entry.session.node_id == node_id,
            ErrorCode::NodeOffline,
        );
        registry.revoke_mcp(
            |entry| entry.session.node_id == node_id,
            ErrorCode::NodeOffline,
        );
    }

    pub(super) fn disconnect_ips(&self, ips: &[IpAddr]) {
        let mut registry = self.registry.lock().unwrap();
        registry.revoke(
            |entry| entry.endpoints().any(|endpoint| ips.contains(&endpoint.ip)),
            ErrorCode::Blocked,
        );
        registry.revoke_nat(
            |entry| entry.endpoints().any(|endpoint| ips.contains(&endpoint.ip)),
            ErrorCode::Blocked,
        );
        registry.revoke_mcp(
            |entry| entry.endpoints().any(|endpoint| ips.contains(&endpoint.ip)),
            ErrorCode::Blocked,
        );
    }

    pub(super) fn disconnect_port(&self, port: u16) {
        let mut registry = self.registry.lock().unwrap();
        registry.revoke(
            |entry| entry.endpoints().any(|endpoint| endpoint.port == port),
            ErrorCode::NodeOffline,
        );
        registry.revoke_nat(
            |entry| entry.endpoints().any(|endpoint| endpoint.port == port),
            ErrorCode::NodeOffline,
        );
        registry.revoke_mcp(
            |entry| entry.endpoints().any(|endpoint| endpoint.port == port),
            ErrorCode::NodeOffline,
        );
    }

    pub(super) fn revoke_login(&self, hash: &str) {
        self.registry.lock().unwrap().revoke(
            |entry| entry.logins().any(|login| matches!(login, ApiAuth::Session(session) if session.session.token_hash == hash)),
            ErrorCode::Unauthenticated,
        );
    }

    pub(super) fn revoke_api_token(&self, id: i64) {
        let mut registry = self.registry.lock().unwrap();
        registry.revoke_mcp(
            |entry| entry.session.login.id == id,
            ErrorCode::Unauthenticated,
        );
        registry.revoke(
            |entry| {
                entry
                    .logins()
                    .any(|login| login.token().is_some_and(|token| token.id == id))
            },
            ErrorCode::Unauthenticated,
        );
    }

    pub(super) fn revoke_user(&self, user: i64) {
        let mut registry = self.registry.lock().unwrap();
        registry.revoke_mcp(
            |entry| entry.session.login.user.id == user,
            ErrorCode::Unauthenticated,
        );
        registry.revoke(
            |entry| entry.relay.creator.user().id == user,
            ErrorCode::Unauthenticated,
        );
    }

    pub(super) fn stop(&self) {
        let mut registry = self.registry.lock().unwrap();
        registry.stopped = true;
        registry.revoke(|_| true, ErrorCode::NodeOffline);
        registry.revoke_nat(|_| true, ErrorCode::NodeOffline);
        registry.revoke_mcp(|_| true, ErrorCode::NodeOffline);
        self.tasks.close();
    }

    pub(super) async fn wait(&self) {
        self.tasks.wait().await;
    }

    pub(super) fn stream_error(&self, node: i64, connection: u64, error: StreamError) {
        let mut registry = self.registry.lock().unwrap();
        if registry.mcp_error(node, connection, &error)
            || registry.nat_error(node, connection, &error)
        {
            return;
        }
        let Some(id) = registry.tokens.get(&error.token).cloned() else {
            return;
        };
        let entry = &registry.sessions[&id];
        if entry.relay.node_id == node && entry.relay.connection == connection {
            registry.tokens.remove(&error.token);
            let entry = registry.sessions.get_mut(&id).unwrap();
            entry.token = None;
            let _ = entry.ready.take().unwrap().send(Err(error));
        }
    }
}

impl Entry {
    fn endpoints(&self) -> impl Iterator<Item = &Endpoint> {
        (!self.paired)
            .then_some(&self.relay.create_endpoint)
            .into_iter()
            .chain(self.node_endpoint.iter())
            .chain(self.browser_endpoint.iter())
    }

    fn logins(&self) -> impl Iterator<Item = &ApiAuth> {
        std::iter::once(&self.relay.creator).chain(self.browser_login.iter())
    }
}

fn offline() -> ApiError {
    ApiError::new(ErrorCode::NodeOffline, "节点不在线")
}

fn timed_out() -> ApiError {
    ApiError::new(ErrorCode::NodeTimeout, "等待节点响应超时")
}

fn unauthenticated() -> ApiError {
    ApiError::new(ErrorCode::Unauthenticated, "未登录或会话已过期")
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "转发会话不存在")
}

fn database_error(error: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    tracing::error!(%error, "转发会话查询失败");
    ApiError::new(ErrorCode::Internal, "主控内部错误")
}

fn command_error(error: CommandError) -> ApiError {
    match error {
        CommandError::NodeOffline | CommandError::SendFailed => offline(),
        CommandError::ProtocolMismatch => {
            ApiError::new(ErrorCode::NodeUnsupported, "节点协议版本不一致")
        }
        CommandError::Timeout => timed_out(),
        CommandError::InvalidDirection | CommandError::FrameTooLarge => {
            tracing::error!(%error, "转发指令发送失败");
            ApiError::new(ErrorCode::Internal, "发送节点指令失败")
        }
    }
}

fn stream_error(error: StreamError) -> ApiError {
    match StreamErrorCode::try_from(error.code) {
        Ok(StreamErrorCode::StreamErrorDisabled) => {
            ApiError::new(ErrorCode::NodeDisabled, "节点已禁用该操作")
        }
        Ok(StreamErrorCode::StreamErrorUnsupported) => {
            ApiError::new(ErrorCode::NodeUnsupported, "节点不支持该操作")
        }
        _ => {
            let mut response = ApiError::new(ErrorCode::UpstreamFailed, "节点建立数据连接失败");
            response.detail = Some(error.detail);
            response
        }
    }
}

fn dimensions(value: &Value) -> Result<(u32, u32), ApiError> {
    if !value.is_object() {
        return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象"));
    }
    let mut fields = BTreeMap::new();
    let mut parse = |name: &str| {
        let result = value
            .get(name)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0);
        if result.is_none() {
            fields.insert(
                name.to_owned(),
                if value.get(name).is_none() {
                    "required"
                } else {
                    "invalid"
                }
                .into(),
            );
        }
        result
    };
    match (parse("cols"), parse("rows")) {
        (Some(cols), Some(rows)) => Ok((cols, rows)),
        _ => Err(ApiError::validation("请检查请求字段", fields)),
    }
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/servers/{id}/terminal",
            post(create_terminal).layer(Extension(TokenAccess(&["pikalot:server:exec"]))),
        )
        .route(
            "/api/v1/servers/{id}/files",
            post(create_files).layer(Extension(TokenAccess(&[
                "pikalot:server:read",
                "pikalot:server:write",
                "pikalot:server:delete",
            ]))),
        )
        .route(
            "/api/v1/terminal/{id}/ws",
            get(browser_terminal).layer(Extension(TokenAccess(&["pikalot:server:exec"]))),
        )
        .route(
            "/api/v1/files/{id}/ws",
            get(browser_files).layer(Extension(TokenAccess(&[
                "pikalot:server:read",
                "pikalot:server:write",
                "pikalot:server:delete",
            ]))),
        )
}

#[derive(Clone)]
pub(super) struct RequestContext {
    auth: AuthContext,
    hub: AgentHub,
    endpoint: Endpoint,
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for RequestContext {
    type Rejection = axum::response::Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let Extension(auth) = Extension::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let Extension(hub) = Extension::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let Extension(ip) = Extension::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let Extension(port) = Extension::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let Extension(closing) = Extension::from_request_parts(parts, state)
            .await
            .map_err(IntoResponse::into_response)?;
        Ok(Self {
            auth,
            hub,
            endpoint: Endpoint::new(ip, port, closing),
        })
    }
}

async fn create_terminal(
    auth: ApiAuth,
    Path(id): Path<String>,
    ctx: RequestContext,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let (cols, rows) = dimensions(&value)?;
    create(ctx, auth, id, StreamKind::Terminal, Some((cols, rows))).await
}

async fn create_files(
    auth: ApiAuth,
    Path(id): Path<String>,
    ctx: RequestContext,
) -> Result<Response, ApiError> {
    create(ctx, auth, id, StreamKind::File, None).await
}

async fn create(
    ctx: RequestContext,
    auth: ApiAuth,
    id: String,
    kind: StreamKind,
    size: Option<(u32, u32)>,
) -> Result<Response, ApiError> {
    let node_missing = || ApiError::new(ErrorCode::NotFound, "节点不存在");
    let node_id: i64 = id
        .parse()
        .ok()
        .filter(|&id| id > 0)
        .ok_or_else(node_missing)?;
    auth.require_nodes(&[node_id])?;
    let supports_terminal: bool = ctx
        .auth
        .database()
        .read(move |db| {
            Ok(db
                .query_row(
                    "SELECT supports_terminal FROM nodes WHERE id = ?1",
                    [node_id],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
        .map_err(database_error)?
        .ok_or_else(node_missing)?;
    let connection = check_remote_node(
        &ctx.hub,
        node_id,
        || false,
        || kind != StreamKind::Terminal || supports_terminal,
    )?;
    let relays = ctx.hub.relays().clone();
    let token = account::random_token_hex().map_err(database_error)?;
    let id = format!("s-{}", account::random_token_hex().map_err(database_error)?);
    let (ready, result) = oneshot::channel();
    let (browser, pairing) = oneshot::channel();
    let (posted, returned) = oneshot::channel();
    let relay = Arc::new(Relay {
        id,
        node_id,
        connection,
        kind,
        creator: auth,
        create_endpoint: ctx.endpoint,
        stopped: CancellationToken::new(),
        reason: OnceLock::new(),
    });
    let deadline = Instant::now() + relays.node_wait;
    {
        let mut registry = relays.registry.lock().unwrap();
        if registry.stopped || relay.create_endpoint.closing.is_cancelled() {
            return Err(offline());
        }
        if registry.tokens.contains_key(&token) || registry.sessions.contains_key(&relay.id) {
            return Err(ApiError::new(ErrorCode::Internal, "创建转发会话失败"));
        }
        registry.tokens.insert(token.clone(), relay.id.clone());
        registry.sessions.insert(
            relay.id.clone(),
            Entry {
                relay: relay.clone(),
                token: Some(token.clone()),
                token_deadline: Instant::now() + relays.token_ttl,
                ready: Some(ready),
                browser: Some(browser),
                browser_deadline: None,
                paired: false,
                admission: Some(NodeAdmission { pairing, returned }),
                node_endpoint: None,
                browser_endpoint: None,
                browser_login: None,
            },
        );
    }
    let lease = Lease {
        relays: relays.clone(),
        relay: relay.clone(),
        armed: true,
    };
    let (cols, rows) = size.unzip();
    let open = OpenStream {
        token,
        kind: kind.into(),
        cols,
        rows,
        local_address: None,
    };
    // 先登记再复查，覆盖认证读与提交后回收回调之间的间隔。
    tokio::select! {
        biased;
        () = relay.stopped.cancelled() => return Err(relay.error()),
        () = relay.create_endpoint.closing.cancelled() => return Err(offline()),
        result = timeout_at(deadline, async {
            check(&ctx.auth, ClientIp(relay.create_endpoint.ip)).await?;
            let expiry = verify_login(&ctx.auth, &relay.creator).await?;
            tokio::select! {
                biased;
                () = watch_login_after(&ctx.auth, &relay.creator, expiry) => Err(unauthenticated()),
                result = async {
                    ctx.hub.send_open_stream(node_id, connection, open).await.map_err(command_error)?;
                    result.await.map_err(|_| relay.error())?.map_err(stream_error)
                } => result,
            }
        }) => result.map_err(|_| timed_out())??,
    }
    let browser_deadline = Instant::now() + relays.browser_wait;
    {
        let mut registry = relays.registry.lock().unwrap();
        let entry = registry
            .sessions
            .get_mut(&relay.id)
            .ok_or_else(|| relay.error())?;
        entry.browser_deadline = Some(browser_deadline);
    }
    posted.send(browser_deadline).map_err(|_| relay.error())?;
    lease.disarm();
    Ok(ok_data(json!({ "session_id": relay.id })))
}

async fn verify_login(auth: &AuthContext, login: &ApiAuth) -> Result<Option<i64>, ApiError> {
    match login {
        ApiAuth::Session(session) => account::admin_session_expiry(
            auth.database(),
            session.session.token_hash.clone(),
            session.user().id,
        )
        .await
        .map_err(database_error)?
        .filter(|&expires| expires > auth.now_ms())
        .map(Some)
        .ok_or_else(unauthenticated),
        ApiAuth::Token(token) => api_token::active_expiry(auth.database(), token, auth.now_ms())
            .await
            .map_err(database_error)?
            .ok_or_else(unauthenticated),
    }
}

fn same_login(left: &ApiAuth, right: &ApiAuth) -> bool {
    match (left, right) {
        (ApiAuth::Session(left), ApiAuth::Session(right)) => {
            left.session.token_hash == right.session.token_hash
        }
        (ApiAuth::Token(left), ApiAuth::Token(right)) => {
            left.id == right.id && left.token_hash == right.token_hash
        }
        _ => false,
    }
}

struct NodeAdmission {
    pairing: oneshot::Receiver<Browser>,
    returned: oneshot::Receiver<Instant>,
}

struct Browser {
    socket: WebSocket,
    endpoint: Endpoint,
    login: ApiAuth,
}

pub(super) async fn node_ws(
    ws: WebSocketUpgrade,
    Path(token): Path<String>,
    ctx: RequestContext,
) -> Result<Response, ApiError> {
    let relays = ctx.hub.relays().clone();
    let is_nat = relays.registry.lock().unwrap().nats.contains_key(&token);
    if is_nat {
        return relays.accept_nat(ctx, token, ws).await;
    }
    let is_mcp = relays.registry.lock().unwrap().mcps.contains_key(&token);
    if is_mcp {
        return relays.accept_mcp(ctx, token, ws).await;
    }
    let (lease, ready, admission, task) = {
        let mut registry = relays.registry.lock().unwrap();
        let id = registry.tokens.get(&token).ok_or_else(not_found)?.clone();
        let entry = registry.sessions.get_mut(&id).unwrap();
        if Instant::now() >= entry.token_deadline || ctx.endpoint.closing.is_cancelled() {
            return Err(not_found());
        }
        entry.node_endpoint = Some(ctx.endpoint.clone());
        entry.token = None;
        let lease = Lease {
            relays: relays.clone(),
            relay: entry.relay.clone(),
            armed: true,
        };
        let ready = entry.ready.take().unwrap();
        let admission = entry.admission.take().unwrap();
        registry.tokens.remove(&token);
        (lease, ready, admission, relays.tasks.token())
    };
    // 登记数据连接地址后复查，避免漏掉握手期间提交的封禁。
    check(&ctx.auth, ClientIp(ctx.endpoint.ip)).await?;
    if lease.relay.stopped.is_cancelled() || ctx.endpoint.closing.is_cancelled() {
        return Err(not_found());
    }
    let message_limit = if lease.relay.kind == StreamKind::File {
        FILE_TEXT_LIMIT
    } else {
        FRAME_LIMIT
    };
    Ok(ws
        .max_frame_size(message_limit)
        .max_message_size(message_limit)
        .on_upgrade(move |socket| async move {
            let _task = task;
            let lease = lease;
            let auth = ctx.auth;
            let mut socket = socket;
            let relay = lease.relay();
            tokio::select! {
                biased;
                () = relay.stopped.cancelled() => {}
                () = ctx.endpoint.closing.cancelled() => {}
                () = watch_login(&auth, &relay.creator) => {
                    relay.stop(ErrorCode::Unauthenticated);
                }
                () = async {
                    if !relay.create_endpoint.closing.is_cancelled() && ready.send(Ok(())).is_ok() {
                        wait_for_browser(&mut socket, admission, &auth, &lease).await;
                    }
                } => {}
            }
            let _ = socket.send(Message::Close(None)).now_or_never();
        }))
}

async fn browser_terminal(
    auth: ApiAuth,
    headers: HeaderMap,
    Extension(https): Extension<IsHttps>,
    Path(id): Path<String>,
    ctx: RequestContext,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    browser_ws(auth, headers, https, id, ctx, ws, StreamKind::Terminal).await
}

async fn browser_files(
    auth: ApiAuth,
    headers: HeaderMap,
    Extension(https): Extension<IsHttps>,
    Path(id): Path<String>,
    ctx: RequestContext,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    browser_ws(auth, headers, https, id, ctx, ws, StreamKind::File).await
}

async fn browser_ws(
    auth: ApiAuth,
    headers: HeaderMap,
    https: IsHttps,
    id: String,
    ctx: RequestContext,
    ws: WebSocketUpgrade,
    kind: StreamKind,
) -> Result<Response, ApiError> {
    if !same_origin(&headers, https) {
        return Err(ApiError::new(ErrorCode::Forbidden, "WebSocket 来源不匹配"));
    }
    let relays = ctx.hub.relays().clone();
    let login = auth;
    let (lease, browser, task) = {
        let mut registry = relays.registry.lock().unwrap();
        let entry = registry.sessions.get_mut(&id).ok_or_else(not_found)?;
        if entry.relay.creator.user().id != login.user().id
            || entry.relay.kind != kind
            || entry
                .browser_deadline
                .is_none_or(|deadline| Instant::now() >= deadline)
            || entry
                .endpoints()
                .any(|endpoint| endpoint.closing.is_cancelled())
            || ctx.endpoint.closing.is_cancelled()
        {
            return Err(not_found());
        }
        login.require_nodes(&[entry.relay.node_id])?;
        let browser = entry.browser.take().ok_or_else(not_found)?;
        entry.browser_endpoint = Some(ctx.endpoint.clone());
        entry.browser_login = Some(login.clone());
        let lease = Lease {
            relays: relays.clone(),
            relay: entry.relay.clone(),
            armed: true,
        };
        (lease, browser, relays.tasks.token())
    };
    check(&ctx.auth, ClientIp(ctx.endpoint.ip)).await?;
    verify_login(&ctx.auth, &lease.relay.creator).await?;
    if !same_login(&login, &lease.relay.creator) {
        verify_login(&ctx.auth, &login).await?;
    }
    if lease.relay.stopped.is_cancelled() || ctx.endpoint.closing.is_cancelled() {
        return Err(not_found());
    }
    Ok(ws
        .max_frame_size(FRAME_LIMIT)
        .max_message_size(FRAME_LIMIT)
        .on_upgrade(move |socket| async move {
            let _task = task;
            let endpoint = ctx.endpoint;
            if !lease.relay.stopped.is_cancelled()
                && !endpoint.closing.is_cancelled()
                && browser
                    .send(Browser {
                        socket,
                        endpoint,
                        login,
                    })
                    .is_ok()
            {
                lease.disarm();
            }
        }))
}

fn same_origin(headers: &HeaderMap, https: IsHttps) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<Uri>().ok())
    else {
        return false;
    };
    if origins.next().is_some() || origin.path() != "/" || origin.query().is_some() {
        return false;
    }
    let scheme_port = match origin.scheme_str() {
        Some("http") if !https.0 => 80,
        Some("https") if https.0 => 443,
        _ => return false,
    };
    let Some(authority) = origin.authority() else {
        return false;
    };
    let mut hosts = headers.get_all(header::HOST).iter();
    let Some(host) = hosts
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<Authority>().ok())
    else {
        return false;
    };
    let origin_port = port_or_default(authority, scheme_port);
    hosts.next().is_none()
        && !authority.as_str().contains('@')
        && !host.as_str().contains('@')
        && authority.host().eq_ignore_ascii_case(host.host())
        && origin_port.is_some()
        && origin_port == port_or_default(&host, if https.0 { 443 } else { 80 })
}

fn port_or_default(authority: &Authority, default_port: u16) -> Option<u16> {
    if authority.as_str() == authority.host() {
        Some(default_port)
    } else {
        authority.port_u16()
    }
}

async fn watch_login(auth: &AuthContext, login: &ApiAuth) {
    if let Ok(expiry) = verify_login(auth, login).await {
        watch_login_after(auth, login, expiry).await;
    }
}

async fn watch_login_after(auth: &AuthContext, login: &ApiAuth, mut expiry: Option<i64>) {
    loop {
        let remaining = expiry
            .map(|expires| {
                Duration::from_millis(expires.saturating_sub(auth.now_ms()).max(0) as u64)
            })
            .unwrap_or(AUTH_CHECK_INTERVAL);
        sleep(remaining.min(AUTH_CHECK_INTERVAL)).await;
        let Ok(current_expiry) = verify_login(auth, login).await else {
            return;
        };
        expiry = current_expiry;
    }
}

async fn wait_for_browser(
    node: &mut WebSocket,
    admission: NodeAdmission,
    auth: &AuthContext,
    lease: &Lease,
) {
    let creator = &lease.relay.creator;
    let NodeAdmission {
        mut pairing,
        returned,
    } = admission;
    let wait = async move {
        let deadline = returned.await.ok()?;
        timeout_at(deadline, &mut pairing).await.ok()?.ok()
    };
    tokio::pin!(wait);
    let mut first = None;
    let mut browser = loop {
        tokio::select! {
            biased;
            () = lease.relay.create_endpoint.closing.cancelled() => return,
            paired = &mut wait => {
                let Some(browser) = paired else { return };
                break browser;
            }
            frame = node.next(), if first.is_none() => match frame.and_then(node_message) {
                Some(frame @ (Message::Text(_) | Message::Binary(_))) => first = Some(frame),
                Some(Message::Ping(_) | Message::Pong(_)) => {}
                Some(Message::Close(_)) | None => return,
            },
        }
    };
    if !lease.mark_paired() {
        return;
    }
    tokio::select! {
        biased;
        () = browser.endpoint.closing.cancelled() => {}
        () = watch_login(auth, &browser.login), if !same_login(&browser.login, creator) => {}
        () = forward(node, &mut browser.socket, first) => {}
    }
    let _ = browser.socket.send(Message::Close(None)).now_or_never();
}

fn node_message(frame: Result<Message, axum::Error>) -> Option<Message> {
    // 文件 WebSocket 用文本上限解码完整消息，二进制块另按 1 MiB 检查。
    let frame = frame.ok()?;
    match &frame {
        Message::Binary(bytes) if bytes.len() > FRAME_LIMIT => None,
        _ => Some(frame),
    }
}

async fn forward(node: &mut WebSocket, browser: &mut WebSocket, first: Option<Message>) {
    let (node_out, node_in) = node.split();
    let (browser_out, browser_in) = browser.split();
    tokio::select! {
        () = pump(node_in.map(node_message), browser_out, first) => {}
        () = pump(browser_in.map(Result::ok), node_out, None) => {}
    }
}

async fn pump(
    mut input: impl Stream<Item = Option<Message>> + Unpin,
    mut output: impl Sink<Message, Error = axum::Error> + Unpin,
    first: Option<Message>,
) {
    if let Some(frame) = first {
        if output.send(frame).await.is_err() {
            return;
        }
    }
    while let Some(Some(frame)) = input.next().await {
        match frame {
            Message::Binary(_) | Message::Text(_) => {
                if output.send(frame).await.is_err() {
                    return;
                }
            }
            Message::Close(_) => return,
            Message::Ping(_) | Message::Pong(_) => {}
        }
    }
}

#[cfg(test)]
mod tests;
