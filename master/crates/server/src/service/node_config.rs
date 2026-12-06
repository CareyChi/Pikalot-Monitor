use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    agent::{AgentHub, AgentResultPayload},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    remote_node::{check_remote_node, wait_for_result},
};
use axum::{
    extract::{Extension, Path},
    http::StatusCode,
    response::Response,
    routing::{get, post, put},
    Router,
};
use futures_util::future::join_all;
use pikalot_core::{node, settings::update_channels};
use pikalot_protocol::{envelope::Payload, ConfigGet, ConfigSet, ConfigView, NodeConfig};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};

type Fields = BTreeMap<String, String>;

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/servers/{id}/config",
            get(read)
                .layer(Extension(TokenAccess(&["pikalot:server:read"])))
                .merge(put(write).layer(Extension(TokenAccess(&["pikalot:server:write"])))),
        )
        .route(
            "/api/v1/servers/{id}/config-view",
            get(read_view).layer(Extension(TokenAccess(&["pikalot:server:read"]))),
        )
        .route(
            "/api/v1/servers/batch-config",
            post(batch_write).layer(Extension(TokenAccess(&["pikalot:server:write"]))),
        )
}

fn node_id(id: &str) -> Result<i64, ApiError> {
    id.parse().ok().filter(|&id| id > 0).ok_or_else(not_found)
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "节点不存在")
}

async fn check_nodes_exist(context: &AuthContext, ids: &[i64]) -> Result<(), ApiError> {
    node::load_upgrade_targets(context.database(), ids.to_vec(), None)
        .await
        .map_err(|error| {
            tracing::error!(%error, "查询节点配置操作权限失败");
            ApiError::new(ErrorCode::Internal, "查询节点信息失败")
        })?
        .map(|_| ())
        .ok_or_else(not_found)
}

async fn read(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let id = node_id(&id)?;
    if !auth.node_access().allows(id) {
        return Err(not_found());
    }
    check_nodes_exist(&context, &[id]).await?;
    let conn_id = config_connection(&hub, id)?;
    let mut data = config_json(get_config(&hub, id, conn_id).await?);
    let channel = update_channels::load_node(context.database(), id)
        .await
        .map_err(channel_error)?;
    data["update_channel"] = json!(channel.selection);
    data["default_update_channel"] = json!(channel.default_channel);
    Ok(ok_data(data))
}

async fn read_view(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let id = node_id(&id)?;
    if !auth.node_access().allows(id) {
        return Err(not_found());
    }
    check_nodes_exist(&context, &[id]).await?;
    let conn_id = config_connection(&hub, id)?;
    let request_id = hub.next_request_id();
    let data = wait_for_result(
        &hub,
        id,
        conn_id,
        Payload::ConfigView(ConfigView { request_id }),
        |result| match &result.payload {
            AgentResultPayload::ConfigViewData(data) if data.request_id == request_id => {
                Some(data.clone())
            }
            _ => None,
        },
    )
    .await?;
    if !data.error.is_empty() {
        return Err(upstream_error("节点读取配置失败", Some(data.error)));
    }
    Ok(ok_data(json!({"text": data.text})))
}

