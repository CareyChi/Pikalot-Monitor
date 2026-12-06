use super::{
    account::{ApiAuth, TokenAccess},
    agent::AgentHub,
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    listeners::Listeners,
};
use axum::{
    body::Bytes,
    extract::Extension,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use futures_util::future::join_all;
use pikalot_core::{
    connection_migration::{
        self, ConnectionStatus, NodeConnectAction, OldPortMode, PendingReason, SaveConnectionParams,
    },
    node::valid_agent_address,
    storage::{Database, Result as CoreResult},
};
use pikalot_protocol::{EndpointResult, SwitchEndpoint};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tokio::sync::{oneshot, Mutex as AsyncMutex, Notify};

/// 连接迁移核心状态（无 `AgentHub` 强引用，避免与 `AgentHub` 形成循环引用）。
///
/// 锁获取顺序约定（全局严格偏序，绝不成环）：
/// - `node_locks` (M24) -> `migration_lock` (本模块 `lock`) -> `listeners` -> `hub_state` (同步锁)
/// - `node_locks` (M24) -> `uuid_locks` (`AgentHub`) -> `hub_state` (同步锁)
/// - `migration_lock` 与 `uuid_locks` 互不嵌套；绝不在持有 `hub_state` 锁时访问数据库。
struct MigrationCore {
    database: Arc<Database>,
    listeners: Listeners,
    lock: AsyncMutex<()>,
    active_tasks: AtomicUsize,
    tasks_drained: Notify,
}

struct TaskGuard {
    core: Arc<MigrationCore>,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        if self.core.active_tasks.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.core.tasks_drained.notify_waiters();
        }
    }
}

impl MigrationCore {
    fn track_task(self: &Arc<Self>) -> TaskGuard {
        self.active_tasks.fetch_add(1, Ordering::AcqRel);
        TaskGuard {
            core: Arc::clone(self),
        }
    }
}

/// 供 `AgentHub` 直接调用的连接迁移回调处理器（不依赖可能滞后的 broadcast 订阅）。
#[derive(Clone)]
pub(super) struct MigrationHandler {
    core: Arc<MigrationCore>,
}

impl MigrationHandler {
    pub(super) async fn lock_dispatch(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.core.lock.lock().await
    }

    /// 节点正式控制连接建立（`Welcome` 之后，探测连接不触发）时推进迁移状态机。
    pub(super) async fn on_node_connected(
        &self,
        hub: &AgentHub,
        node_id: i64,
        conn_id: u64,
        connected_address: &str,
        connected_tls: bool,
    ) {
        let _guard = self.core.lock.lock().await;
        if hub.active_connection_info(node_id) != Some(conn_id) {
            return;
        }
        let action = match connection_migration::on_node_connected(
            &self.core.database,
            node_id,
            connected_address.to_owned(),
            connected_tls,
        )
        .await
        {
            Ok(action) => action,
            Err(error) => {
                tracing::error!(node_id, %error, "节点上线更新连接迁移状态失败");
                return;
            }
        };

        match action {
            NodeConnectAction::None => {}
            NodeConnectAction::CloseOldPorts(ports) => {
                close_ports_inner(&self.core.listeners, hub, &ports).await;
            }
            NodeConnectAction::Dispatch { seq, address, tls } => {
                if hub.active_connection_info(node_id) != Some(conn_id) {
                    return;
                }
                if hub
                    .send_batch_endpoint(
                        node_id,
                        SwitchEndpoint {
                            seq,
                            address,
                            tls,
                            timeout_secs: None,
                            request_id: None,
                        },
                        None,
                    )
                    .await
                    .is_ok()
                {
                    if let Err(error) = connection_migration::mark_dispatched(
                        &self.core.database,
                        node_id,
                        seq,
                        hub.now_ms(),
                    )
                    .await
                    {
                        tracing::error!(node_id, seq, %error, "节点上线补发后记录下发时间失败");
                    }
                }
            }
        }
    }

