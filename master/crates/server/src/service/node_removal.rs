use super::{
    account::AuthUser,
    agent::{AgentHub, BeginUninstallError, CommandError, MarkPendingOutcome},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
};
use axum::{
    extract::Extension,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
use futures_util::future::join_all;
use pikalot_core::{
    node::{self, NodeErrorRecord},
    storage::{Database, Result as CoreResult},
};
use pikalot_protocol::{envelope::Payload, Uninstall, UninstallResult, UninstallStatus};
use serde::Serialize;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};
use tokio::sync::{oneshot, Notify};
use tokio_util::sync::CancellationToken;

/// 下发 `Uninstall` 后等待 `UninstallResult` 的默认超时时长：10 秒（dev-master.md §9.1、api.md API25）。
pub const DEFAULT_UNINSTALL_TIMEOUT: Duration = Duration::from_secs(10);

/// 节点删除与远程卸载配置（测试可缩短超时时长以便快速验证）。
#[derive(Clone, Debug)]
pub struct NodeRemovalConfig {
    pub uninstall_timeout: Duration,
}

impl Default for NodeRemovalConfig {
    fn default() -> Self {
        Self {
            uninstall_timeout: DEFAULT_UNINSTALL_TIMEOUT,
        }
    }
}

/// 按 `node_id` 串行化同一节点的删除数据、置待卸载、下发 `Uninstall` 与结果/超时落盘（dev-master.md §9.1）。
#[derive(Default)]
struct NodeLocks {
    locks: Mutex<HashMap<i64, Weak<tokio::sync::Mutex<()>>>>,
}

struct NodeLockGuard {
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    locks: Arc<NodeLocks>,
    node_id: i64,
}

impl Drop for NodeLockGuard {
    fn drop(&mut self) {
        self.guard.take();
        let mut map = self.locks.locks.lock().unwrap();
        if let Some(weak) = map.get(&self.node_id) {
            if weak.strong_count() == 0 {
                map.remove(&self.node_id);
            }
        }
    }
}

impl NodeLocks {
    async fn lock(self: &Arc<Self>, node_id: i64) -> NodeLockGuard {
        let mutex = {
            let mut map = self.locks.lock().unwrap();
            if let Some(existing) = map.get(&node_id).and_then(Weak::upgrade) {
                existing
            } else {
                let created = Arc::new(tokio::sync::Mutex::new(()));
                map.insert(node_id, Arc::downgrade(&created));
                created
            }
        };
        let guard = mutex.lock_owned().await;
        NodeLockGuard {
            guard: Some(guard),
            locks: Arc::clone(self),
            node_id,
        }
    }
}

struct InFlightUninstall {
    request_id: u64,
    tx: oneshot::Sender<BatchDeleteItem>,
}

struct NodeRemovalCore {
    database: Arc<Database>,
    timeout: Duration,
    node_locks: Arc<NodeLocks>,
    /// 当前仍在等待结果或超时的卸载表：上界为同时进行中的卸载节点数 N。
    in_flight: Mutex<HashMap<i64, InFlightUninstall>>,
    stop: CancellationToken,
    active_tasks: AtomicUsize,
    tasks_drained: Notify,
}

struct TaskGuard {
    core: Arc<NodeRemovalCore>,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        if self.core.active_tasks.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.core.tasks_drained.notify_waiters();
        }
    }
}

impl NodeRemovalCore {
    fn track_task(self: &Arc<Self>) -> TaskGuard {
        self.active_tasks.fetch_add(1, Ordering::AcqRel);
        TaskGuard {
            core: Arc::clone(self),
        }
    }

    fn take_in_flight(
        &self,
        node_id: i64,
        request_id: u64,
    ) -> Option<oneshot::Sender<BatchDeleteItem>> {
        let mut map = self.in_flight.lock().unwrap();
        if map
            .get(&node_id)
            .is_some_and(|entry| entry.request_id == request_id)
        {
            map.remove(&node_id).map(|entry| entry.tx)
        } else {
            None
        }
    }
}

/// 供 `AgentHub` 直接调用的卸载事件与结果处理器。
///
/// 不持有 `AgentHub` 引用，避免循环引用；直接由控制连接任务调用，不受 broadcast 滞后丢事件影响。
#[derive(Clone)]
pub(super) struct UninstallHandler {
    core: Arc<NodeRemovalCore>,
}

impl UninstallHandler {
    /// 待卸载节点在 `Welcome` 之后进入删除互斥串行段确认状态并下发 `Uninstall`（或按禁用恢复正常）。
    pub(super) async fn on_pending_node_connected(
        &self,
        hub: &AgentHub,
        node_id: i64,
        conn_id: u64,
    ) {
        let _guard = self.core.node_locks.lock(node_id).await;
        let target = match node::load_uninstall_target(&self.core.database, node_id).await {
            Ok(Some(target)) => target,
            Ok(None) => return,
            Err(error) => {
                tracing::error!(node_id, %error, "待卸载节点上线查询状态失败");
                return;
            }
        };
        if !target.uninstall_pending {
            hub.clear_uninstall_blocked(node_id);
            return;
        }
        if hub.active_connection_info(node_id).map(|(id, _)| id) != Some(conn_id) {
            return;
        }
        if target.remote_uninstall_disabled {
            if let Err(error) =
                node::record_pending_uninstall_disabled(&self.core.database, node_id).await
            {
                tracing::error!(node_id, %error, "记录待卸载节点已禁用远程卸载失败");
                return;
            }
            hub.clear_uninstall_blocked(node_id);
            return;
        }

        let request_id = hub.next_request_id();
        match hub.try_begin_uninstall(node_id, request_id) {
            Ok(actual_conn_id) if actual_conn_id == conn_id => {}
            Ok(_) => {
                hub.finish_uninstall(node_id, request_id);
                return;
            }
            Err(_) => return,
        }

        match node::begin_uninstall_dispatch(&self.core.database, node_id, request_id).await {
            Ok(true) => {}
            Ok(false) => {
                hub.finish_uninstall(node_id, request_id);
                return;
            }
            Err(error) => {
                hub.finish_uninstall(node_id, request_id);
                tracing::error!(node_id, request_id, %error, "持久化待卸载下发请求标识失败");
                return;
            }
        }

        let (result_tx, result_rx) = oneshot::channel();
        self.core.in_flight.lock().unwrap().insert(
            node_id,
            InFlightUninstall {
                request_id,
                tx: result_tx,
            },
        );

        if let Err(error) = hub
            .send_command(node_id, Payload::Uninstall(Uninstall { request_id }))
            .await
        {
            let _ = self.core.take_in_flight(node_id, request_id);
            hub.finish_uninstall(node_id, request_id);
            tracing::debug!(node_id, request_id, %error, "向待卸载节点补发 Uninstall 失败");
            return;
        }

        spawn_uninstall_watcher(
            hub.clone(),
            Arc::clone(&self.core),
            node_id,
            request_id,
            result_rx,
            None,
        );
    }

