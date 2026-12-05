mod fs;
pub(super) mod logging;
mod tickets;
mod tools;

use super::{
    account::{ApiAuth, AuthContext},
    agent::AgentHub,
    http::{ApiError, ClientIp, ErrorCode, IsHttps},
    task_runner::TaskRunner,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Extension, Request},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use pikalot_core::{
    api_token::{self, AuthenticatedToken},
    mcp_audit,
    settings::p5,
};
use rmcp::{
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
        PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        session::never::NeverSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ErrorData, RoleServer, ServerHandler,
};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, oneshot, OwnedSemaphorePermit, Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

const REQUEST_LIMIT: usize = 8 * 1024 * 1024;
const MAX_INFLIGHT: usize = 128;

#[derive(Clone)]
pub(super) struct McpContext(Arc<Inner>);

struct Inner {
    auth: AuthContext,
    hub: AgentHub,
    runner: TaskRunner,
    state: Mutex<State>,
    slots: Arc<Semaphore>,
    file_slots: Arc<Semaphore>,
    jobs: TaskTracker,
    revoked: broadcast::Sender<i64>,
}

struct State {
    enabled: bool,
    stopped: bool,
    generation: CancellationToken,
    rates: HashMap<i64, VecDeque<i64>>,
    tickets: tickets::Tickets,
}

impl McpContext {
    pub(super) fn new(auth: AuthContext, hub: AgentHub, runner: TaskRunner, enabled: bool) -> Self {
        let (revoked, _) = broadcast::channel(256);
        Self(Arc::new(Inner {
            auth,
            hub,
            runner,
            state: Mutex::new(State {
                enabled,
                stopped: false,
                generation: CancellationToken::new(),
                rates: HashMap::new(),
                tickets: tickets::Tickets::default(),
            }),
            slots: Arc::new(Semaphore::new(MAX_INFLIGHT)),
            file_slots: Arc::new(Semaphore::new(32)),
            jobs: TaskTracker::new(),
            revoked,
        }))
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        let mut state = self.0.state.lock().unwrap();
        if state.enabled == enabled || state.stopped {
            return;
        }
        state.generation.cancel();
        state.tickets.clear();
        state.generation = CancellationToken::new();
        state.enabled = enabled;
    }

    pub(super) fn revoke_token(&self, id: i64) {
        self.0.state.lock().unwrap().tickets.revoke(id);
        self.0.hub.relays().revoke_api_token(id);
        let _ = self.0.revoked.send(id);
    }

    fn admission(&self, token: i64, now: i64) -> Result<CancellationToken, i64> {
        let mut state = self.0.state.lock().unwrap();
        if !state.enabled || state.stopped {
            return Err(-32002);
        }
        state.rates.retain(|_, times| {
            while times
                .front()
                .is_some_and(|time| now.saturating_sub(*time) >= 60_000)
            {
                times.pop_front();
            }
            !times.is_empty()
        });
        let times = state.rates.entry(token).or_default();
        if times.len() >= 120
            || times
                .iter()
                .rev()
                .take_while(|time| now.saturating_sub(**time) < 1000)
                .count()
                >= 10
        {
            return Err(-32029);
        }
        times.push_back(now);
        Ok(state.generation.clone())
    }

    async fn invalidated(&self, token: &AuthenticatedToken, mut revoked: broadcast::Receiver<i64>) {
        loop {
            match api_token::active_expiry(self.0.auth.database(), token, self.0.auth.now_ms())
                .await
            {
                Ok(Some(_)) => (),
                _ => return,
            }
            tokio::select! {
                event = revoked.recv() => match event {
                    Ok(id) if id != token.id => (),
                    Err(broadcast::error::RecvError::Lagged(_)) => (),
                    _ => return,
                },
                () = tokio::time::sleep(Duration::from_secs(1)) => (),
            }
        }
    }

    pub(super) fn stop(&self) {
        let mut state = self.0.state.lock().unwrap();
        state.stopped = true;
        state.enabled = false;
        state.tickets.clear();
        state.generation.cancel();
    }

    pub(super) async fn wait(&self) {
        {
            let _state = self.0.state.lock().unwrap();
            self.0.jobs.close();
        }
        self.0.jobs.wait().await;
    }
}

#[derive(Clone)]
struct Handler {
    context: McpContext,
    token: AuthenticatedToken,
    ip: IpAddr,
    base: String,
    relay: super::relay::RequestContext,
    generation: CancellationToken,
    request_stop: CancellationToken,
    _permit: Arc<OwnedSemaphorePermit>,
}