    /// 处理节点回报的 `EndpointResult`：只处理 `seq` 一致的结果，失败记 `detail`，成功不直接记完成。
    pub(super) async fn on_endpoint_result(&self, node_id: i64, result: &EndpointResult) {
        let _guard = self.core.lock.lock().await;
        if let Err(error) = connection_migration::record_endpoint_result(
            &self.core.database,
            node_id,
            result.seq,
            result.success,
            result.error.clone(),
        )
        .await
        {
            tracing::error!(node_id, seq = result.seq, %error, "记录节点连接迁移结果失败");
        }
    }

    /// 节点删除（单删、批量删、远程卸载后删除）后重新判定是否全部完成并自动关闭旧端口。
    pub(super) async fn on_nodes_deleted(&self, hub: &AgentHub) {
        let _guard = self.core.lock.lock().await;
        let ports =
            match connection_migration::close_old_ports_if_completed(&self.core.database).await {
                Ok(ports) => ports,
                Err(error) => {
                    tracing::error!(%error, "节点删除后检查连接迁移完成状态失败");
                    return;
                }
            };
        if !ports.is_empty() {
            close_ports_inner(&self.core.listeners, hub, &ports).await;
        }
    }
}

/// 连接设置迁移服务（M22、API32–API35）。
#[derive(Clone)]
pub struct ConnectionMigrationService {
    hub: AgentHub,
    core: Arc<MigrationCore>,
}

impl ConnectionMigrationService {
    pub fn new(database: Arc<Database>, hub: AgentHub, listeners: Listeners) -> Self {
        Self {
            hub,
            core: Arc::new(MigrationCore {
                database,
                listeners,
                lock: AsyncMutex::new(()),
                active_tasks: AtomicUsize::new(0),
                tasks_drained: Notify::new(),
            }),
        }
    }

    pub(super) fn handler(&self) -> MigrationHandler {
        MigrationHandler {
            core: Arc::clone(&self.core),
        }
    }

    /// 停机时等待已发起的受跟踪迁移任务完成，释放数据库连接与监听句柄引用。
    pub async fn shutdown(&self) {
        while self.core.active_tasks.load(Ordering::Acquire) > 0 {
            let notified = self.core.tasks_drained.notified();
            if self.core.active_tasks.load(Ordering::Acquire) == 0 {
                break;
            }
            notified.await;
        }
    }

    async fn get_status(&self) -> Result<ConnectionStatusResponse, ApiError> {
        let status = internal(
            connection_migration::load_status(&self.core.database, self.hub.now_ms()).await,
        )?;
        Ok(ConnectionStatusResponse::from(status))
    }

    async fn save_connection(
        &self,
        req: ParsedSaveRequest,
    ) -> Result<ConnectionStatusResponse, ApiError> {
        let (tx, rx) = oneshot::channel();
        let task_guard = self.core.track_task();
        let service = self.clone();
        tokio::spawn(async move {
            let _task_guard = task_guard;
            let result = service.run_save_connection(req).await;
            let _ = tx.send(result);
        });
        rx.await
            .map_err(|_| ApiError::new(ErrorCode::Internal, "连接设置迁移任务异常中止"))?
    }

