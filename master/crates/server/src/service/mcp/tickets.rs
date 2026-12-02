use super::{fs, origin, Handler, McpContext, ToolError};
use crate::service::{
    http::{ApiError, ErrorCode, IsHttps},
    relay::{McpFile, RequestContext},
};
use axum::{
    body::Body,
    extract::{Extension, Path, Request},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use futures_util::StreamExt;
use pikalot_core::{
    account,
    api_token::{self, AuthenticatedToken, NodeAccess},
    node_management,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;

const TTL_MS: i64 = 5 * 60 * 1000;
const MAX_TICKETS: usize = 1024;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Download,
    Upload,
}

struct Ticket {
    login: AuthenticatedToken,
    node: i64,
    path: String,
    direction: Direction,
    expires_at: i64,
    charge: usize,
}

#[derive(Default)]
pub(super) struct Tickets {
    entries: HashMap<String, Ticket>,
    bytes: usize,
}

impl Tickets {
    fn remove(&mut self, key: &str) -> Option<Ticket> {
        let ticket = self.entries.remove(key)?;
        self.bytes -= ticket.charge;
        Some(ticket)
    }
    fn prune(&mut self, now: i64) {
        self.entries.retain(|_, ticket| {
            if ticket.expires_at <= now {
                self.bytes -= ticket.charge;
                false
            } else {
                true
            }
        });
    }
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
    pub(super) fn revoke(&mut self, token: i64) {
        self.entries.retain(|_, ticket| {
            if ticket.login.id == token {
                self.bytes -= ticket.charge;
                false
            } else {
                true
            }
        });
    }
}

pub(super) fn issue(
    handler: &Handler,
    node: i64,
    mut path: String,
    direction: Direction,
) -> Result<Value, ToolError> {
    let now = handler.context.0.auth.now_ms();
    path.shrink_to_fit();
    let token = &handler.token;
    let node_bytes = match &token.nodes {
        NodeAccess::All => 0,
        NodeAccess::Only(nodes) => nodes.len() * 64,
    };
    let charge = 512
        + path.capacity()
        + token.token_hash.len()
        + token.user.username.len()
        + token
            .scopes
            .iter()
            .map(|scope| scope.len() + std::mem::size_of::<String>())
            .sum::<usize>()
        + node_bytes;
    let mut state = handler.context.0.state.lock().unwrap();
    if !state.enabled || state.stopped || handler.generation.is_cancelled() {
        return Err(ToolError::new("CONFLICT", "MCP已关闭"));
    }
    state.tickets.prune(now);
    if state.tickets.entries.len() >= MAX_TICKETS || charge > MAX_BYTES - state.tickets.bytes {
        return Err(ToolError::new("RATE_LIMITED", "文件票据数量已达上限"));
    }
    let key =
        account::random_token_hex().map_err(|_| ToolError::new("INTERNAL", "创建文件票据失败"))?;
    if state.tickets.entries.contains_key(&key) {
        return Err(ToolError::new("INTERNAL", "创建文件票据失败"));
    }
    let expires_at = now.saturating_add(TTL_MS);
    state.tickets.bytes += charge;
    state.tickets.entries.insert(
        key.clone(),
        Ticket {
            login: token.clone(),
            node,
            path,
            direction,
            expires_at,
            charge,
        },
    );
    let action = match direction {
        Direction::Download => "download",
        Direction::Upload => "upload",
    };
    Ok(json!({"url":format!("{}/mcp/{action}/{key}",handler.base),"expires_at":expires_at}))
}

fn missing() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "文件票据不存在")
}

fn length(headers: &HeaderMap) -> Result<u64, ApiError> {
    let mut values = headers.get_all(header::CONTENT_LENGTH).iter();
    let Some(value) = values.next() else {
        return Err(ApiError::new(
            ErrorCode::LengthRequired,
            "上传必须提供Content-Length",
        ));
    };
    let value = value
        .to_str()
        .ok()
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse().ok());
    match (value, values.next()) {
        (Some(value), None) => Ok(value),
        _ => Err(ApiError::new(ErrorCode::BadRequest, "Content-Length无效")),
    }
}

struct Claimed {
    ticket: Ticket,
    generation: CancellationToken,
    permit: OwnedSemaphorePermit,
    size: Option<u64>,
}