    /// 处理节点回报的 `UninstallResult`（含正常、迟到、重复与旧请求号结果，api.md §10.2）。
    pub(super) async fn handle_uninstall_result(
        &self,
        hub: &AgentHub,
        node_id: i64,
        result: &UninstallResult,
    ) {
        let _guard = self.core.node_locks.lock(node_id).await;
        let target = match node::load_uninstall_target(&self.core.database, node_id).await {
            Ok(Some(target)) => target,
            Ok(None) => return,
            Err(error) => {
                tracing::error!(node_id, %error, "查询节点卸载状态失败");
                return;
            }
        };
        if target.uninstall_request_id != Some(result.request_id) {
            return;
        }

        let detail = (!result.error.is_empty()).then(|| result.error.clone());
        match UninstallStatus::try_from(result.status) {
            Ok(UninstallStatus::Accepted) => {
                let deleted = match hub
                    .delete_node_if_uninstall_matches(node_id, result.request_id)
                    .await
                {
                    Ok(deleted) => deleted,
                    Err(error) => {
                        hub.finish_uninstall(node_id, result.request_id);
                        tracing::error!(
                            node_id,
                            request_id = result.request_id,
                            %error,
                            "节点回报 accepted 后删除节点数据失败"
                        );
                        if let Some(tx) = self.core.take_in_flight(node_id, result.request_id) {
                            let _ = tx.send(BatchDeleteItem::failed(
                                node_id,
                                ErrorCode::Internal,
                                None,
                            ));
                        }
                        return;
                    }
                };
                hub.finish_uninstall(node_id, result.request_id);
                if deleted {
                    if let Some(tx) = self.core.take_in_flight(node_id, result.request_id) {
                        let _ = tx.send(BatchDeleteItem::deleted(node_id));
                    }
                }
            }
            Ok(UninstallStatus::Disabled) => {
                let record = NodeErrorRecord {
                    code: "NODE_DISABLED".into(),
                    detail: detail.clone(),
                };
                if let Err(error) = node::record_uninstall_disabled(
                    &self.core.database,
                    node_id,
                    result.request_id,
                    record,
                )
                .await
                {
                    tracing::error!(
                        node_id,
                        request_id = result.request_id,
                        %error,
                        "记录节点禁用远程卸载失败"
                    );
                }
                hub.finish_uninstall(node_id, result.request_id);
                hub.clear_uninstall_blocked(node_id);
                if let Some(tx) = self.core.take_in_flight(node_id, result.request_id) {
                    let _ = tx.send(BatchDeleteItem::failed(
                        node_id,
                        ErrorCode::NodeDisabled,
                        detail,
                    ));
                }
            }
            Ok(UninstallStatus::Failed | UninstallStatus::Unspecified) | Err(_) => {
                let record = NodeErrorRecord {
                    code: "UPSTREAM_FAILED".into(),
                    detail: detail.clone(),
                };
                if let Err(error) = node::record_uninstall_failed(
                    &self.core.database,
                    node_id,
                    result.request_id,
                    record,
                )
                .await
                {
                    tracing::error!(
                        node_id,
                        request_id = result.request_id,
                        %error,
                        "记录节点卸载失败原因失败"
                    );
                }
                hub.finish_uninstall(node_id, result.request_id);
                if let Some(tx) = self.core.take_in_flight(node_id, result.request_id) {
                    let _ = tx.send(BatchDeleteItem::failed(
                        node_id,
                        ErrorCode::UpstreamFailed,
                        detail,
                    ));
                }
            }
        }
    }
}

fn spawn_uninstall_watcher(
    hub: AgentHub,
    core: Arc<NodeRemovalCore>,
    node_id: i64,
    request_id: u64,
    mut result_rx: oneshot::Receiver<BatchDeleteItem>,
    http_tx: Option<oneshot::Sender<BatchDeleteItem>>,
) {
    let task_guard = core.track_task();
    tokio::spawn(async move {
        let _task_guard = task_guard;
        let outcome = tokio::select! {
            biased;
            () = core.stop.cancelled() => {
                let _ = core.take_in_flight(node_id, request_id);
                hub.finish_uninstall(node_id, request_id);
                return;
            }
            received = &mut result_rx => match received {
                Ok(item) => item,
                Err(_) => return,
            },
            () = tokio::time::sleep(core.timeout) => {
                let _guard = core.node_locks.lock(node_id).await;
                if let Ok(item) = result_rx.try_recv() {
                    item
                } else {
                    let _ = core.take_in_flight(node_id, request_id);
                    hub.finish_uninstall(node_id, request_id);
                    if let Err(error) =
                        node::record_uninstall_timeout(&core.database, node_id, request_id).await
                    {
                        tracing::error!(node_id, request_id, %error, "记录节点卸载超时失败");
                    }
                    BatchDeleteItem::failed(node_id, ErrorCode::NodeTimeout, None)
                }
            }
        };
        if let Some(tx) = http_tx {
            let _ = tx.send(outcome);
        }
    });
}

/// 节点删除与远程卸载服务（M24、API25）。
#[derive(Clone)]
pub struct NodeRemovalService {
    hub: AgentHub,
    core: Arc<NodeRemovalCore>,
}

impl NodeRemovalService {
    pub fn new(database: Arc<Database>, hub: AgentHub) -> Self {
        Self::with_config(database, hub, NodeRemovalConfig::default())
    }

    pub fn with_config(database: Arc<Database>, hub: AgentHub, config: NodeRemovalConfig) -> Self {
        Self {
            hub,
            core: Arc::new(NodeRemovalCore {
                database,
                timeout: config.uninstall_timeout,
                node_locks: Arc::new(NodeLocks::default()),
                in_flight: Mutex::new(HashMap::new()),
                stop: CancellationToken::new(),
                active_tasks: AtomicUsize::new(0),
                tasks_drained: Notify::new(),
            }),
        }
    }

    pub(super) fn handler(&self) -> UninstallHandler {
        UninstallHandler {
            core: Arc::clone(&self.core),
        }
    }

    /// 停机时取消所有等待超时的卸载任务并等待退出，释放数据库连接引用。
    pub async fn shutdown(&self) {
        self.core.stop.cancel();
        while self.core.active_tasks.load(Ordering::Acquire) > 0 {
            let notified = self.core.tasks_drained.notified();
            if self.core.active_tasks.load(Ordering::Acquire) == 0 {
                break;
            }
            notified.await;
        }
    }

    async fn delete_only(&self, ids: Vec<i64>, owner_id: Option<i64>) -> Result<(), ApiError> {
        let mut sorted = ids;
        sorted.sort_unstable();
        sorted.dedup();

        let mut guards = Vec::with_capacity(sorted.len());
        for &id in &sorted {
            guards.push(self.core.node_locks.lock(id).await);
        }

        if internal(
            node::load_uninstall_targets(&self.core.database, sorted.clone(), owner_id).await,
        )?
        .is_none()
        {
            return Err(not_found());
        }

        if sorted
            .iter()
            .any(|&id| self.hub.is_uninstall_in_progress(id))
        {
            return Err(ApiError::new(ErrorCode::Conflict, "节点正在卸载中"));
        }

        if !internal(self.hub.delete_nodes(sorted, owner_id).await)? {
            return Err(not_found());
        }
        Ok(())
    }