impl Handler {
    async fn invoke(
        &self,
        request: CallToolRequestParams,
        cancelled: CancellationToken,
    ) -> CallToolResult {
        let instance = self.clone();
        let (sent, returned) = oneshot::channel();
        {
            let _state = self.context.0.state.lock().unwrap();
            if self.context.0.jobs.is_closed() {
                return failed(ToolError::new("CONFLICT", "MCP已停止"));
            }
            self.context.0.jobs.spawn(async move {
                let started = Instant::now();
                let created_at = instance.context.0.auth.now_ms();
                let args = Value::Object(request.arguments.clone().unwrap_or_default());
                let name = tools::known_name(request.name.as_ref());
                let node_id = args.get("server_id").and_then(Value::as_i64).filter(|&id| id > 0);
                let digest = pikalot_core::account::hash_token(&args.to_string());
                let summary = json!({
                    "tool": name, "server_id": node_id,
                    "argument_count": args.as_object().map_or(0, |map| map.len()),
                    "command_bytes": args.get("command").and_then(Value::as_str).map(str::len),
                    "path_bytes": args.get("path").and_then(Value::as_str).map(str::len),
                    "content_bytes": args.get("content").and_then(Value::as_str).map(str::len),
                }).to_string();
                let revoked = instance.context.0.revoked.subscribe();
                let valid = api_token::active_expiry(instance.context.0.auth.database(), &instance.token, instance.context.0.auth.now_ms()).await;
                let result = if !matches!(valid, Ok(Some(_))) {
                    Err(ToolError::new("UNAUTHENTICATED", "令牌已失效"))
                } else { tokio::select! {
                    biased;
                    () = instance.generation.cancelled() => Err(ToolError::new("CONFLICT", "MCP已关闭")),
                    () = instance.request_stop.cancelled() => Err(ToolError::new("CONFLICT", "请求已取消")),
                    () = cancelled.cancelled() => Err(ToolError::new("CONFLICT", "请求已取消")),
                    () = instance.context.invalidated(&instance.token, revoked) => Err(ToolError::new("UNAUTHENTICATED", "令牌已失效")),
                    result = tools::call(&instance, request.name.as_ref(), args) => result,
                }};
                let error = match &result {
                    Ok(output) => output.error,
                    Err(error) => Some(*error),
                };
                let record = mcp_audit::Record {
                    created_at,
                    user_id: instance.token.user.id, token_id: instance.token.id,
                    tool: name.into(), node_id, args_sha256: digest, args_summary: summary,
                    error: error.map(|error| (error.code.into(), error.message.into())),
                    duration_ms: started.elapsed().as_millis().min(i64::MAX as u128) as i64,
                    ip: instance.ip.to_string(),
                };
                if mcp_audit::append(instance.context.0.auth.database(), record).await.is_err() {
                    tracing::warn!(token_id = instance.token.id, tool = name, "MCP审计写入失败");
                }
                let response = match result {
                    Ok(output) => {
                        let mut response = CallToolResult::success(vec![ContentBlock::text(output.value.to_string())]);
                        response.is_error = Some(output.error.is_some());
                        if output.value.is_object() {
                            response.structured_content = Some(output.value);
                        }
                        response
                    },
                    Err(error) => failed(error),
                };
                let _ = sent.send(response);
            });
        }
        returned
            .await
            .unwrap_or_else(|_| failed(ToolError::new("INTERNAL", "工具执行失败")))
    }
}

impl ServerHandler for Handler {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Owned(vec![ProtocolVersion::V_2025_11_25])
    }

    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::V_2025_11_25);
        info.server_info.name = "Pikalot-Monitor".into();
        info.server_info.version = env!("CARGO_PKG_VERSION").into();
        info
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools::list(&self.token)))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        Ok(CallToolResponse::Complete(
            self.invoke(request, context.ct).await,
        ))
    }
}

#[derive(Clone, Copy, Debug)]
struct ToolError {
    code: &'static str,
    message: &'static str,
}
impl ToolError {
    fn new(code: &'static str, message: &'static str) -> Self {
        Self { code, message }
    }
}
struct Output {
    value: Value,
    error: Option<ToolError>,
}
impl Output {
    fn success(value: Value) -> Self {
        Self { value, error: None }
    }
}
fn failed(error: ToolError) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(
        json!({"code":error.code,"message":error.message}).to_string(),
    )])
}

fn rpc_error(id: Value, code: i64, status: StatusCode) -> Response {
    let (message, detail) = match code {
        -32002 => ("MCP已关闭", "MCP_DISABLED"),
        -32029 => ("请求过于频繁", "RATE_LIMITED"),
        -32601 => ("不支持的方法", "METHOD_NOT_FOUND"),
        -32700 => ("JSON无法解析", "BAD_REQUEST"),
        _ => ("请求无效", "BAD_REQUEST"),
    };
    (status, Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message,"data":{"code":detail}}}))).into_response()
}