    async fn run_save_connection(
        &self,
        req: ParsedSaveRequest,
    ) -> Result<ConnectionStatusResponse, ApiError> {
        let _guard = self.core.lock.lock().await;

        let precheck =
            internal(connection_migration::load_save_precheck(&self.core.database).await)?;
        let port_changed = req.panel_port != precheck.current.panel_port;

        let mut fields = BTreeMap::new();
        let (old_port_mode, keep_ports) = if port_changed {
            let mode = match req.old_port_mode {
                Some(mode) => Some(mode),
                None => {
                    fields.insert("old_port_mode".into(), "required".into());
                    None
                }
            };
            let keep = match req.keep_ports {
                Some(ports) => {
                    let legacy: BTreeSet<u16> = precheck
                        .old_ports
                        .iter()
                        .copied()
                        .filter(|&p| p != precheck.current.panel_port && p != req.panel_port)
                        .collect();
                    if ports.iter().any(|p| !legacy.contains(p)) {
                        fields.insert("keep_ports".into(), "invalid".into());
                    }
                    ports
                }
                None => {
                    fields.insert("keep_ports".into(), "required".into());
                    Vec::new()
                }
            };
            (mode, keep)
        } else {
            (None, Vec::new())
        };

        if !fields.is_empty() {
            return Err(ApiError::validation("请检查请求字段", fields));
        }

        // 先监听新端口（目标端口已在监听时不重复监听）。
        let mut opened_new_port = false;
        if !self.core.listeners.is_open(req.panel_port) {
            if let Err(error) = self.core.listeners.open_port(req.panel_port) {
                return Err(ApiError {
                    code: ErrorCode::Conflict,
                    message: "新端口监听失败".into(),
                    fields: None,
                    detail: Some(error.to_string()),
                    set_cookie: None,
                });
            }
            opened_new_port = true;
        }

        // 单事务写三项设置、seq+1、重建迁移行、更新旧端口表。
        let now_ms = self.hub.now_ms();
        let plan = match connection_migration::apply_connection_settings(
            &self.core.database,
            SaveConnectionParams {
                panel_port: req.panel_port,
                agent_address: req.agent_address,
                agent_tls: req.agent_tls,
                old_port_mode,
                keep_ports,
                now_ms,
            },
        )
        .await
        {
            Ok(plan) => plan,
            Err(error) => {
                if opened_new_port {
                    let _ = self.core.listeners.close_port(req.panel_port).await;
                }
                tracing::error!(%error, "保存连接设置事务失败");
                return Err(ApiError::new(ErrorCode::Internal, "保存连接设置失败"));
            }
        };

        // 提交后立即关闭应立刻关闭的端口（switch_now、取消勾选、零节点/全已完成）。
        if !plan.ports_to_close_immediately.is_empty() {
            let disconnected_nodes = close_ports_inner(
                &self.core.listeners,
                &self.hub,
                &plan.ports_to_close_immediately,
            )
            .await;
            if let Err(error) = connection_migration::mark_nodes_no_response_on_ports_closed(
                &self.core.database,
                plan.ports_to_close_immediately.clone(),
                disconnected_nodes,
            )
            .await
            {
                tracing::error!(%error, "关闭旧端口后更新节点无响应状态失败");
            }
        }

        // 向在线未完成节点下发 SwitchEndpoint。
        if let Some(close_after_port) = plan.port_to_close_after_dispatch {
            let write_timeout = self.hub.config().write_timeout;
            let dispatch_futs = plan.pending_node_ids.iter().map(|&node_id| {
                let hub = self.hub.clone();
                let payload = SwitchEndpoint {
                    seq: plan.seq,
                    address: plan.target.agent_address.clone(),
                    tls: plan.target.agent_tls,
                    timeout_secs: None,
                    request_id: None,
                };
                async move {
                    let ok = hub
                        .send_batch_endpoint(node_id, payload, Some(write_timeout))
                        .await
                        .is_ok();
                    (node_id, ok)
                }
            });
            let results = join_all(dispatch_futs).await;
            let dispatch_ts = self.hub.now_ms();
            for (node_id, ok) in results {
                if ok {
                    if let Err(error) = connection_migration::mark_dispatched(
                        &self.core.database,
                        node_id,
                        plan.seq,
                        dispatch_ts,
                    )
                    .await
                    {
                        tracing::error!(node_id, seq = plan.seq, %error, "记录下发时间失败");
                    }
                }
            }

            // 下发写出到连接后再关闭被替换端口，并把经该端口连接且无结果的未完成节点置为无响应。
            let disconnected_nodes =
                close_ports_inner(&self.core.listeners, &self.hub, &[close_after_port]).await;
            if let Err(error) = connection_migration::mark_nodes_no_response_on_ports_closed(
                &self.core.database,
                vec![close_after_port],
                disconnected_nodes,
            )
            .await
            {
                tracing::error!(%error, "close_after_dispatch 关闭端口后更新无响应状态失败");
            }
        } else {
            let dispatch_ts = self.hub.now_ms();
            for node_id in &plan.pending_node_ids {
                let payload = SwitchEndpoint {
                    seq: plan.seq,
                    address: plan.target.agent_address.clone(),
                    tls: plan.target.agent_tls,
                    timeout_secs: None,
                    request_id: None,
                };
                if self
                    .hub
                    .send_batch_endpoint(*node_id, payload, None)
                    .await
                    .is_ok()
                {
                    if let Err(error) = connection_migration::mark_dispatched(
                        &self.core.database,
                        *node_id,
                        plan.seq,
                        dispatch_ts,
                    )
                    .await
                    {
                        tracing::error!(node_id = *node_id, seq = plan.seq, %error, "记录下发时间失败");
                    }
                }
            }
        }

        let status = internal(
            connection_migration::load_status(&self.core.database, self.hub.now_ms()).await,
        )?;
        Ok(ConnectionStatusResponse::from(status))
    }