    async fn uninstall_one(
        &self,
        node_id: i64,
        owner_id: Option<i64>,
        offline_action: Option<OfflineAction>,
    ) -> BatchDeleteItem {
        let wait_rx = {
            let _guard = self.core.node_locks.lock(node_id).await;
            if self.hub.is_uninstall_in_progress(node_id) {
                return BatchDeleteItem::failed(node_id, ErrorCode::Conflict, None);
            }

            let target = match node::load_uninstall_target(&self.core.database, node_id).await {
                Ok(Some(target)) => target,
                Ok(None) => return BatchDeleteItem::deleted(node_id),
                Err(error) => {
                    tracing::error!(node_id, %error, "查询卸载节点状态失败");
                    return BatchDeleteItem::failed(node_id, ErrorCode::Internal, None);
                }
            };

            if owner_id.is_some_and(|owner| owner != target.owner_id) {
                return BatchDeleteItem::failed(node_id, ErrorCode::NotFound, None);
            }

            if target.remote_uninstall_disabled {
                return BatchDeleteItem::failed(node_id, ErrorCode::NodeDisabled, None);
            }

            if offline_action == Some(OfflineAction::DeleteNow) {
                return match self.hub.delete_nodes(vec![node_id], owner_id).await {
                    Ok(_) => BatchDeleteItem::deleted(node_id),
                    Err(error) => {
                        tracing::error!(node_id, %error, "立即删除节点数据失败");
                        BatchDeleteItem::failed(node_id, ErrorCode::Internal, None)
                    }
                };
            }

            match self
                .dispatch_or_mark_pending(node_id, &target.uuid, offline_action)
                .await
            {
                DispatchStep::Immediate(item) => return item,
                DispatchStep::Wait(rx) => rx,
            }
        };

        match wait_rx.await {
            Ok(item) => item,
            Err(_) => BatchDeleteItem::failed(node_id, ErrorCode::Internal, None),
        }
    }

    async fn dispatch_or_mark_pending(
        &self,
        node_id: i64,
        uuid: &str,
        offline_action: Option<OfflineAction>,
    ) -> DispatchStep {
        // 至多尝试两轮：若首轮判定离线但 `mark_uninstall_pending_if_offline` 发现节点刚好上线，
        // 则立刻转入在线下发。
        for _ in 0..2 {
            let request_id = self.hub.next_request_id();
            match self.hub.try_begin_uninstall(node_id, request_id) {
                Err(BeginUninstallError::InProgress) => {
                    return DispatchStep::Immediate(BatchDeleteItem::failed(
                        node_id,
                        ErrorCode::Conflict,
                        None,
                    ));
                }
                Err(BeginUninstallError::Offline) => match offline_action {
                    None => {
                        return DispatchStep::Immediate(BatchDeleteItem::failed(
                            node_id,
                            ErrorCode::NodeOffline,
                            None,
                        ));
                    }
                    Some(OfflineAction::Wait) => {
                        match self
                            .hub
                            .mark_uninstall_pending_if_offline(node_id, uuid)
                            .await
                        {
                            Ok(MarkPendingOutcome::Marked) => {
                                return DispatchStep::Immediate(BatchDeleteItem::pending(node_id));
                            }
                            Ok(MarkPendingOutcome::NotFound) => {
                                return DispatchStep::Immediate(BatchDeleteItem::deleted(node_id));
                            }
                            Ok(MarkPendingOutcome::Online) => continue,
                            Err(error) => {
                                tracing::error!(node_id, %error, "标记节点待卸载失败");
                                return DispatchStep::Immediate(BatchDeleteItem::failed(
                                    node_id,
                                    ErrorCode::Internal,
                                    None,
                                ));
                            }
                        }
                    }
                    Some(OfflineAction::DeleteNow) => unreachable!("delete_now 已在上游分支处理"),
                },
                Ok(_) => {
                    match node::begin_uninstall_dispatch(&self.core.database, node_id, request_id)
                        .await
                    {
                        Ok(true) => {}
                        Ok(false) => {
                            self.hub.finish_uninstall(node_id, request_id);
                            return DispatchStep::Immediate(BatchDeleteItem::deleted(node_id));
                        }
                        Err(error) => {
                            self.hub.finish_uninstall(node_id, request_id);
                            tracing::error!(node_id, request_id, %error, "写入卸载请求标识失败");
                            return DispatchStep::Immediate(BatchDeleteItem::failed(
                                node_id,
                                ErrorCode::Internal,
                                None,
                            ));
                        }
                    }

                    let (result_tx, result_rx) = oneshot::channel();
                    self.core.in_flight.lock().unwrap().insert(
                        node_id,
                        InFlightUninstall {
                            request_id,
                            tx: result_tx,
                        },
                    );

                    match self
                        .hub
                        .send_command(node_id, Payload::Uninstall(Uninstall { request_id }))
                        .await
                    {
                        Ok(()) => {
                            let (http_tx, http_rx) = oneshot::channel();
                            spawn_uninstall_watcher(
                                self.hub.clone(),
                                Arc::clone(&self.core),
                                node_id,
                                request_id,
                                result_rx,
                                Some(http_tx),
                            );
                            return DispatchStep::Wait(http_rx);
                        }
                        Err(CommandError::NodeOffline | CommandError::SendFailed) => {
                            let _ = self.core.take_in_flight(node_id, request_id);
                            self.hub.finish_uninstall(node_id, request_id);
                            match offline_action {
                                None => {
                                    return DispatchStep::Immediate(BatchDeleteItem::failed(
                                        node_id,
                                        ErrorCode::NodeOffline,
                                        None,
                                    ));
                                }
                                Some(OfflineAction::Wait) => {
                                    match self
                                        .hub
                                        .mark_uninstall_pending_if_offline(node_id, uuid)
                                        .await
                                    {
                                        Ok(MarkPendingOutcome::Marked) => {
                                            return DispatchStep::Immediate(
                                                BatchDeleteItem::pending(node_id),
                                            );
                                        }
                                        Ok(MarkPendingOutcome::NotFound) => {
                                            return DispatchStep::Immediate(
                                                BatchDeleteItem::deleted(node_id),
                                            );
                                        }
                                        Ok(MarkPendingOutcome::Online) => continue,
                                        Err(error) => {
                                            tracing::error!(node_id, %error, "标记节点待卸载失败");
                                            return DispatchStep::Immediate(
                                                BatchDeleteItem::failed(
                                                    node_id,
                                                    ErrorCode::Internal,
                                                    None,
                                                ),
                                            );
                                        }
                                    }
                                }
                                Some(OfflineAction::DeleteNow) => {
                                    unreachable!("delete_now 已在上游分支处理")
                                }
                            }
                        }
                        Err(error) => {
                            let _ = self.core.take_in_flight(node_id, request_id);
                            self.hub.finish_uninstall(node_id, request_id);
                            tracing::error!(node_id, request_id, %error, "发送卸载指令失败");
                            return DispatchStep::Immediate(BatchDeleteItem::failed(
                                node_id,
                                ErrorCode::Internal,
                                None,
                            ));
                        }
                    }
                }
            }
        }

        DispatchStep::Immediate(BatchDeleteItem::failed(
            node_id,
            ErrorCode::NodeOffline,
            None,
        ))
    }
}

enum DispatchStep {
    Immediate(BatchDeleteItem),
    Wait(oneshot::Receiver<BatchDeleteItem>),
}

pub(super) fn mount(router: Router) -> Router {
    router.route("/api/v1/servers/batch-delete", post(batch_delete))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OfflineAction {
    Wait,
    DeleteNow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum BatchDeleteStatus {
    Deleted,
    PendingUninstall,
    Failed,
}

#[derive(Clone, Serialize)]
struct BatchDeleteItem {
    id: i64,
    status: BatchDeleteStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<ErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

impl BatchDeleteItem {
    fn deleted(id: i64) -> Self {
        Self {
            id,
            status: BatchDeleteStatus::Deleted,
            code: None,
            detail: None,
        }
    }

    fn pending(id: i64) -> Self {
        Self {
            id,
            status: BatchDeleteStatus::PendingUninstall,
            code: None,
            detail: None,
        }
    }

    fn failed(id: i64, code: ErrorCode, detail: Option<String>) -> Self {
        Self {
            id,
            status: BatchDeleteStatus::Failed,
            code: Some(code),
            detail,
        }
    }
}

#[derive(Serialize)]
struct BatchDeleteResponse {
    results: Vec<BatchDeleteItem>,
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "节点不存在")
}

fn internal<T>(result: CoreResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        tracing::error!(%error, "节点删除存储操作失败");
        ApiError::new(ErrorCode::Internal, "节点删除存储操作失败")
    })
}