fn claim(
    context: &McpContext,
    key: &str,
    direction: Direction,
    headers: &HeaderMap,
) -> Result<Claimed, ApiError> {
    let mut state = context.0.state.lock().unwrap();
    if !state.enabled || state.stopped {
        return Err(missing());
    }
    state.tickets.prune(context.0.auth.now_ms());
    let ticket = state.tickets.entries.get(key).ok_or_else(missing)?;
    if ticket.direction != direction {
        return Err(missing());
    }
    let size = if direction == Direction::Upload {
        Some(length(headers)?)
    } else {
        None
    };
    let permit = context
        .0
        .file_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::new(ErrorCode::RateLimited, "文件操作数量已达上限"))?;
    Ok(Claimed {
        ticket: state.tickets.remove(key).unwrap(),
        generation: state.generation.clone(),
        permit,
        size,
    })
}

async fn open(
    context: &McpContext,
    relay: RequestContext,
    claimed: Claimed,
) -> Result<(McpFile, String, Option<u64>), ApiError> {
    let ticket = claimed.ticket;
    let active = api_token::active_expiry(
        context.0.auth.database(),
        &ticket.login,
        context.0.auth.now_ms(),
    )
    .await
    .map_err(|_| ApiError::new(ErrorCode::Internal, "读取文件票据失败"))?;
    if active.is_none() || claimed.generation.is_cancelled() {
        return Err(missing());
    }
    if !node_management::is_accessible(context.0.auth.database(), ticket.node, None)
        .await
        .map_err(|_| ApiError::new(ErrorCode::Internal, "读取节点信息失败"))?
    {
        return Err(missing());
    }
    let file = context
        .0
        .hub
        .relays()
        .open_mcp(
            relay,
            ticket.login,
            ticket.node,
            claimed.generation,
            claimed.permit,
        )
        .await?;
    Ok((file, ticket.path, claimed.size))
}

async fn download(
    Extension(context): Extension<McpContext>,
    Extension(https): Extension<IsHttps>,
    Path(key): Path<String>,
    relay: RequestContext,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    origin(&context, &headers, https.0).await?;
    let claimed = claim(&context, &key, Direction::Download, &headers)?;
    let (mut file, path, _) = open(&context, relay, claimed).await?;
    let size = fs::begin_download(&mut file, &path).await?;
    let stream = futures_util::stream::unfold(Some((file, size)), |state| async move {
        let (mut file, mut remaining) = state?;
        match fs::download_chunk(&mut file, &mut remaining).await {
            Ok(Some(bytes)) => Some((Ok(bytes), Some((file, remaining)))),
            Ok(None) => None,
            Err(_) => Some((Err(std::io::Error::other("节点文件传输失败")), None)),
        }
    });
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, size)
        .body(Body::from_stream(stream))
        .unwrap())
}

async fn upload(
    Extension(context): Extension<McpContext>,
    Extension(https): Extension<IsHttps>,
    Path(key): Path<String>,
    relay: RequestContext,
    request: Request,
) -> Result<Response, ApiError> {
    origin(&context, request.headers(), https.0).await?;
    let claimed = claim(&context, &key, Direction::Upload, request.headers())?;
    let (mut file, path, size) = open(&context, relay, claimed).await?;
    let size = size.unwrap();
    fs::begin_upload(&mut file, &path, size).await?;
    let mut remaining = size;
    let mut stream = request.into_body().into_data_stream();
    loop {
        let next = tokio::select! {
            biased;
            () = file.closed() => return Err(fs::upstream()),
            next = stream.next() => next,
        };
        let Some(bytes) = next else { break };
        let bytes = bytes.map_err(|_| ApiError::new(ErrorCode::BadRequest, "上传中断"))?;
        if bytes.len() as u64 > remaining {
            return Err(ApiError::new(ErrorCode::BadRequest, "上传字节数不匹配"));
        }
        remaining -= bytes.len() as u64;
        let mut offset = 0;
        while offset < bytes.len() {
            let end = (offset + fs::CHUNK).min(bytes.len());
            file.send(axum::extract::ws::Message::Binary(bytes.slice(offset..end)))
                .await?;
            offset = end;
        }
    }
    if remaining != 0 {
        return Err(ApiError::new(ErrorCode::BadRequest, "上传字节数不匹配"));
    }
    fs::finish(&mut file).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/mcp/download/{ticket}", get(download))
        .route("/mcp/upload/{ticket}", post(upload))
}