    async fn retry_dispatch(&self, node_ids: Option<Vec<i64>>) -> Result<(), ApiError> {
        let _guard = self.core.lock.lock().await;
        let Some(plan) =
            internal(connection_migration::load_retry_plan(&self.core.database, node_ids).await)?
        else {
            return Err(ApiError::new(
                ErrorCode::Conflict,
                "当前没有进行中的连接迁移",
            ));
        };
        let dispatch_ts = self.hub.now_ms();
        for node_id in plan.node_ids {
            let payload = SwitchEndpoint {
                seq: plan.seq,
                address: plan.address.clone(),
                tls: plan.tls,
                timeout_secs: None,
                request_id: None,
            };
            if self
                .hub
                .send_batch_endpoint(node_id, payload, None)
                .await
                .is_ok()
            {
                if let Err(error) = connection_migration::mark_dispatched(
                    &self.core.database,
                    node_id,
                    plan.seq,
                    dispatch_ts,
                )
                .await
                {
                    tracing::error!(node_id, seq = plan.seq, %error, "重试下发后记录时间失败");
                }
            }
        }
        Ok(())
    }

    async fn close_old_ports(&self, ports: Vec<u16>) -> Result<(), ApiError> {
        let (tx, rx) = oneshot::channel();
        let task_guard = self.core.track_task();
        let service = self.clone();
        tokio::spawn(async move {
            let _task_guard = task_guard;
            let result = service.run_close_old_ports(ports).await;
            let _ = tx.send(result);
        });
        rx.await
            .map_err(|_| ApiError::new(ErrorCode::Internal, "关闭旧端口任务异常中止"))?
    }

    async fn run_close_old_ports(&self, ports: Vec<u16>) -> Result<(), ApiError> {
        let _guard = self.core.lock.lock().await;
        let removed = internal(
            connection_migration::remove_old_ports(&self.core.database, ports.clone()).await,
        )?;
        if !removed {
            return Err(ApiError::new(
                ErrorCode::NotFound,
                "端口不在保留旧端口列表中",
            ));
        }
        let disconnected_nodes = close_ports_inner(&self.core.listeners, &self.hub, &ports).await;
        if let Err(error) = connection_migration::mark_nodes_no_response_on_ports_closed(
            &self.core.database,
            ports,
            disconnected_nodes,
        )
        .await
        {
            tracing::error!(%error, "手动关闭旧端口后更新无响应状态失败");
        }
        Ok(())
    }
}

async fn close_ports_inner(listeners: &Listeners, hub: &AgentHub, ports: &[u16]) -> Vec<i64> {
    let mut disconnected = Vec::new();
    for &port in ports {
        disconnected.extend(hub.disconnect_port_and_list_nodes(port));
        if let Err(error) = listeners.close_port(port).await {
            tracing::warn!(port, %error, "关闭旧监听端口失败");
        }
    }
    disconnected
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/settings/connection",
            get(get_connection_settings)
                .put(put_connection_settings)
                .layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/settings/connection/retry",
            post(retry_connection).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/settings/connection/close-ports",
            post(close_connection_ports).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
}

fn internal<T>(result: CoreResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        tracing::error!(%error, "连接设置迁移存储操作失败");
        ApiError::new(ErrorCode::Internal, "连接设置迁移存储操作失败")
    })
}