type Fields = BTreeMap<String, String>;

fn field<T: serde::de::DeserializeOwned>(
    body: &mut Map<String, Value>,
    name: &str,
    fields: &mut Fields,
) -> Option<T> {
    let value = body.remove(name)?;
    match serde_json::from_value(value) {
        Ok(value) => Some(value),
        Err(_) => {
            fields.insert(name.to_owned(), "invalid".into());
            None
        }
    }
}

struct ParsedBatchDelete {
    ids: Vec<i64>,
    uninstall: bool,
    offline_action: Option<OfflineAction>,
}

fn parse_batch_delete(value: Value) -> Result<ParsedBatchDelete, ApiError> {
    let mut body = match value {
        Value::Object(object) => object,
        _ => return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    };
    let mut fields = Fields::new();
    let ids: Option<Vec<i64>> = field(&mut body, "ids", &mut fields);
    let uninstall: Option<bool> = field(&mut body, "uninstall", &mut fields);
    let offline_action_raw: Option<String> = field(&mut body, "offline_action", &mut fields);

    if ids.is_none() && !fields.contains_key("ids") {
        fields.insert("ids".into(), "required".into());
    }
    if ids
        .as_ref()
        .is_some_and(|ids| ids.is_empty() || ids.iter().any(|&id| id <= 0))
    {
        fields.insert("ids".into(), "invalid".into());
    }
    let offline_action = match offline_action_raw.as_deref() {
        None => None,
        Some("wait") => Some(OfflineAction::Wait),
        Some("delete_now") => Some(OfflineAction::DeleteNow),
        Some(_) => {
            fields.insert("offline_action".into(), "invalid".into());
            None
        }
    };
    if !fields.is_empty() {
        return Err(ApiError::validation("请检查请求字段", fields));
    }

    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for id in ids.expect("已校验 ids") {
        if seen.insert(id) {
            unique.push(id);
        }
    }
    Ok(ParsedBatchDelete {
        ids: unique,
        uninstall: uninstall.unwrap_or(false),
        offline_action,
    })
}