async fn origin(
    context: &McpContext,
    headers: &HeaderMap,
    https: bool,
) -> Result<String, ApiError> {
    let bad = || ApiError::new(ErrorCode::Forbidden, "MCP入口不允许");
    let mut hosts = headers.get_all(header::HOST).iter();
    let authority = hosts
        .next()
        .and_then(|value| value.to_str().ok())
        .ok_or_else(bad)?;
    if hosts.next().is_some() {
        return Err(bad());
    }
    let host = p5::host_from_authority(authority).ok_or_else(bad)?;
    let protected = context
        .0
        .auth
        .database()
        .read(p5::protected_hosts)
        .await
        .map_err(|_| ApiError::new(ErrorCode::Internal, "读取MCP入口失败"))?;
    let loopback = host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if !loopback && !protected.contains(&host) {
        return Err(bad());
    }
    let scheme = if https { "https" } else { "http" };
    let base = reqwest::Url::parse(&format!("{scheme}://{authority}")).map_err(|_| bad())?;
    let mut origins = headers.get_all(header::ORIGIN).iter();
    if let Some(value) = origins.next() {
        if origins.next().is_some() {
            return Err(bad());
        }
        let value = value.to_str().map_err(|_| bad())?;
        let source = reqwest::Url::parse(value).map_err(|_| bad())?;
        if source.path() != "/"
            || source.query().is_some()
            || source.fragment().is_some()
            || !source.username().is_empty()
            || source.password().is_some()
            || source.origin() != base.origin()
        {
            return Err(bad());
        }
    }
    Ok(base.as_str().trim_end_matches('/').to_owned())
}

async fn endpoint(
    Extension(context): Extension<McpContext>,
    Extension(ip): Extension<ClientIp>,
    Extension(https): Extension<IsHttps>,
    relay: super::relay::RequestContext,
    request: Request,
) -> Result<Response, ApiError> {
    let (mut parts, body) = request.into_parts();
    let token = ApiAuth::authenticate_token(&parts).await?;
    let base = origin(&context, &parts.headers, https.0).await?;
    let generation = match context.admission(token.id, context.0.auth.now_ms()) {
        Ok(generation) => generation,
        Err(code) => {
            return Ok(rpc_error(
                Value::Null,
                code,
                if code == -32029 {
                    StatusCode::TOO_MANY_REQUESTS
                } else {
                    StatusCode::OK
                },
            ))
        }
    };
    let permit = match context.0.slots.clone().try_acquire_owned() {
        Ok(permit) => Arc::new(permit),
        Err(_) => {
            return Ok(rpc_error(
                Value::Null,
                -32029,
                StatusCode::TOO_MANY_REQUESTS,
            ))
        }
    };
    let bytes = to_bytes(body, REQUEST_LIMIT)
        .await
        .map_err(|_| ApiError::new(ErrorCode::PayloadTooLarge, "请求体超过上限"))?;
    let value: Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) => return Ok(rpc_error(Value::Null, -32700, StatusCode::BAD_REQUEST)),
    };
    let id = value.get("id").cloned().unwrap_or(Value::Null);
    if !value.is_object() || value.get("jsonrpc") != Some(&json!("2.0")) {
        return Ok(rpc_error(id, -32600, StatusCode::BAD_REQUEST));
    }
    let Some(method) = value.get("method").and_then(Value::as_str) else {
        return Ok(rpc_error(id, -32600, StatusCode::BAD_REQUEST));
    };
    if !matches!(
        method,
        "initialize" | "notifications/initialized" | "ping" | "tools/list" | "tools/call"
    ) {
        return Ok(rpc_error(id, -32601, StatusCode::OK));
    }
    if parts
        .headers
        .get("mcp-protocol-version")
        .is_some_and(|value| value != "2025-11-25")
    {
        return Ok(rpc_error(id, -32600, StatusCode::BAD_REQUEST));
    }
    parts.headers.remove(header::AUTHORIZATION);
    parts.headers.remove(header::COOKIE);
    let request_stop = CancellationToken::new();
    let guard = request_stop.clone().drop_guard();
    let handler = Handler {
        context,
        token,
        ip: ip.0,
        base,
        relay,
        generation,
        request_stop: request_stop.clone(),
        _permit: permit.clone(),
    };
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(REQUEST_LIMIT)
        .with_stateless_protocol_metadata_required(false)
        .with_cancellation_token(request_stop)
        .disable_allowed_hosts()
        .disable_allowed_origins();
    let service = StreamableHttpService::new(
        move || Ok(handler.clone()),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let response = service
        .handle(Request::from_parts(parts, Body::from(bytes)))
        .await;
    let (parts, body) = response.into_parts();
    let stream = futures_util::stream::unfold(
        (body.into_data_stream(), guard, permit),
        |(mut stream, guard, permit)| async move {
            stream
                .next()
                .await
                .map(|frame| (frame, (stream, guard, permit)))
        },
    );
    Ok(Response::from_parts(parts, Body::from_stream(stream)))
}

pub(super) fn mount(router: Router) -> Router {
    tickets::mount(router.route("/mcp", post(endpoint)))
}

#[cfg(test)]
mod tests;