async fn write(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    Path(id): Path<String>,
    ApiJson(value): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    let id = node_id(&id)?;
    auth.require_nodes(&[id])?;
    check_nodes_exist(&context, &[id]).await?;
    let config = parse_config(value, "")?;
    write_config(&hub, id, &config, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct BatchItem {
    id: i64,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<ErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Serialize)]
struct BatchResponse {
    results: Vec<BatchItem>,
}

async fn batch_write(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let mut body = object(value)?;
    let ids = parse_ids(body.remove("ids"))?;
    auth.require_nodes(&ids)?;
    let config = parse_config(
        body.remove("config")
            .ok_or_else(|| field_error("config", "required"))?,
        "config.",
    )?;
    check_nodes_exist(&context, &ids).await?;
    let results = join_all(ids.into_iter().map(|id| {
        let (hub, config) = (&hub, &config);
        async move {
            match write_config(hub, id, config, true).await {
                Ok(()) => BatchItem {
                    id,
                    ok: true,
                    code: None,
                    detail: None,
                },
                Err(error) => BatchItem {
                    id,
                    ok: false,
                    code: Some(error.code),
                    detail: error.detail,
                },
            }
        }
    }))
    .await;
    Ok(ok_data(BatchResponse { results }))
}

fn config_connection(hub: &AgentHub, id: i64) -> Result<u64, ApiError> {
    check_remote_node(hub, id, || false, || true)
}

async fn get_config(hub: &AgentHub, id: i64, conn_id: u64) -> Result<NodeConfig, ApiError> {
    let request_id = hub.next_request_id();
    let data = wait_for_result(
        hub,
        id,
        conn_id,
        Payload::ConfigGet(ConfigGet { request_id }),
        |result| match &result.payload {
            AgentResultPayload::ConfigData(data) if data.request_id == request_id => {
                Some(data.clone())
            }
            _ => None,
        },
    )
    .await?;
    // AgentHub 已验证成功响应含配置，失败响应只有错误。
    data.config
        .ok_or_else(|| upstream_error("节点读取配置失败", data.error))
}

async fn write_config(
    hub: &AgentHub,
    id: i64,
    patch: &ConfigPatch,
    merge: bool,
) -> Result<(), ApiError> {
    let lock = hub
        .config_write_lock(id)
        .ok_or_else(|| ApiError::new(ErrorCode::NodeOffline, "节点不在线"))?;
    let _guard = lock.lock().await;
    let conn_id = config_connection(hub, id)?;
    let mut config = if merge {
        get_config(hub, id, conn_id).await?
    } else {
        NodeConfig::default()
    };
    patch.apply(&mut config);
    let force_update_disabled = config.disable_force_update;
    let remote_uninstall_disabled = config.disable_remote_uninstall;
    let request_id = hub.next_request_id();
    let result = wait_for_result(
        hub,
        id,
        conn_id,
        Payload::ConfigSet(ConfigSet {
            request_id,
            config: Some(config),
        }),
        |result| match &result.payload {
            AgentResultPayload::ConfigSetResult(result) if result.request_id == request_id => {
                Some(result.clone())
            }
            _ => None,
        },
    )
    .await?;
    if !result.success {
        return Err(upstream_error("节点保存配置失败", Some(result.error)));
    }
    hub.persist_config_flags(
        id,
        conn_id,
        force_update_disabled,
        remote_uninstall_disabled,
    )
    .await
    .map_err(|error| {
        tracing::error!(node_id = id, %error, "保存节点配置禁用状态失败");
        ApiError::new(ErrorCode::Internal, "保存节点配置禁用状态失败")
    })?;
    if let Some(selection) = &patch.update_channel {
        hub.save_node_update_channel(id, selection.clone())
            .await
            .map_err(channel_error)?;
    }
    Ok(())
}

fn channel_error(error: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    tracing::error!(%error, "节点更新通道操作失败");
    ApiError::new(ErrorCode::Internal, "节点更新通道操作失败")
}

fn upstream_error(message: &str, detail: Option<String>) -> ApiError {
    let mut error = ApiError::new(ErrorCode::UpstreamFailed, message);
    error.detail = detail;
    error
}

fn object(value: Value) -> Result<Map<String, Value>, ApiError> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    }
}

fn field_error(path: &str, reason: &str) -> ApiError {
    ApiError::validation("请检查请求字段", [(path.into(), reason.into())].into())
}

fn parse_ids(value: Option<Value>) -> Result<Vec<i64>, ApiError> {
    let value = value.ok_or_else(|| field_error("ids", "required"))?;
    let ids = value
        .as_array()
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| field_error("ids", "invalid"))?;
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    let mut fields = Fields::new();
    for (index, value) in ids.iter().enumerate() {
        match value.as_i64().filter(|&id| id > 0) {
            Some(id) if seen.insert(id) => unique.push(id),
            Some(_) => {}
            None => {
                fields.insert(format!("ids.{index}"), "invalid".into());
            }
        }
    }
    validate(fields)?;
    Ok(unique)
}