async fn batch_delete(
    auth: AuthUser,
    Extension(removal): Extension<NodeRemovalService>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let req = parse_batch_delete(value)?;
    let owner_id = (!auth.is_admin()).then(|| auth.user().id);

    if !req.uninstall {
        removal.delete_only(req.ids, owner_id).await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    }

    if internal(
        node::load_uninstall_targets(&removal.core.database, req.ids.clone(), owner_id).await,
    )?
    .is_none()
    {
        return Err(not_found());
    }

    let tasks: Vec<_> = req
        .ids
        .into_iter()
        .map(|id| {
            let service = removal.clone();
            let task_guard = service.core.track_task();
            let handle = tokio::spawn(async move {
                let _task_guard = task_guard;
                service
                    .uninstall_one(id, owner_id, req.offline_action)
                    .await
            });
            (id, handle)
        })
        .collect();

    let results = join_all(tasks.into_iter().map(|(id, handle)| async move {
        match handle.await {
            Ok(item) => item,
            Err(error) => {
                tracing::error!(node_id = id, %error, "节点卸载任务异常结束");
                BatchDeleteItem::failed(id, ErrorCode::Internal, None)
            }
        }
    }))
    .await;

    Ok(ok_data(BatchDeleteResponse { results }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{
        account::AuthContext,
        agent::{self, AgentConfig},
        http::ClientIp,
        listeners::{LocalPort, PortClosing},
        node_upgrade::{self, NodeUpgradeConfig, NodeUpgradeService},
        server_management,
        snapshot::SnapshotStore,
    };
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use futures_util::{SinkExt, StreamExt};
    use pikalot_core::{
        account::{self, CreatedSession},
        storage::{initialize, migrations, Database, InitOptions, MAIN_DB_FILENAME},
    };
    use pikalot_protocol::{Envelope, Hello, RejectReason};
    use prost::Message as _;
    use serde_json::json;
    use std::net::SocketAddr;
    use tokio::{net::TcpListener, task::JoinHandle, time::timeout};
    use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};
    use tower::ServiceExt;

    const MEMBER_SECRET: &str = "member-secret-removal-0123456789";

    struct TestServer {
        addr: SocketAddr,
        db: Arc<Database>,
        hub: AgentHub,
        removal: NodeRemovalService,
        router: Router,
        admin: CreatedSession,
        member: CreatedSession,
        admin_secret: String,
        port_closing: CancellationToken,
        upgrade_stop: CancellationToken,
        upgrade_worker: JoinHandle<()>,
        server_task: JoinHandle<()>,
        _dir: tempfile::TempDir,
    }

    impl TestServer {
        async fn start(uninstall_timeout: Duration) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(MAIN_DB_FILENAME);
            initialize(
                &path,
                &[migrations::core()],
                InitOptions {
                    panel_port: 8008,
                    agent_address: "example.com:8008",
                    agent_tls: false,
                    site_name: "测试站点",
                    admin_user: "admin",
                    password: Some("adminpass"),
                },
            )
            .unwrap();
            let db = Arc::new(Database::open(path).unwrap());
            let member_hash = account::hash_password("memberpass").unwrap();
            db.write(move |tx| {
                tx.execute(
                    "INSERT INTO users (id, username, password_hash, role, agent_secret)
                     VALUES (2, 'member', ?1, 'member', ?2)",
                    (member_hash, MEMBER_SECRET),
                )?;
                Ok(())
            })
            .await
            .unwrap();
            Self::start_with_db(dir, db, uninstall_timeout).await
        }

        async fn start_with_db(
            dir: tempfile::TempDir,
            db: Arc<Database>,
            uninstall_timeout: Duration,
        ) -> Self {
            let admin_secret: String = db
                .read(|conn| {
                    Ok(conn.query_row(
                        "SELECT agent_secret FROM users WHERE username = 'admin'",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .await
                .unwrap();

            let now = 1_000_000_i64;
            let ip = "192.0.2.1";
            let admin = account::login(&db, "admin", "adminpass", ip, now)
                .await
                .unwrap();
            let member = account::login(&db, "member", "memberpass", ip, now)
                .await
                .unwrap();

            let hub = AgentHub::with_config(
                db.clone(),
                AgentConfig {
                    master_protocol_version: 2,
                    ..AgentConfig::default()
                },
                Arc::new(move || now),
            );
            hub.load_from_db().await.unwrap();

            let upgrade = NodeUpgradeService::with_config(
                db.clone(),
                hub.clone(),
                NodeUpgradeConfig {
                    target_agent_version: Some("1.2.3".into()),
                    startup_delay: Duration::from_secs(60),
                },
            );
            hub.register_update_result_recorder(upgrade.result_recorder());

            let removal = NodeRemovalService::with_config(
                db.clone(),
                hub.clone(),
                NodeRemovalConfig { uninstall_timeout },
            );
            hub.register_uninstall_handler(removal.handler());

            let snapshot = SnapshotStore::new(db.clone(), hub.clone(), 3);
            hub.register_history_evictor(snapshot.history_evictor());

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let port_closing = CancellationToken::new();

            let ws_router = agent::mount(Router::new())
                .layer(Extension(hub.clone()))
                .layer(Extension(ClientIp(ip.parse().unwrap())))
                .layer(Extension(PortClosing(port_closing.clone())))
                .layer(Extension(LocalPort(addr.port())));

            let server_task = tokio::spawn(async move {
                let _ = axum::serve(listener, ws_router).await;
            });

            let upgrade_stop = CancellationToken::new();
            let upgrade_worker = tokio::spawn(upgrade.clone().run_loop(upgrade_stop.clone()));

            let router = mount(node_upgrade::mount(server_management::mount(Router::new())))
                .layer(Extension(hub.clone()))
                .layer(Extension(snapshot))
                .layer(Extension(upgrade))
                .layer(Extension(removal.clone()))
                .layer(Extension(AuthContext::with_clock(
                    db.clone(),
                    Arc::new(move || now),
                )))
                .layer(Extension(ClientIp(ip.parse().unwrap())));

            Self {
                addr,
                db,
                hub,
                removal,
                router,
                admin,
                member,
                admin_secret,
                port_closing,
                upgrade_stop,
                upgrade_worker,
                server_task,
                _dir: dir,
            }
        }

        async fn connect_agent(&self, hello: Hello) -> FakeAgent {
            let url = format!("ws://{}/agent/v1/ws", self.addr);
            let (mut ws, _) = connect_async(url).await.unwrap();
            let bytes = Envelope {
                payload: Some(Payload::Hello(hello)),
            }
            .encode_to_vec();
            ws.send(WsMessage::Binary(bytes.into())).await.unwrap();
            let frame = timeout(Duration::from_secs(3), ws.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let WsMessage::Binary(data) = frame else {
                panic!("预期二进制 Welcome 帧");
            };
            let env = Envelope::decode(data.as_ref()).unwrap();
            assert!(matches!(env.payload, Some(Payload::Welcome(_))));
            FakeAgent { ws }
        }

        async fn connect_expect_reject(&self, hello: Hello) -> RejectReason {
            let url = format!("ws://{}/agent/v1/ws", self.addr);
            let (mut ws, _) = connect_async(url).await.unwrap();
            let bytes = Envelope {
                payload: Some(Payload::Hello(hello)),
            }
            .encode_to_vec();
            ws.send(WsMessage::Binary(bytes.into())).await.unwrap();
            let frame = timeout(Duration::from_secs(3), ws.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let WsMessage::Binary(data) = frame else {
                panic!("预期二进制 Reject 帧");
            };
            let env = Envelope::decode(data.as_ref()).unwrap();
            match env.payload {
                Some(Payload::Reject(reject)) => RejectReason::try_from(reject.reason).unwrap(),
                other => panic!("预期 Reject，实际 {other:?}"),
            }
        }

        async fn request(
            &self,
            session: &CreatedSession,
            method: &str,
            path: &str,
            body: Value,
        ) -> (StatusCode, Value) {
            let req = Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", format!("pikalot_session={}", session.token))
                .header("x-csrf-token", &session.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let resp = self.router.clone().oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            (
                status,
                if bytes.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes).unwrap()
                },
            )
        }

        async fn node_id_by_uuid(&self, uuid: &str) -> Option<i64> {
            let uuid = uuid.to_ascii_lowercase();
            self.db
                .read(move |conn| {
                    let mut stmt = conn.prepare("SELECT id FROM nodes WHERE uuid = ?1")?;
                    let mut rows = stmt.query([uuid])?;
                    Ok(rows.next()?.map(|r| r.get(0)).transpose()?)
                })
                .await
                .unwrap()
        }

        async fn uninstall_row(&self, node_id: i64) -> Option<(bool, bool, Option<String>)> {
            self.db
                .read(move |conn| {
                    let mut stmt = conn.prepare(
                        "SELECT remote_uninstall_disabled, uninstall_pending, uninstall_error
                         FROM nodes WHERE id = ?1",
                    )?;
                    let mut rows = stmt.query([node_id])?;
                    rows.next()?
                        .map(|r| {
                            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                            ))
                        })
                        .transpose()
                })
                .await
                .unwrap()
        }

        async fn shutdown_keep_db(self) -> (tempfile::TempDir, Arc<Database>) {
            self.upgrade_stop.cancel();
            self.upgrade_worker.await.unwrap();
            self.port_closing.cancel();
            self.hub.shutdown().await;
            self.removal.shutdown().await;
            self.server_task.abort();
            (self._dir, self.db)
        }

        async fn shutdown(self) {
            let _ = self.shutdown_keep_db().await;
        }
    }

    struct FakeAgent {
        ws: tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    }

    impl FakeAgent {
        async fn recv_payload(&mut self, wait: Duration) -> Option<Payload> {
            match timeout(wait, self.ws.next()).await {
                Ok(Some(Ok(WsMessage::Binary(bytes)))) => {
                    Envelope::decode(bytes.as_ref()).unwrap().payload
                }
                _ => None,
            }
        }

        async fn send_payload(&mut self, payload: Payload) {
            let bytes = Envelope {
                payload: Some(payload),
            }
            .encode_to_vec();
            self.ws.send(WsMessage::Binary(bytes.into())).await.unwrap();
        }

        async fn close(mut self) {
            let _ = self.ws.close(None).await;
        }
    }

    fn make_hello(secret: &str, uuid: &str, protocol_version: u32, disabled: bool) -> Hello {
        Hello {
            protocol_version,
            agent_version: "0.1.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            secret: secret.into(),
            uuid: uuid.into(),
            server_address: "example.com:8008".into(),
            tls: false,
            force_update_disabled: false,
            remote_uninstall_disabled: disabled,
            probe: false,
        }
    }

    #[tokio::test]
    async fn delete_only_and_batch_permissions() {
        let server = TestServer::start(Duration::from_secs(2)).await;
        let uuid_admin = "550e8400-e29b-41d4-a716-446655440101";
        let uuid_member = "550e8400-e29b-41d4-a716-446655440102";

        let mut agent_admin = server
            .connect_agent(make_hello(&server.admin_secret, uuid_admin, 2, false))
            .await;
        let _agent_member = server
            .connect_agent(make_hello(MEMBER_SECRET, uuid_member, 2, false))
            .await;
        let id_admin = server.node_id_by_uuid(uuid_admin).await.unwrap();
        let id_member = server.node_id_by_uuid(uuid_member).await.unwrap();

        // 成员跨权批删（uninstall=false 与 uninstall=true 均整体 404，全部不执行）
        for uninstall in [false, true] {
            let (status, body) = server
                .request(
                    &server.member,
                    "POST",
                    "/api/v1/servers/batch-delete",
                    json!({"ids": [id_member, id_admin], "uninstall": uninstall}),
                )
                .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(body["error"]["code"], "NOT_FOUND");
        }
        assert!(server.node_id_by_uuid(uuid_member).await.is_some());
        assert!(server.node_id_by_uuid(uuid_admin).await.is_some());

        // 不勾选卸载只删数据：不发 Uninstall，直接 204 并断开连接
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/batch-delete",
                json!({"ids": [id_admin], "uninstall": false}),
            )
            .await;
        assert_eq!((status, body), (StatusCode::NO_CONTENT, Value::Null));
        assert!(server.node_id_by_uuid(uuid_admin).await.is_none());
        assert!(agent_admin
            .recv_payload(Duration::from_millis(200))
            .await
            .is_none());

        server.shutdown().await;
    }

    #[tokio::test]
    async fn online_uninstall_waits_for_accepted_and_runs_concurrently() {
        let server = TestServer::start(Duration::from_secs(2)).await;
        let uuid_a = "550e8400-e29b-41d4-a716-446655440201";
        let uuid_b = "550e8400-e29b-41d4-a716-446655440202";

        // 节点 B 故意用不匹配的协议版本（1 != 2），验证基础通道卸载不受版本不一致影响
        let mut agent_a = server
            .connect_agent(make_hello(&server.admin_secret, uuid_a, 2, false))
            .await;
        let mut agent_b = server
            .connect_agent(make_hello(&server.admin_secret, uuid_b, 1, false))
            .await;
        let id_a = server.node_id_by_uuid(uuid_a).await.unwrap();
        let id_b = server.node_id_by_uuid(uuid_b).await.unwrap();

        let router = server.router.clone();
        let admin = server.admin.clone();
        let req_task = tokio::spawn(async move {
            let req = Request::builder()
                .method("POST")
                .uri("/api/v1/servers/batch-delete")
                .header("cookie", format!("pikalot_session={}", admin.token))
                .header("x-csrf-token", &admin.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"ids": [id_a, id_b], "uninstall": true}).to_string(),
                ))
                .unwrap();
            let resp = router.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        });

        // 两个在线节点并发收到 Uninstall
        let Some(Payload::Uninstall(u_a)) = agent_a.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("节点 A 未收到 Uninstall");
        };
        let Some(Payload::Uninstall(u_b)) = agent_b.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("节点 B 未收到 Uninstall");
        };
        assert!(u_a.request_id > 0 && u_b.request_id > 0 && u_a.request_id != u_b.request_id);

        // 回报 accepted 前节点仍保留在库中
        assert!(server.node_id_by_uuid(uuid_a).await.is_some());
        assert!(server.node_id_by_uuid(uuid_b).await.is_some());

        agent_a
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_a.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;
        agent_b
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_b.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;

        let (status, body) = req_task.await.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([
                {"id": id_a, "status": "deleted"},
                {"id": id_b, "status": "deleted"},
            ])
        );
        assert!(server.node_id_by_uuid(uuid_a).await.is_none());
        assert!(server.node_id_by_uuid(uuid_b).await.is_none());

        server.shutdown().await;
    }

    #[tokio::test]
    async fn disabled_and_failed_retain_node_and_record_errors() {
        let server = TestServer::start(Duration::from_secs(2)).await;
        let uuid_pre_disabled = "550e8400-e29b-41d4-a716-446655440301";
        let uuid_reply_disabled = "550e8400-e29b-41d4-a716-446655440302";
        let uuid_reply_failed = "550e8400-e29b-41d4-a716-446655440303";

        let mut agent_pre = server
            .connect_agent(make_hello(&server.admin_secret, uuid_pre_disabled, 2, true))
            .await;
        let mut agent_dis = server
            .connect_agent(make_hello(
                &server.admin_secret,
                uuid_reply_disabled,
                2,
                false,
            ))
            .await;
        let mut agent_fail = server
            .connect_agent(make_hello(
                &server.admin_secret,
                uuid_reply_failed,
                2,
                false,
            ))
            .await;

        let id_pre = server.node_id_by_uuid(uuid_pre_disabled).await.unwrap();
        let id_dis = server.node_id_by_uuid(uuid_reply_disabled).await.unwrap();
        let id_fail = server.node_id_by_uuid(uuid_reply_failed).await.unwrap();

        let router = server.router.clone();
        let admin = server.admin.clone();
        let req_task = tokio::spawn(async move {
            let req = Request::builder()
                .method("POST")
                .uri("/api/v1/servers/batch-delete")
                .header("cookie", format!("pikalot_session={}", admin.token))
                .header("x-csrf-token", &admin.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"ids": [id_pre, id_dis, id_fail], "uninstall": true}).to_string(),
                ))
                .unwrap();
            let resp = router.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        });

        let Some(Payload::Uninstall(u_dis)) = agent_dis.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("预期节点收到 Uninstall");
        };
        let Some(Payload::Uninstall(u_fail)) =
            agent_fail.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("预期节点收到 Uninstall");
        };
        // 预先禁用的节点不得收到 Uninstall
        assert!(agent_pre
            .recv_payload(Duration::from_millis(80))
            .await
            .is_none());

        agent_dis
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_dis.request_id,
                status: UninstallStatus::Disabled as i32,
                error: "disabled in config".into(),
            }))
            .await;
        agent_fail
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_fail.request_id,
                status: 99, // 未知枚举按 failed 处理
                error: "busy updating".into(),
            }))
            .await;

        let (status, body) = req_task.await.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([
                {"id": id_pre, "status": "failed", "code": "NODE_DISABLED"},
                {"id": id_dis, "status": "failed", "code": "NODE_DISABLED", "detail": "disabled in config"},
                {"id": id_fail, "status": "failed", "code": "UPSTREAM_FAILED", "detail": "busy updating"},
            ])
        );

        // 下发前判定的 NODE_DISABLED 不写 uninstall_error
        assert_eq!(
            server.uninstall_row(id_pre).await,
            Some((true, false, None))
        );
        // 回报 disabled 置 remote_uninstall_disabled=1 并记错误
        assert_eq!(
            server.uninstall_row(id_dis).await,
            Some((
                true,
                false,
                Some(r#"{"code":"NODE_DISABLED","detail":"disabled in config"}"#.into())
            ))
        );
        // 回报失败（含未知状态）记 UPSTREAM_FAILED
        assert_eq!(
            server.uninstall_row(id_fail).await,
            Some((
                false,
                false,
                Some(r#"{"code":"UPSTREAM_FAILED","detail":"busy updating"}"#.into())
            ))
        );

        server.shutdown().await;
    }

    #[tokio::test]
    async fn offline_wait_reconnect_and_master_restart_persistence() {
        let server = TestServer::start(Duration::from_secs(2)).await;
        let uuid_wait = "550e8400-e29b-41d4-a716-446655440401";
        let uuid_hello_dis = "550e8400-e29b-41d4-a716-446655440402";

        let agent_wait = server
            .connect_agent(make_hello(&server.admin_secret, uuid_wait, 1, false))
            .await;
        let agent_hdis = server
            .connect_agent(make_hello(&server.admin_secret, uuid_hello_dis, 2, false))
            .await;
        let id_wait = server.node_id_by_uuid(uuid_wait).await.unwrap();
        let id_hdis = server.node_id_by_uuid(uuid_hello_dis).await.unwrap();
        agent_wait.close().await;
        agent_hdis.close().await;

        // 等连接注销
        for _ in 0..50 {
            if server.hub.active_connection_info(id_wait).is_none()
                && server.hub.active_connection_info(id_hdis).is_none()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // 未给 offline_action 返回 NODE_OFFLINE 且不写 uninstall_error
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/batch-delete",
                json!({"ids": [id_wait], "uninstall": true}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([{"id": id_wait, "status": "failed", "code": "NODE_OFFLINE"}])
        );
        assert_eq!(
            server.uninstall_row(id_wait).await,
            Some((false, false, None))
        );

        // offline_action = wait 置待卸载
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/batch-delete",
                json!({"ids": [id_wait, id_hdis], "uninstall": true, "offline_action": "wait"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([
                {"id": id_wait, "status": "pending_uninstall"},
                {"id": id_hdis, "status": "pending_uninstall"},
            ])
        );

        // 待卸载节点：API30 返回 CONFLICT
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/force-update",
                json!({"ids": [id_wait]}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([{"id": id_wait, "ok": false, "code": "CONFLICT"}])
        );

        // 模拟主控重启：同一数据库新建 AgentHub + NodeRemovalService
        let (dir, db) = server.shutdown_keep_db().await;
        let server = TestServer::start_with_db(dir, db, Duration::from_secs(2)).await;
        assert_eq!(
            server.uninstall_row(id_wait).await,
            Some((false, true, None))
        );

        // 其他用户密钥被拒绝，待卸载保持
        let reason = server
            .connect_expect_reject(make_hello(MEMBER_SECRET, uuid_wait, 1, false))
            .await;
        assert_eq!(reason, RejectReason::OwnerMismatch);
        assert_eq!(
            server.uninstall_row(id_wait).await,
            Some((false, true, None))
        );

        // 节点 2 重连且 Hello 报告已禁用：不下发 Uninstall，清除待卸载并记录 NODE_DISABLED
        let mut agent_hdis = server
            .connect_agent(make_hello(&server.admin_secret, uuid_hello_dis, 2, true))
            .await;
        assert!(agent_hdis
            .recv_payload(Duration::from_millis(80))
            .await
            .is_none());
        assert_eq!(
            server.uninstall_row(id_hdis).await,
            Some((true, false, Some(r#"{"code":"NODE_DISABLED"}"#.into())))
        );

        // 节点 1（协议版本 1 != 2）重连：不受 60 秒升级延迟限制，立即收到 Uninstall
        let mut agent_wait = server
            .connect_agent(make_hello(&server.admin_secret, uuid_wait, 1, false))
            .await;
        let Some(Payload::Uninstall(u1)) = agent_wait.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("待卸载节点重连后未收到 Uninstall");
        };
        // 回报 failed：保持待卸载并记录原因
        agent_wait
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u1.request_id,
                status: UninstallStatus::Failed as i32,
                error: "temp error".into(),
            }))
            .await;
        for _ in 0..50 {
            if server
                .uninstall_row(id_wait)
                .await
                .and_then(|r| r.2)
                .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            server.uninstall_row(id_wait).await,
            Some((
                false,
                true,
                Some(r#"{"code":"UPSTREAM_FAILED","detail":"temp error"}"#.into())
            ))
        );
        agent_wait.close().await;

        // 下次重连再次下发，回报 accepted 后删除节点数据
        let mut agent_wait2 = server
            .connect_agent(make_hello(&server.admin_secret, uuid_wait, 1, false))
            .await;
        let Some(Payload::Uninstall(u2)) = agent_wait2.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("待卸载节点再次重连后未收到 Uninstall");
        };
        assert_ne!(u1.request_id, u2.request_id);
        agent_wait2
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u2.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;
        for _ in 0..50 {
            if server.node_id_by_uuid(uuid_wait).await.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(server.node_id_by_uuid(uuid_wait).await.is_none());

        server.shutdown().await;
    }

    #[tokio::test]
    async fn delete_now_deletes_online_node_without_uninstalling() {
        let server = TestServer::start(Duration::from_secs(2)).await;
        let uuid = "550e8400-e29b-41d4-a716-446655440501";
        let mut agent = server
            .connect_agent(make_hello(&server.admin_secret, uuid, 2, false))
            .await;
        let id = server.node_id_by_uuid(uuid).await.unwrap();

        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/batch-delete",
                json!({"ids": [id], "uninstall": true, "offline_action": "delete_now"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([{"id": id, "status": "deleted"}])
        );
        assert!(server.node_id_by_uuid(uuid).await.is_none());
        assert!(agent
            .recv_payload(Duration::from_millis(100))
            .await
            .is_none());

        server.shutdown().await;
    }

    #[tokio::test]
    async fn timeout_late_result_and_stale_request_id_ignored() {
        let server = TestServer::start(Duration::from_millis(120)).await;
        let uuid_late = "550e8400-e29b-41d4-a716-446655440601";
        let uuid_stale = "550e8400-e29b-41d4-a716-446655440602";

        let mut agent_late = server
            .connect_agent(make_hello(&server.admin_secret, uuid_late, 2, false))
            .await;
        let mut agent_stale = server
            .connect_agent(make_hello(&server.admin_secret, uuid_stale, 2, false))
            .await;
        let id_late = server.node_id_by_uuid(uuid_late).await.unwrap();
        let id_stale = server.node_id_by_uuid(uuid_stale).await.unwrap();

        // 1. 超时记 NODE_TIMEOUT，随后迟到 accepted（request_id 相符）仍删除节点
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/batch-delete",
                json!({"ids": [id_late], "uninstall": true}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([{"id": id_late, "status": "failed", "code": "NODE_TIMEOUT"}])
        );
        let Some(Payload::Uninstall(u_late)) =
            agent_late.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("预期收到 Uninstall");
        };
        assert_eq!(
            server.uninstall_row(id_late).await,
            Some((false, false, Some(r#"{"code":"NODE_TIMEOUT"}"#.into())))
        );
        assert!(!server.hub.is_uninstall_in_progress(id_late));

        agent_late
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_late.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;
        for _ in 0..50 {
            if server.node_id_by_uuid(uuid_late).await.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(server.node_id_by_uuid(uuid_late).await.is_none());

        // 2. 第一次超时得到 req1，第二次发起新请求得到 req2；回带旧 req1 的 accepted 必须忽略
        let (status, _) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/batch-delete",
                json!({"ids": [id_stale], "uninstall": true}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let Some(Payload::Uninstall(u_old)) =
            agent_stale.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("预期收到首次 Uninstall");
        };

        // 发起第二次卸载（异步执行以便中途发旧 request_id）
        let router = server.router.clone();
        let admin = server.admin.clone();
        let req2 = tokio::spawn(async move {
            let req = Request::builder()
                .method("POST")
                .uri("/api/v1/servers/batch-delete")
                .header("cookie", format!("pikalot_session={}", admin.token))
                .header("x-csrf-token", &admin.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"ids": [id_stale], "uninstall": true}).to_string(),
                ))
                .unwrap();
            let resp = router.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        });

        let Some(Payload::Uninstall(u_new)) =
            agent_stale.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("预期收到第二次 Uninstall");
        };
        assert_ne!(u_old.request_id, u_new.request_id);

        // 发送旧请求号的 accepted：必须被忽略
        agent_stale
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_old.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(server.node_id_by_uuid(uuid_stale).await.is_some());

        // 发送新请求号的 accepted：成功删除
        agent_stale
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_new.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;
        let (status, body) = req2.await.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([{"id": id_stale, "status": "deleted"}])
        );
        assert!(server.node_id_by_uuid(uuid_stale).await.is_none());

        server.shutdown().await;
    }

    #[tokio::test]
    async fn conflict_during_in_progress_for_delete_and_force_update() {
        let server = TestServer::start(Duration::from_secs(2)).await;
        let uuid = "550e8400-e29b-41d4-a716-446655440701";
        let mut agent = server
            .connect_agent(make_hello(&server.admin_secret, uuid, 2, false))
            .await;
        let id = server.node_id_by_uuid(uuid).await.unwrap();

        let router = server.router.clone();
        let admin = server.admin.clone();
        let in_flight_req = tokio::spawn(async move {
            let req = Request::builder()
                .method("POST")
                .uri("/api/v1/servers/batch-delete")
                .header("cookie", format!("pikalot_session={}", admin.token))
                .header("x-csrf-token", &admin.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"ids": [id], "uninstall": true}).to_string(),
                ))
                .unwrap();
            router.oneshot(req).await.unwrap()
        });

        let Some(Payload::Uninstall(u)) = agent.recv_payload(Duration::from_secs(2)).await else {
            panic!("预期收到 Uninstall");
        };
        assert!(server.hub.is_uninstall_in_progress(id));

        // 1. uninstall=false 返回 409 CONFLICT
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/batch-delete",
                json!({"ids": [id], "uninstall": false}),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "CONFLICT");

        // 2. uninstall=true（含 delete_now / wait / 无）均返回 CONFLICT
        for payload in [
            json!({"ids": [id], "uninstall": true}),
            json!({"ids": [id], "uninstall": true, "offline_action": "wait"}),
            json!({"ids": [id], "uninstall": true, "offline_action": "delete_now"}),
        ] {
            let (status, body) = server
                .request(
                    &server.admin,
                    "POST",
                    "/api/v1/servers/batch-delete",
                    payload,
                )
                .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                body["data"]["results"],
                json!([{"id": id, "status": "failed", "code": "CONFLICT"}])
            );
        }

        // 3. API30 强制升级返回 CONFLICT
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/force-update",
                json!({"ids": [id]}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([{"id": id, "ok": false, "code": "CONFLICT"}])
        );

        // 结束首次卸载
        agent
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;
        let resp = in_flight_req.await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(server.node_id_by_uuid(uuid).await.is_none());

        server.shutdown().await;
    }

    #[tokio::test]
    async fn cancelled_http_request_still_completes_uninstall_state_machine() {
        let server = TestServer::start(Duration::from_millis(120)).await;
        let uuid_ok = "550e8400-e29b-41d4-a716-446655440801";
        let uuid_timeout = "550e8400-e29b-41d4-a716-446655440802";

        let mut agent_ok = server
            .connect_agent(make_hello(&server.admin_secret, uuid_ok, 2, false))
            .await;
        let mut agent_to = server
            .connect_agent(make_hello(&server.admin_secret, uuid_timeout, 2, false))
            .await;
        let id_ok = server.node_id_by_uuid(uuid_ok).await.unwrap();
        let id_to = server.node_id_by_uuid(uuid_timeout).await.unwrap();

        let router = server.router.clone();
        let admin = server.admin.clone();
        let http_task = tokio::spawn(async move {
            let req = Request::builder()
                .method("POST")
                .uri("/api/v1/servers/batch-delete")
                .header("cookie", format!("pikalot_session={}", admin.token))
                .header("x-csrf-token", &admin.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"ids": [id_ok, id_to], "uninstall": true}).to_string(),
                ))
                .unwrap();
            let _ = router.oneshot(req).await;
        });

        let Some(Payload::Uninstall(u_ok)) = agent_ok.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("节点 ok 未收到 Uninstall");
        };
        let Some(Payload::Uninstall(_u_to)) = agent_to.recv_payload(Duration::from_secs(2)).await
        else {
            panic!("节点 timeout 未收到 Uninstall");
        };

        // 模拟客户端取消 HTTP 请求
        http_task.abort();
        let _ = http_task.await;

        // 节点 ok 回报 accepted：即便 HTTP 已取消，仍须完成删除
        agent_ok
            .send_payload(Payload::UninstallResult(UninstallResult {
                request_id: u_ok.request_id,
                status: UninstallStatus::Accepted as i32,
                error: String::new(),
            }))
            .await;
        for _ in 0..50 {
            if server.node_id_by_uuid(uuid_ok).await.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(server.node_id_by_uuid(uuid_ok).await.is_none());

        // 节点 timeout 不回报：超时后仍须写入 NODE_TIMEOUT 并释放进行中标记
        for _ in 0..50 {
            if !server.hub.is_uninstall_in_progress(id_to)
                && server
                    .uninstall_row(id_to)
                    .await
                    .and_then(|r| r.2)
                    .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(!server.hub.is_uninstall_in_progress(id_to));
        assert_eq!(
            server.uninstall_row(id_to).await,
            Some((false, false, Some(r#"{"code":"NODE_TIMEOUT"}"#.into())))
        );

        server.shutdown().await;
    }

    #[tokio::test]
    async fn cancelled_http_request_before_uninstall_sent_still_dispatches_and_times_out() {
        let server = TestServer::start(Duration::from_millis(120)).await;
        let uuid = "550e8400-e29b-41d4-a716-446655440901";

        let mut agent = server
            .connect_agent(make_hello(&server.admin_secret, uuid, 2, false))
            .await;
        let id = server.node_id_by_uuid(uuid).await.unwrap();

        // 占住数据库写线程，使卸载流程在 try_begin_uninstall 置位后、
        // begin_uninstall_dispatch 写库处确定性停住（此时尚未 send_command）。
        let (writer_entered_tx, writer_entered_rx) = oneshot::channel::<()>();
        let (release_writer_tx, release_writer_rx) = std::sync::mpsc::channel::<()>();
        let db = server.db.clone();
        let writer_blocker = tokio::spawn(async move {
            db.write(move |_tx| {
                let _ = writer_entered_tx.send(());
                let _ = release_writer_rx.recv();
                Ok(())
            })
            .await
            .unwrap();
        });
        writer_entered_rx.await.unwrap();

        let router = server.router.clone();
        let admin = server.admin.clone();
        let http_task = tokio::spawn(async move {
            let req = Request::builder()
                .method("POST")
                .uri("/api/v1/servers/batch-delete")
                .header("cookie", format!("pikalot_session={}", admin.token))
                .header("x-csrf-token", &admin.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"ids": [id], "uninstall": true}).to_string(),
                ))
                .unwrap();
            let _ = router.oneshot(req).await;
        });

        // 等待节点进入“卸载中”（try_begin_uninstall 已完成，流程阻塞在 begin_uninstall_dispatch）
        timeout(Duration::from_secs(2), async {
            while !server.hub.is_uninstall_in_progress(id) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("节点应先进入卸载中状态");

        // 此时写线程仍被占住，节点不可能已收到 Uninstall；在此窗口内取消 HTTP 请求
        http_task.abort();
        let _ = http_task.await;

        // 放行写线程，下发段应继续完成并向节点发送 Uninstall
        let _ = release_writer_tx.send(());
        writer_blocker.await.unwrap();

        let Some(Payload::Uninstall(_)) = agent.recv_payload(Duration::from_secs(2)).await else {
            panic!("HTTP 在下发前取消后，节点仍应收到 Uninstall");
        };

        // 节点不回报：超时后应离开“卸载中”并写入 NODE_TIMEOUT
        timeout(Duration::from_secs(2), async {
            loop {
                if !server.hub.is_uninstall_in_progress(id)
                    && server.uninstall_row(id).await.and_then(|r| r.2).is_some()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("超时后应离开卸载中状态并记录超时");

        assert!(!server.hub.is_uninstall_in_progress(id));
        assert_eq!(
            server.uninstall_row(id).await,
            Some((false, false, Some(r#"{"code":"NODE_TIMEOUT"}"#.into())))
        );

        server.shutdown().await;
    }
}