#[derive(Serialize)]
struct ConnectionTargetResponse {
    panel_port: u16,
    agent_address: String,
    agent_tls: bool,
}

#[derive(Serialize)]
struct OldPortResponse {
    port: u16,
    node_count: usize,
}

#[derive(Serialize)]
struct PendingNodeResponse {
    node_id: i64,
    name: String,
    reason: &'static str,
    detail: Option<String>,
}

#[derive(Serialize)]
struct MigrationResponse {
    seq: u64,
    target: ConnectionTargetResponse,
    old_ports: Vec<OldPortResponse>,
    pending: Vec<PendingNodeResponse>,
}

#[derive(Serialize)]
struct ConnectionStatusResponse {
    panel_port: u16,
    agent_address: String,
    agent_tls: bool,
    dispatch_timeout_secs: u64,
    migration: Option<MigrationResponse>,
}

impl From<ConnectionStatus> for ConnectionStatusResponse {
    fn from(status: ConnectionStatus) -> Self {
        Self {
            panel_port: status.panel_port,
            agent_address: status.agent_address,
            agent_tls: status.agent_tls,
            dispatch_timeout_secs: status.dispatch_timeout_secs,
            migration: status.migration.map(|mig| MigrationResponse {
                seq: mig.seq,
                target: ConnectionTargetResponse {
                    panel_port: mig.target.panel_port,
                    agent_address: mig.target.agent_address,
                    agent_tls: mig.target.agent_tls,
                },
                old_ports: mig
                    .old_ports
                    .into_iter()
                    .map(|item| OldPortResponse {
                        port: item.port,
                        node_count: item.node_count,
                    })
                    .collect(),
                pending: mig
                    .pending
                    .into_iter()
                    .map(|item| PendingNodeResponse {
                        node_id: item.node_id,
                        name: item.name,
                        reason: match item.reason {
                            PendingReason::NoResponse => "no_response",
                            PendingReason::ConnectFailed => "connect_failed",
                        },
                        detail: item.detail,
                    })
                    .collect(),
            }),
        }
    }
}

struct ParsedSaveRequest {
    panel_port: u16,
    agent_address: String,
    agent_tls: bool,
    old_port_mode: Option<OldPortMode>,
    keep_ports: Option<Vec<u16>>,
}

fn parse_port_value(value: &Value) -> Option<u16> {
    let raw = value.as_u64()?;
    if raw == 0 || raw > u16::MAX as u64 {
        return None;
    }
    Some(raw as u16)
}

fn parse_save_request(value: Value) -> Result<ParsedSaveRequest, ApiError> {
    let mut body = match value {
        Value::Object(map) => map,
        _ => return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    };
    let mut fields = BTreeMap::new();

    let panel_port = match body.remove("panel_port") {
        None => {
            fields.insert("panel_port".into(), "required".into());
            0
        }
        Some(raw) => match parse_port_value(&raw) {
            Some(port) => port,
            None => {
                fields.insert("panel_port".into(), "invalid".into());
                0
            }
        },
    };

    let agent_address = match body.remove("agent_address") {
        None => {
            fields.insert("agent_address".into(), "required".into());
            String::new()
        }
        Some(Value::String(addr)) => {
            if !valid_agent_address(&addr) {
                fields.insert("agent_address".into(), "invalid".into());
            }
            addr
        }
        Some(_) => {
            fields.insert("agent_address".into(), "invalid".into());
            String::new()
        }
    };

    let agent_tls = match body.remove("agent_tls") {
        None => {
            fields.insert("agent_tls".into(), "required".into());
            false
        }
        Some(Value::Bool(tls)) => tls,
        Some(_) => {
            fields.insert("agent_tls".into(), "invalid".into());
            false
        }
    };

    let old_port_mode = match body.remove("old_port_mode") {
        None | Some(Value::Null) => None,
        Some(Value::String(mode)) => match mode.as_str() {
            "coexist" => Some(OldPortMode::Coexist),
            "switch_now" => Some(OldPortMode::SwitchNow),
            "close_after_dispatch" => Some(OldPortMode::CloseAfterDispatch),
            _ => {
                fields.insert("old_port_mode".into(), "invalid".into());
                None
            }
        },
        Some(_) => {
            fields.insert("old_port_mode".into(), "invalid".into());
            None
        }
    };

    let keep_ports = match body.remove("keep_ports") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => {
            let mut parsed = Vec::with_capacity(items.len());
            let mut valid = true;
            for item in &items {
                if let Some(port) = parse_port_value(item) {
                    parsed.push(port);
                } else {
                    valid = false;
                    break;
                }
            }
            if !valid {
                fields.insert("keep_ports".into(), "invalid".into());
                None
            } else {
                Some(parsed)
            }
        }
        Some(_) => {
            fields.insert("keep_ports".into(), "invalid".into());
            None
        }
    };

    if !fields.is_empty() {
        return Err(ApiError::validation("请检查请求字段", fields));
    }

    Ok(ParsedSaveRequest {
        panel_port,
        agent_address,
        agent_tls,
        old_port_mode,
        keep_ports,
    })
}

