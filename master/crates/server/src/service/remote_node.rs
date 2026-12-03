use super::{
    agent::{AgentHub, AgentResult, CommandError},
    http::{ApiError, ErrorCode},
};
use pikalot_protocol::envelope::Payload;
use std::time::Duration;

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);

/// 按 API §1.9 检查在线、禁用和能力，返回通过检查的控制连接 ID。
pub(super) fn check_remote_node(
    hub: &AgentHub,
    node_id: i64,
    is_disabled: impl FnOnce() -> bool,
    has_capability: impl FnOnce() -> bool,
) -> Result<u64, ApiError> {
    let conn_id = hub
        .active_connection_info(node_id)
        .filter(|&conn_id| hub.probe_connection_online(node_id, conn_id))
        .ok_or_else(offline)?;
    if is_disabled() {
        return Err(ApiError::new(ErrorCode::NodeDisabled, "节点已禁用该操作"));
    }
    if !has_capability() {
        return Err(ApiError::new(
            ErrorCode::NodeUnsupported,
            "节点不支持该操作",
        ));
    }
    Ok(conn_id)
}

/// 在通过前置判断的连接上发出请求，等待该节点的匹配结果。
pub(super) async fn wait_for_result<R>(
    hub: &AgentHub,
    node_id: i64,
    conn_id: u64,
    payload: Payload,
    matcher: impl Fn(&AgentResult) -> Option<R>,
) -> Result<R, ApiError> {
    hub.send_and_wait_on_connection(node_id, conn_id, payload, RESPONSE_TIMEOUT, matcher)
        .await
        .map_err(|error| match error {
            CommandError::NodeOffline | CommandError::SendFailed => offline(),
            CommandError::Timeout => ApiError::new(ErrorCode::NodeTimeout, "等待节点响应超时"),
            CommandError::InvalidDirection | CommandError::FrameTooLarge => {
                tracing::error!(node_id, %error, "节点远程操作指令发送失败");
                ApiError::new(ErrorCode::Internal, "发送节点指令失败")
            }
        })
}

fn offline() -> ApiError {
    ApiError::new(ErrorCode::NodeOffline, "节点不在线")
}