fn validate(fields: Fields) -> Result<(), ApiError> {
    if fields.is_empty() {
        Ok(())
    } else {
        Err(ApiError::validation("请检查请求字段", fields))
    }
}

// 请求补丁、完整响应和协议字段共用同一份字段清单。
macro_rules! config_fields {
    ($($name:ident: $ty:ty),+ $(,)?) => {
        struct ConfigPatch {
            update_channel: Option<String>,
            $($name: Option<$ty>,)+
        }

        impl ConfigPatch {
            fn apply(&self, config: &mut NodeConfig) {
                $(if let Some(value) = &self.$name {
                    config.$name.clone_from(value);
                })+
            }
        }

        fn config_json(config: NodeConfig) -> Value {
            json!({$(stringify!($name): config.$name,)+})
        }

        fn parse_config(value: Value, prefix: &str) -> Result<ConfigPatch, ApiError> {
            let mut body = if prefix.is_empty() {
                object(value)?
            } else if let Value::Object(body) = value {
                body
            } else {
                return Err(field_error("config", "invalid"));
            };
            let mut fields = Fields::new();
            let update_channel = body.remove("update_channel").and_then(|value| match value.as_str() {
                Some(value) if update_channels::valid_selection(value) => Some(value.to_owned()),
                _ => { fields.insert(format!("{prefix}update_channel"), "invalid".into()); None }
            });
            let patch = ConfigPatch {
                update_channel,
                $($name: take_field(&mut body, stringify!($name), prefix, &mut fields),)+
            };
            if patch.report_interval_secs.is_some_and(|value| !(1..=4).contains(&value)) {
                fields.insert(format!("{prefix}report_interval_secs"), "invalid".into());
            }
            if patch.ip_report_period_secs.is_some_and(|value| value < 30) {
                fields.insert(format!("{prefix}ip_report_period_secs"), "invalid".into());
            }
            if !prefix.is_empty() && fields.is_empty() && patch.update_channel.is_none() $(&& patch.$name.is_none())+ {
                fields.insert("config".into(), "required".into());
            }
            validate(fields)?;
            Ok(patch)
        }
    };
}

config_fields! {
    report_interval_secs: u32,
    ip_report_period_secs: u32,
    disk_allowlist: Vec<String>,
    nic_allowlist: std::collections::HashMap<String, bool>,
    disable_auto_update: bool,
    disable_command_execute: bool,
    disable_force_update: bool,
    disable_probe: bool,
    disable_remote_uninstall: bool,
    temperature: bool,
    skip_connection_count: bool,
    skip_process_count: bool,
    debug: bool,
}

fn take_field<T: DeserializeOwned>(
    body: &mut Map<String, Value>,
    name: &str,
    prefix: &str,
    fields: &mut Fields,
) -> Option<T> {
    let path = format!("{prefix}{name}");
    let Some(value) = body.remove(name) else {
        if prefix.is_empty() {
            fields.insert(path, "required".into());
        }
        return None;
    };
    match T::deserialize(&value) {
        Ok(value) => Some(value),
        Err(_) => {
            match (name, value) {
                ("disk_allowlist", Value::Array(items)) => {
                    for (index, _) in items
                        .iter()
                        .enumerate()
                        .filter(|(_, value)| !value.is_string())
                    {
                        fields.insert(format!("{path}.{index}"), "invalid".into());
                    }
                }
                ("nic_allowlist", Value::Object(items)) => {
                    for (key, _) in items.iter().filter(|(_, value)| !value.is_boolean()) {
                        fields.insert(format!("{path}.{key}"), "invalid".into());
                    }
                }
                _ => {
                    fields.insert(path, "invalid".into());
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod tests;
