use super::{tickets, Handler, Output, ToolError};
use crate::service::{
    http::{ApiError, ErrorCode},
    relay::{McpFile, MCP_TEXT_LIMIT},
};
use axum::{body::Bytes, extract::ws::Message};
use base64::{engine::general_purpose::STANDARD, Engine};
use pikalot_core::{account::Role, node_management};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(super) const CHUNK: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Path {
    server_id: i64,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    server_id: i64,
    path: String,
    content: String,
    #[serde(default)]
    encoding: Encoding,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Encoding {
    #[default]
    Utf8,
    Base64,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    name: String,
    #[serde(rename = "type")]
    kind: EntryKind,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum EntryKind {
    File,
    Dir,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Reply {
    List { path: String, entries: Vec<Entry> },
    DownloadBegin { size: u64 },
    Done,
    Error,
}

pub(super) fn upstream() -> ApiError {
    ApiError::new(ErrorCode::UpstreamFailed, "节点文件操作失败")
}

fn invalid() -> ToolError {
    ToolError::new("VALIDATION_FAILED", "文件操作参数无效")
}

fn tool_error(error: ApiError) -> ToolError {
    let (code, message) = match error.code {
        ErrorCode::Unauthenticated => ("UNAUTHENTICATED", "令牌已失效"),
        ErrorCode::Forbidden | ErrorCode::Blocked => ("FORBIDDEN", "文件操作不允许"),
        ErrorCode::NotFound => ("NOT_FOUND", "文件操作已失效"),
        ErrorCode::NodeOffline => ("NODE_OFFLINE", "节点不在线"),
        ErrorCode::NodeDisabled => ("NODE_DISABLED", "节点已禁用命令执行"),
        ErrorCode::NodeUnsupported => ("NODE_UNSUPPORTED", "节点协议不兼容"),
        ErrorCode::NodeTimeout => ("NODE_TIMEOUT", "等待节点连接超时"),
        ErrorCode::RateLimited => ("RATE_LIMITED", "文件操作数量已达上限"),
        ErrorCode::UpstreamFailed => ("UPSTREAM_FAILED", "节点文件操作失败"),
        ErrorCode::PayloadTooLarge => ("PAYLOAD_TOO_LARGE", "文件操作帧超过上限"),
        _ => ("INTERNAL", "文件操作失败"),
    };
    ToolError::new(code, message)
}

async fn validate(handler: &Handler, server_id: i64, path: &str) -> Result<(), ToolError> {
    if handler.token.user.role != Role::Admin || !handler.token.nodes.allows(server_id) {
        return Err(ToolError::new("FORBIDDEN", "令牌权限不足"));
    }
    if server_id <= 0
        || !node_management::is_accessible(handler.context.0.auth.database(), server_id, None)
            .await
            .map_err(|_| ToolError::new("INTERNAL", "读取节点信息失败"))?
    {
        return Err(ToolError::new("NOT_FOUND", "节点不存在"));
    }
    if path.is_empty() || path.contains('\0') {
        return Err(invalid());
    }
    Ok(())
}

async fn open(handler: &Handler, node: i64) -> Result<McpFile, ToolError> {
    let permit = handler
        .context
        .0
        .file_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ToolError::new("RATE_LIMITED", "文件操作数量已达上限"))?;
    handler
        .context
        .0
        .hub
        .relays()
        .open_mcp(
            handler.relay.clone(),
            handler.token.clone(),
            node,
            handler.generation.clone(),
            permit,
        )
        .await
        .map_err(tool_error)
}

async fn operation(file: &mut McpFile, value: Value) -> Result<(), ApiError> {
    let text = value.to_string();
    if text.len() > MCP_TEXT_LIMIT {
        return Err(ApiError::new(
            ErrorCode::PayloadTooLarge,
            "文件操作帧超过上限",
        ));
    }
    file.send(Message::Text(text.into())).await
}

async fn reply(file: &mut McpFile) -> Result<Reply, ApiError> {
    match file.receive().await? {
        Message::Text(text) => serde_json::from_str(&text).map_err(|_| upstream()),
        _ => Err(upstream()),
    }
}

pub(super) async fn begin_download(file: &mut McpFile, path: &str) -> Result<u64, ApiError> {
    operation(file, json!({"op":"download","path":path})).await?;
    match reply(file).await? {
        Reply::DownloadBegin { size } => Ok(size),
        _ => Err(upstream()),
    }
}

pub(super) async fn download_chunk(
    file: &mut McpFile,
    remaining: &mut u64,
) -> Result<Option<Bytes>, ApiError> {
    match file.receive().await? {
        Message::Binary(bytes) if !bytes.is_empty() && bytes.len() as u64 <= *remaining => {
            *remaining -= bytes.len() as u64;
            Ok(Some(bytes))
        }
        Message::Text(text) if *remaining == 0 => match serde_json::from_str::<Reply>(&text) {
            Ok(Reply::Done) => Ok(None),
            _ => Err(upstream()),
        },
        _ => Err(upstream()),
    }
}

pub(super) async fn begin_upload(
    file: &mut McpFile,
    path: &str,
    size: u64,
) -> Result<(), ApiError> {
    operation(file, json!({"op":"upload","path":path,"size":size})).await
}

pub(super) async fn finish(file: &mut McpFile) -> Result<(), ApiError> {
    match reply(file).await? {
        Reply::Done => Ok(()),
        _ => Err(upstream()),
    }
}

pub(super) async fn call(handler: &Handler, name: &str, args: Value) -> Result<Output, ToolError> {
    if name == "fs.write" {
        let Write {
            server_id,
            path,
            content,
            encoding,
        } = serde_json::from_value(args).map_err(|_| invalid())?;
        validate(handler, server_id, &path).await?;
        let bytes = match encoding {
            Encoding::Utf8 => content.into_bytes(),
            Encoding::Base64 => STANDARD.decode(content).map_err(|_| invalid())?,
        };
        let mut file = open(handler, server_id).await?;
        begin_upload(&mut file, &path, bytes.len() as u64)
            .await
            .map_err(tool_error)?;
        for chunk in bytes.chunks(CHUNK) {
            file.send(Message::Binary(Bytes::copy_from_slice(chunk)))
                .await
                .map_err(tool_error)?;
        }
        finish(&mut file).await.map_err(tool_error)?;
        return Ok(Output::success(json!({"size":bytes.len()})));
    }
    let Path { server_id, path } = serde_json::from_value(args).map_err(|_| invalid())?;
    validate(handler, server_id, &path).await?;
    let direction = match name {
        "fs.download_url" => Some(tickets::Direction::Download),
        "fs.upload_url" => Some(tickets::Direction::Upload),
        _ => None,
    };
    if let Some(direction) = direction {
        return tickets::issue(handler, server_id, path, direction).map(Output::success);
    }
    let mut file = open(handler, server_id).await?;
    let value = match name {
        "fs.list" => {
            operation(&mut file, json!({"op":"list","path":path}))
                .await
                .map_err(tool_error)?;
            match reply(&mut file).await.map_err(tool_error)? {
                Reply::List { path, entries } => json!({"path":path,"entries":entries}),
                _ => return Err(tool_error(upstream())),
            }
        }
        "fs.read" => {
            let size = begin_download(&mut file, &path).await.map_err(tool_error)?;
            let limit = size.min(CHUNK as u64) as usize;
            let mut remaining = size;
            let mut bytes = Vec::with_capacity(limit);
            while let Some(chunk) = download_chunk(&mut file, &mut remaining)
                .await
                .map_err(tool_error)?
            {
                let accepted = chunk.len().min(limit - bytes.len());
                bytes.extend_from_slice(&chunk[..accepted]);
                if bytes.len() == limit && size > CHUNK as u64 {
                    break;
                }
            }
            let (content, encoding) = match String::from_utf8(bytes) {
                Ok(content) => (content, "utf8"),
                Err(error) => (STANDARD.encode(error.into_bytes()), "base64"),
            };
            json!({"content":content,"encoding":encoding,"truncated":size > CHUNK as u64})
        }
        "fs.delete" => {
            operation(&mut file, json!({"op":"delete","path":path}))
                .await
                .map_err(tool_error)?;
            finish(&mut file).await.map_err(tool_error)?;
            json!({})
        }
        _ => unreachable!(),
    };
    Ok(Output::success(value))
}
