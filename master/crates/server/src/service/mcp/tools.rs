use super::{fs, Handler, Output, ToolError};
use crate::service::{agent::CommandError, server_management::fill_live_fields};
use pikalot_core::{
    account::Role,
    api_token::{AuthenticatedToken, NodeAccess},
    node_management,
};
use rmcp::model::Tool;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};

const NAMES: [&str; 10] = [
    "meta.whoami",
    "server.list",
    "server.get",
    "server.exec",
    "fs.list",
    "fs.read",
    "fs.write",
    "fs.delete",
    "fs.download_url",
    "fs.upload_url",
];
pub(super) fn known_name(name: &str) -> &'static str {
    NAMES
        .into_iter()
        .find(|&known| known == name)
        .unwrap_or("unknown")
}
fn scope(name: &str) -> Option<&'static str> {
    match name {
        "server.list" => Some("pikalot:inventory:read"),
        "server.get" => Some("pikalot:server:read"),
        "server.exec" => Some("pikalot:server:exec"),
        "fs.list" | "fs.read" | "fs.download_url" => Some("pikalot:server:read"),
        "fs.write" | "fs.upload_url" => Some("pikalot:server:write"),
        "fs.delete" => Some("pikalot:server:delete"),
        _ => None,
    }
}
pub(super) fn list(token: &AuthenticatedToken) -> Vec<Tool> {
    NAMES.into_iter().filter(|name| scope(name).is_none_or(|scope| token.allows(scope))).map(|name| {
        let (description, properties, required) = match name {
            "meta.whoami" => ("当前令牌身份及权限", json!({}), json!([])),
            "server.list" => ("列出授权范围内节点", json!({}), json!([])),
            "server.get" => ("读取节点管理信息", json!({"server_id":{"type":"integer","minimum":1}}), json!(["server_id"])),
            "server.exec" => ("在节点执行命令", json!({"server_id":{"type":"integer","minimum":1},"command":{"type":"string","minLength":1}}), json!(["server_id","command"])),
            "fs.write" => ("写入节点文件", json!({"server_id":{"type":"integer","minimum":1},"path":{"type":"string","minLength":1},"content":{"type":"string"},"encoding":{"type":"string","enum":["utf8","base64"],"default":"utf8"}}), json!(["server_id","path","content"])),
            name => {
                let description = match name {
                    "fs.list" => "列出节点目录",
                    "fs.read" => "读取节点文件前1 MiB",
                    "fs.delete" => "删除节点文件或目录",
                    "fs.download_url" => "创建一次性文件下载链接",
                    "fs.upload_url" => "创建一次性文件上传链接",
                    _ => unreachable!(),
                };
                (description, json!({"server_id":{"type":"integer","minimum":1},"path":{"type":"string","minLength":1}}), json!(["server_id","path"]))
            }
        };
        let schema = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
        Tool::new(name, description, schema.as_object().unwrap().clone())
    }).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    server_id: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exec {
    server_id: i64,
    command: String,
}
fn parse<T: DeserializeOwned>(value: Value) -> Result<T, ToolError> {
    serde_json::from_value(value).map_err(|_| ToolError::new("VALIDATION_FAILED", "工具参数无效"))
}
fn storage(_: impl std::fmt::Display) -> ToolError {
    ToolError::new("INTERNAL", "读取节点信息失败")
}
fn missing() -> ToolError {
    ToolError::new("NOT_FOUND", "节点不存在")
}

pub(super) async fn call(handler: &Handler, name: &str, args: Value) -> Result<Output, ToolError> {
    if known_name(name) == "unknown" {
        return Err(ToolError::new("NOT_FOUND", "工具不存在"));
    }
    if scope(name).is_some_and(|scope| !handler.token.allows(scope)) {
        return Err(ToolError::new("FORBIDDEN", "令牌权限不足"));
    }
    if name.starts_with("fs.") {
        return fs::call(handler, name, args).await;
    }
    let context = &handler.context.0;
    let value = match name {
        "meta.whoami" => {
            let _: Empty = parse(args)?;
            let nodes = match &handler.token.nodes {
                NodeAccess::All => vec![],
                NodeAccess::Only(ids) => ids.iter().copied().collect(),
            };
            json!({"user_id":handler.token.user.id,"username":handler.token.user.username,
                "role":handler.token.user.role.as_str(),"scopes":handler.token.scopes,
                "server_ids":nodes,"expires_at":handler.token.expires_at})
        }
        "server.list" => {
            let mut nodes = node_management::list(context.auth.database(), None)
                .await
                .map_err(storage)?;
            let _: Empty = parse(args)?;
            nodes.retain(|node| handler.token.nodes.allows(node.id));
            let mut values = Vec::with_capacity(nodes.len());
            for mut node in nodes {
                fill_live_fields(&context.hub, &mut node, context.hub.now_ms());
                let value = serde_json::to_value(&node).map_err(storage)?;
                values.push(json!({"id":node.id,"name":value["name"],"online":node.online}));
            }
            Value::Array(values)
        }
        "server.get" => {
            let Node { server_id } = parse(args)?;
            if server_id <= 0 || !handler.token.nodes.allows(server_id) {
                return Err(missing());
            }
            let mut node = node_management::get(context.auth.database(), server_id)
                .await
                .map_err(storage)?
                .ok_or_else(missing)?;
            fill_live_fields(&context.hub, &mut node, context.hub.now_ms());
            serde_json::to_value(node).map_err(storage)?
        }
        "server.exec" => {
            let Exec { server_id, command } = parse(args)?;
            if handler.token.user.role != Role::Admin || !handler.token.nodes.allows(server_id) {
                return Err(ToolError::new("FORBIDDEN", "令牌权限不足"));
            }
            if server_id <= 0
                || !node_management::is_accessible(context.auth.database(), server_id, None)
                    .await
                    .map_err(storage)?
            {
                return Err(missing());
            }
            if command.trim().is_empty() {
                return Err(ToolError::new("VALIDATION_FAILED", "命令不能为空"));
            }
            let completion = context
                .runner
                .exec(server_id, command, &handler.request_stop)
                .await
                .map_err(storage)?
                .ok_or_else(|| ToolError::new("CONFLICT", "请求已取消"))?;
            let result = completion.result.map_err(|error| match error {
                CommandError::NodeOffline | CommandError::SendFailed => {
                    ToolError::new("NODE_OFFLINE", "节点不在线")
                }
                CommandError::Timeout => ToolError::new("NODE_TIMEOUT", "等待节点结果超时"),
                CommandError::ProtocolMismatch => {
                    ToolError::new("NODE_UNSUPPORTED", "节点协议不兼容")
                }
                _ => ToolError::new("BAD_REQUEST", "无法下发命令"),
            })?;
            let value = json!({"success":result.success,"exit_code":result.exit_code,
                "output":String::from_utf8_lossy(&result.output),"truncated":result.truncated,
                "duration_ms":result.duration_ms,"error":result.error});
            let error = (!result.success).then(|| {
                if result.error_code
                    == Some(pikalot_protocol::TaskErrorCode::TaskErrorDisabled as i32)
                {
                    ToolError::new("NODE_DISABLED", "节点已禁用命令执行")
                } else {
                    ToolError::new("UPSTREAM_FAILED", "节点命令执行失败")
                }
            });
            return Ok(Output { value, error });
        }
        _ => unreachable!(),
    };
    Ok(Output::success(value))
}