fn parse_retry_request(bytes: &[u8]) -> Result<Option<Vec<i64>>, ApiError> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| ApiError::new(ErrorCode::BadRequest, "请求体无法解析"))?;
    let mut body = match value {
        Value::Object(map) => map,
        _ => return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    };
    let Some(raw) = body.remove("node_ids") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let Value::Array(items) = raw else {
        return Err(ApiError::validation(
            "请检查请求字段",
            [("node_ids".into(), "invalid".into())].into(),
        ));
    };
    let mut ids = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.as_i64().filter(|&id| id > 0) else {
            return Err(ApiError::validation(
                "请检查请求字段",
                [("node_ids".into(), "invalid".into())].into(),
            ));
        };
        ids.push(id);
    }
    Ok(Some(ids))
}

fn parse_close_ports_request(value: Value) -> Result<Vec<u16>, ApiError> {
    let mut body = match value {
        Value::Object(map) => map,
        _ => return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    };
    let mut fields = BTreeMap::new();
    let ports = match body.remove("ports") {
        None => {
            fields.insert("ports".into(), "required".into());
            Vec::new()
        }
        Some(Value::Array(items)) => {
            if items.is_empty() {
                fields.insert("ports".into(), "invalid".into());
                Vec::new()
            } else {
                let mut set = BTreeSet::new();
                let mut valid = true;
                for item in &items {
                    if let Some(port) = parse_port_value(item) {
                        set.insert(port);
                    } else {
                        valid = false;
                        break;
                    }
                }
                if !valid {
                    fields.insert("ports".into(), "invalid".into());
                    Vec::new()
                } else {
                    set.into_iter().collect()
                }
            }
        }
        Some(_) => {
            fields.insert("ports".into(), "invalid".into());
            Vec::new()
        }
    };
    if !fields.is_empty() {
        return Err(ApiError::validation("请检查请求字段", fields));
    }
    Ok(ports)
}

/// API33 迁移状态：`GET /api/v1/settings/connection`
async fn get_connection_settings(
    _auth: ApiAuth,
    Extension(service): Extension<ConnectionMigrationService>,
) -> Result<Response, ApiError> {
    Ok(ok_data(service.get_status().await?))
}

/// API32 保存连接设置：`PUT /api/v1/settings/connection`
async fn put_connection_settings(
    _auth: ApiAuth,
    Extension(service): Extension<ConnectionMigrationService>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let req = parse_save_request(value)?;
    Ok(ok_data(service.save_connection(req).await?))
}

/// API34 重试下发：`POST /api/v1/settings/connection/retry`
async fn retry_connection(
    _auth: ApiAuth,
    Extension(service): Extension<ConnectionMigrationService>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let node_ids = parse_retry_request(&body)?;
    service.retry_dispatch(node_ids).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// API35 关闭旧端口：`POST /api/v1/settings/connection/close-ports`
async fn close_connection_ports(
    _auth: ApiAuth,
    Extension(service): Extension<ConnectionMigrationService>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let ports = parse_close_ports_request(value)?;
    service.close_old_ports(ports).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
#[path = "connection_settings_tests.rs"]
mod tests;
