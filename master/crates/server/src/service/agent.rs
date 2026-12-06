#[path = "task_channel.rs"]
mod task_channel;
#[cfg(test)]
pub(crate) use task_channel::tests::TaskTestPeer;
pub(crate) use task_channel::TaskCompletion;

use super::{
    account::Clock,
    connection_settings::MigrationHandler,
    geo::GeoService,
    http::{ApiError, ClientIp, ErrorCode},
    listeners::{LocalPort, PortClosing},
    node_removal::UninstallHandler,
    node_upgrade::UpdateResultRecorder,
    rate_limit::{self, HandshakeLimits},
    relay::{self, Relays},
    snapshot::HistoryCacheEvictor,
};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Extension,
    },
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use futures_util::{SinkExt, StreamExt};
use pikalot_core::{
    connection_migration, geo,
    node::{
        self, valid_agent_address, valid_uuid, AuthOutcome, DirtyNodeMetrics, HelloRegistration,
        NodeMetrics, PreAuthOutcome, PublicIpChange, RegisteredNode, StoredHostInfo,
    },
    node_management,
    settings::update_channels,
    storage::{Database, Result as CoreResult},
};
use pikalot_protocol::{
    envelope::Payload, ConfigData, ConfigErrorCode, ConfigSetResult, ConfigViewData,
    EndpointResult, Envelope, Hello, HostInfo, Metrics, OpenStream, ProbeResult, PublicIp, Reject,
    RejectReason, StreamError, StreamErrorCode, SwitchEndpoint, TaskErrorCode, TaskResult,
    UninstallResult, UpdatePolicy, UpdateResult, Welcome,
};
use prost::{encoding, Message as _};
use std::{
    collections::HashMap,
    fmt,
    future::Future,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock, RwLock, Weak,
    },
    time::Duration,
};
use tokio::{
    sync::{broadcast, mpsc, oneshot, Notify, OwnedSemaphorePermit, Semaphore},
    time::{interval_at, timeout, timeout_at, Instant, MissedTickBehavior},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

/// 控制连接单帧上限：2 MiB（api.md §10.1）。
pub const MAX_CONTROL_FRAME: usize = 2 * 1024 * 1024;

/// 在线判定的最后活跃时间阈值：30 秒（dev-master.md M01、§9）。
pub const ONLINE_THRESHOLD_MS: i64 = 30_000;

static LAST_REQUEST_ID: AtomicU64 = AtomicU64::new(0);
const DEFAULT_HELLO_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_PROBE_CLOSE_DELAY: Duration = Duration::from_secs(10);
const DEFAULT_PING_PERIOD: Duration = Duration::from_secs(30);
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_METRICS_FLUSH_INTERVAL: Duration = Duration::from_secs(60);
const OUTBOUND_QUEUE_CAPACITY: usize = 64;
const EVENT_CHANNEL_CAPACITY: usize = 256;
const RESULT_CHANNEL_CAPACITY: usize = 256;

/// 主控协议版本，构建期读取自 `agent/protocol/VERSION`。
pub fn master_protocol_version() -> u32 {
    env!("PROTOCOL_VERSION")
        .trim()
        .parse()
        .expect("PROTOCOL_VERSION 须为正整数")
}

/// 节点接入运行参数（测试可覆盖时限以便快速验证）。
#[derive(Clone, Debug)]
pub struct AgentConfig {
    pub master_protocol_version: u32,
    pub hello_timeout: Duration,
    pub probe_close_delay: Duration,
    pub ping_period: Duration,
    pub idle_timeout: Duration,
    pub write_timeout: Duration,
    pub metrics_flush_interval: Duration,
    #[cfg(test)]
    pub config_view_timeout: Option<Duration>,
    #[cfg(test)]
    pub endpoint_switch_timeout: Option<Duration>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            master_protocol_version: master_protocol_version(),
            hello_timeout: DEFAULT_HELLO_TIMEOUT,
            probe_close_delay: DEFAULT_PROBE_CLOSE_DELAY,
            ping_period: DEFAULT_PING_PERIOD,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            write_timeout: DEFAULT_WRITE_TIMEOUT,
            metrics_flush_interval: DEFAULT_METRICS_FLUSH_INTERVAL,
            #[cfg(test)]
            config_view_timeout: None,
            #[cfg(test)]
            endpoint_switch_timeout: None,
        }
    }
}

/// 单个节点的内存实时状态（供快照生成与在线状态查询）。
#[derive(Clone, Debug, PartialEq)]
pub struct NodeLiveState {
    pub node_id: i64,
    pub uuid: String,
    pub connected: bool,
    pub protocol_version: Option<u32>,
    pub protocol_matched: bool,
    pub last_seen_at: Option<i64>,
    pub metrics: Option<NodeMetrics>,
}

impl NodeLiveState {
    /// 在线判定：最后活跃时间距 `now_ms` 不超过 30 秒（dev-master.md §9），不看控制连接是否仍在。
    pub fn is_online(&self, now_ms: i64) -> bool {
        self.is_online_within(now_ms, ONLINE_THRESHOLD_MS)
    }

    pub fn is_online_within(&self, now_ms: i64, threshold_ms: i64) -> bool {
        self.last_seen_at
            .is_some_and(|seen| now_ms.saturating_sub(seen) <= threshold_ms)
    }

    /// 前台在线状态与控制连接活跃时间一致。
    pub fn is_public_online(&self, now_ms: i64) -> bool {
        self.is_online(now_ms)
    }
}

/// 每条 `Metrics` 样本，供 M02（流量累计与资源历史）处理。
#[derive(Clone, Debug, PartialEq)]
pub struct MetricsSample {
    pub node_id: i64,
    pub received_at: i64,
    pub metrics: NodeMetrics,
}

/// 刷盘触发原因：区分定时刷盘与停机强制补写。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlushReason {
    /// 定期刷盘（如每分钟定时任务）。
    Periodic,
    /// 正常停机时的强制补写（即使不在整点也必须落盘）。
    Shutdown,
}

/// 指标样本处理接入点（M02）：
/// - `on_metrics` 在每条合法 `Metrics` 到达时于 `hub_state` 写锁内同步调用（仅当节点仍存在且来源连接仍活跃）；
///   实现不得回调任何加锁 `hub_state` 的 `AgentHub` 方法，不得做 I/O 或等待数据库写线程。
/// - `flush_in_tx` 由数据库写线程串行执行，与 `nodes.last_metrics` 处于同一 SQLite 事务；
///   实现不得在持有与 `on_metrics` 共享的内部锁时执行 SQL（应短锁拷出待写批次后写库）。
/// - `on_flush_committed` 仅在该次事务提交成功后、写线程处理下一任务前调用；实现不得等待数据库写线程。
/// - `on_node_removed` 在节点删除成功后、同一节点 ID 可能被复用前（释放 `hub_state` 锁后）调用，
///   用于清除该节点的内存基线与待写增量；实现不得做 I/O 或等待数据库写线程。
pub trait MetricsSink: Send + Sync {
    fn on_metrics(&self, sample: &MetricsSample);

    fn flush_in_tx(
        &self,
        tx: &pikalot_core::storage::Transaction<'_>,
        now_ms: i64,
        reason: FlushReason,
    ) -> CoreResult<()>;

    fn on_flush_committed(&self, now_ms: i64, reason: FlushReason);

    fn on_node_removed(&self, node_id: i64);
}

/// 节点上线事件（供 M05、M22、M23、M24 订阅）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeOnlineEvent {
    pub node_id: i64,
    pub uuid: String,
    pub owner_id: i64,
    pub is_new: bool,
    pub protocol_version: u32,
    pub protocol_matched: bool,
    pub agent_version: String,
    pub connected_address: String,
    pub connected_tls: bool,
    pub force_update_disabled: bool,
    pub remote_uninstall_disabled: bool,
    pub port: u16,
    pub at_ms: i64,
}

/// 节点离线事件（仅在当前活动控制连接断开且未被同 UUID 新连接替换时发出）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeOfflineEvent {
    pub node_id: i64,
    pub uuid: String,
    pub at_ms: i64,
}

/// 节点公网地址或 IPv6 地区码开关变化事件（供 M05 地区查询、M13、M14 订阅）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicIpChangedEvent {
    pub node_id: i64,
    pub old_ipv4: Option<String>,
    pub old_ipv6: Option<String>,
    pub old_use_ipv6_for_region: bool,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub use_ipv6_for_region: bool,
    pub at_ms: i64,
}

/// 节点生命周期与状态事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeEvent {
    Online(NodeOnlineEvent),
    Offline(NodeOfflineEvent),
    PublicIpChanged(PublicIpChangedEvent),
}

/// 节点上行结果载荷（供更新、卸载、连接设置迁移、监测、任务、配置与流转发接收）。
#[derive(Clone, Debug, PartialEq)]
pub enum AgentResultPayload {
    UpdateResult(UpdateResult),
    UninstallResult(UninstallResult),
    ProbeResult(ProbeResult),
    TaskResult(TaskResult),
    EndpointResult(EndpointResult),
    ConfigData(ConfigData),
    ConfigViewData(ConfigViewData),
    ConfigSetResult(ConfigSetResult),
    StreamError(StreamError),
}

/// 带节点与接收时间戳的上行结果消息。
#[derive(Clone, Debug, PartialEq)]
pub struct AgentResult {
    pub node_id: i64,
    pub received_at: i64,
    pub payload: AgentResultPayload,
}

/// 向节点下发命令的错误类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandError {
    NodeOffline,
    InvalidDirection,
    FrameTooLarge,
    SendFailed,
    Timeout,
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NodeOffline => write!(f, "节点不在线"),
            Self::InvalidDirection => write!(f, "非主控下行消息"),
            Self::FrameTooLarge => write!(f, "消息超过控制连接单帧上限"),
            Self::SendFailed => write!(f, "向节点发送指令失败"),
            Self::Timeout => write!(f, "等待节点结果超时"),
        }
    }
}

impl std::error::Error for CommandError {}

pub(super) enum ProbeDispatch {
    Sent,
    QueueFull,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BeginUninstallError {
    InProgress,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MarkPendingOutcome {
    Marked,
    Online,
    NotFound,
}

struct OutboundFrame {
    bytes: Vec<u8>,
    flushed: Option<oneshot::Sender<Result<(), ()>>>,
}

struct ActiveConnection {
    conn_id: u64,
    port: u16,
    uninstall_blocked: bool,
    outbound: mpsc::Sender<OutboundFrame>,
    close: CancellationToken,
}

struct ActiveUninstall {
    request_id: u64,
    conn_id: u64,
}

struct EndpointWaiter {
    conn_id: u64,
    request_id: Option<u64>,
    reply: Option<oneshot::Sender<EndpointResult>>,
}

struct EndpointWaitGuard<'a> {
    hub: &'a AgentHub,
    node_id: i64,
    conn_id: u64,
}

impl Drop for EndpointWaitGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.hub.inner.hub_state.write().unwrap();
        if state
            .endpoint_waiters
            .get(&self.node_id)
            .is_some_and(|waiter| waiter.conn_id == self.conn_id)
        {
            state.endpoint_waiters.remove(&self.node_id);
        }
    }
}

struct BatchEndpointGuard<'a> {
    hub: &'a AgentHub,
    node_id: i64,
    current: (u64, u64),
    previous: Option<(u64, u64)>,
    queued: bool,
}

impl Drop for BatchEndpointGuard<'_> {
    fn drop(&mut self) {
        if self.queued {
            return;
        }
        let mut state = self.hub.inner.hub_state.write().unwrap();
        if state.batch_endpoints.get(&self.node_id) == Some(&self.current) {
            if let Some(previous) = self.previous {
                state.batch_endpoints.insert(self.node_id, previous);
            } else {
                state.batch_endpoints.remove(&self.node_id);
            }
        }
    }
}

struct ProbeConnection {
    port: u16,
    close: CancellationToken,
}

struct LiveEntry {
    state: NodeLiveState,
    report: node::NodeReport,
    dirty: bool,
    last_conn_id: Option<u64>,
    config_write: Arc<tokio::sync::Mutex<()>>,
}

struct HubState {
    /// 当前活跃控制连接表：上界为已登记节点数 N，连接断开或被同 UUID 替换时移除。
    connections: HashMap<i64, ActiveConnection>,
    /// 节点内存实时状态表：上界为已登记节点数 N，节点删除时经 `delete_node_with` / `remove_node` 移除。
    states: HashMap<i64, LiveEntry>,
    /// 卸载进行中节点表（仅内存，结果到达、超时、连接断开或节点删除时释放，dev-master.md §9.1）。
    uninstalling: HashMap<i64, ActiveUninstall>,
    /// 每个节点最多保留一个单节点切换等待者。
    endpoint_waiters: HashMap<i64, EndpointWaiter>,
    batch_endpoints: HashMap<i64, (u64, u64)>,
}

struct AgentHubInner {
    database: Arc<Database>,
    config: AgentConfig,
    relays: Relays,
    clock: Clock,
    next_conn_id: AtomicU64,
    hub_state: RwLock<HubState>,
    /// 当前活跃探测连接表：每条探测连接最长存活 10 秒后关闭并移除。
    probes: Mutex<HashMap<u64, ProbeConnection>>,
    sockets: Mutex<HashMap<u64, (IpAddr, CancellationToken)>>,
    handshake_slots: Arc<Semaphore>,
    handshake_limits: HandshakeLimits,
    /// 按节点 UUID 串行化“写库认证+内存注册”、“节点字段落库”与“节点删除+移除”。
    uuid_locks: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    events: broadcast::Sender<NodeEvent>,
    results: broadcast::Sender<AgentResult>,
    update_policy_changes: broadcast::Sender<Option<i64>>,
    task_results: task_channel::TaskReplies,
    probe_results: OnceLock<mpsc::Sender<super::probe_scheduler::ReceivedProbe>>,
    monitoring_events: OnceLock<pikalot_core::monitoring::MonitoringEvents>,
    probe_cleanup: OnceLock<super::probe_scheduler::ProbeCleanup>,
    metrics_sinks: RwLock<Vec<Arc<dyn MetricsSink>>>,
    geo: OnceLock<GeoService>,
    history_evictor: OnceLock<HistoryCacheEvictor>,
    update_result_recorder: OnceLock<UpdateResultRecorder>,
    uninstall_handler: OnceLock<UninstallHandler>,
    migration_handler: OnceLock<MigrationHandler>,
    deletion_tasks: TaskTracker,
    active_tasks: AtomicUsize,
    tasks_drained: Notify,
}

struct UuidLockGuard {
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    hub: Arc<AgentHubInner>,
    uuid: String,
}

impl Drop for UuidLockGuard {
    fn drop(&mut self) {
        self.guard.take();
        let mut locks = self.hub.uuid_locks.lock().unwrap();
        if let Some(weak) = locks.get(&self.uuid) {
            if weak.strong_count() == 0 {
                locks.remove(&self.uuid);
            }
        }
    }
}

/// 主控节点控制连接中心，管理全部节点连接、实时状态、命令下发与事件分发。
#[derive(Clone)]
pub struct AgentHub {
    inner: Arc<AgentHubInner>,
}

impl AgentHub {
    pub(super) fn disconnect_ips(&self, ips: &[IpAddr]) {
        self.inner.relays.disconnect_ips(ips);
        for (ip, close) in self.inner.sockets.lock().unwrap().values() {
            if ips.contains(ip) {
                close.cancel();
            }
        }
    }

    pub fn new(database: Arc<Database>) -> Self {
        Self::with_config(
            database,
            AgentConfig::default(),
            Arc::new(|| chrono::Utc::now().timestamp_millis()),
        )
    }

    pub fn with_config(database: Arc<Database>, config: AgentConfig, clock: Clock) -> Self {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (results, _) = broadcast::channel(RESULT_CHANNEL_CAPACITY);
        Self {
            inner: Arc::new(AgentHubInner {
                database,
                config,
                relays: Relays::default(),
                clock,
                next_conn_id: AtomicU64::new(1),
                hub_state: RwLock::new(HubState {
                    connections: HashMap::new(),
                    states: HashMap::new(),
                    uninstalling: HashMap::new(),
                    endpoint_waiters: HashMap::new(),
                    batch_endpoints: HashMap::new(),
                }),
                probes: Mutex::new(HashMap::new()),
                sockets: Mutex::new(HashMap::new()),
                handshake_slots: Arc::new(Semaphore::new(64)),
                handshake_limits: HandshakeLimits::default(),
                uuid_locks: Mutex::new(HashMap::new()),
                events,
                results,
                update_policy_changes: broadcast::channel(64).0,
                task_results: task_channel::TaskReplies::default(),
                probe_results: OnceLock::new(),
                monitoring_events: OnceLock::new(),
                probe_cleanup: OnceLock::new(),
                metrics_sinks: RwLock::new(Vec::new()),
                geo: OnceLock::new(),
                history_evictor: OnceLock::new(),
                update_result_recorder: OnceLock::new(),
                uninstall_handler: OnceLock::new(),
                migration_handler: OnceLock::new(),
                deletion_tasks: TaskTracker::new(),
                active_tasks: AtomicUsize::new(0),
                tasks_drained: Notify::new(),
            }),
        }
    }

    pub(super) fn relays(&self) -> &Relays {
        &self.inner.relays
    }

    #[cfg(test)]
    pub(super) fn with_relays(mut self, relays: Relays) -> Self {
        Arc::get_mut(&mut self.inner).unwrap().relays = relays;
        self
    }

    pub fn config(&self) -> &AgentConfig {
        &self.inner.config
    }

    pub(super) fn notify_update_policy(&self) {
        let _ = self.inner.update_policy_changes.send(None);
    }

    pub(super) fn notify_node_update_policy(&self, id: i64) {
        let _ = self.inner.update_policy_changes.send(Some(id));
    }

    pub(super) fn node_report(&self, id: i64) -> Option<node::NodeReport> {
        self.inner
            .hub_state
            .read()
            .unwrap()
            .states
            .get(&id)
            .map(|entry| entry.report.clone())
    }

    #[cfg(test)]
    pub(super) fn seed_node_report(&self, id: i64, update: impl FnOnce(&mut node::NodeReport)) {
        update(
            &mut self
                .inner
                .hub_state
                .write()
                .unwrap()
                .states
                .get_mut(&id)
                .unwrap()
                .report,
        );
    }

    pub(super) fn large_packet_support(&self) -> std::collections::BTreeMap<i64, bool> {
        self.inner
            .hub_state
            .read()
            .unwrap()
            .states
            .iter()
            .filter_map(|(&id, entry)| {
                entry
                    .report
                    .supports_large_packet
                    .map(|supports| (id, supports))
            })
            .collect()
    }

    pub(super) fn fill_upgrade_report(&self, target: &mut node::NodeUpgradeTarget) {
        if let Some(report) = self.node_report(target.id) {
            target.agent_version = report.agent_version;
            target.protocol_version = report.protocol_version;
            target.force_update_disabled = report.force_update_disabled == Some(true);
        }
    }

    pub(super) fn update_node_report<T>(
        &self,
        node_id: i64,
        conn_id: u64,
        update: impl FnOnce(&mut node::NodeReport) -> T,
    ) -> Option<T> {
        self.inner
            .hub_state
            .write()
            .unwrap()
            .states
            .get_mut(&node_id)
            .filter(|entry| entry.last_conn_id == Some(conn_id))
            .map(|entry| update(&mut entry.report))
    }

    pub(super) async fn save_node_update_channel(
        &self,
        id: i64,
        selection: String,
    ) -> CoreResult<()> {
        update_channels::save_node(&self.inner.database, id, selection).await?;
        let _ = self.inner.update_policy_changes.send(Some(id));
        Ok(())
    }

    async fn update_policy(&self, id: i64) -> CoreResult<UpdatePolicy> {
        let settings = update_channels::load_node(&self.inner.database, id).await?;
        Ok(UpdatePolicy {
            channel: settings.effective().to_owned(),
            automatic: Some(settings.automatic()),
            github_mirrors: settings.github_mirrors,
        })
    }

    pub fn master_protocol_version(&self) -> u32 {
        self.inner.config.master_protocol_version
    }

    pub fn now_ms(&self) -> i64 {
        (self.inner.clock)()
    }

    pub(super) fn register_geo(&self, geo: GeoService) {
        assert!(self.inner.geo.set(geo).is_ok(), "地区查询服务已注册");
    }

    pub(super) fn register_history_evictor(&self, evictor: HistoryCacheEvictor) {
        assert!(
            self.inner.history_evictor.set(evictor).is_ok(),
            "历史缓存驱逐器已注册"
        );
    }

    pub(super) fn register_update_result_recorder(&self, recorder: UpdateResultRecorder) {
        assert!(
            self.inner.update_result_recorder.set(recorder).is_ok(),
            "节点更新结果记录器已注册"
        );
    }

    pub(super) fn register_uninstall_handler(&self, handler: UninstallHandler) {
        assert!(
            self.inner.uninstall_handler.set(handler).is_ok(),
            "节点卸载处理器已注册"
        );
    }

    pub(super) fn register_migration_handler(&self, handler: MigrationHandler) {
        assert!(
            self.inner.migration_handler.set(handler).is_ok(),
            "连接迁移处理器已注册"
        );
    }

    /// 返回该节点当前活跃控制连接的 ID。
    pub fn active_connection_info(&self, node_id: i64) -> Option<u64> {
        self.inner
            .hub_state
            .read()
            .unwrap()
            .connections
            .get(&node_id)
            .map(|active| active.conn_id)
    }

    /// 节点是否处于卸载进行中（仅内存状态，dev-master.md §9.1）。
    pub fn is_uninstall_in_progress(&self, node_id: i64) -> bool {
        self.inner
            .hub_state
            .read()
            .unwrap()
            .uninstalling
            .contains_key(&node_id)
    }

    #[cfg(test)]
    pub fn set_uninstall_in_progress(&self, node_id: i64, in_progress: bool) {
        let mut guard = self.inner.hub_state.write().unwrap();
        if in_progress {
            guard.uninstalling.insert(
                node_id,
                ActiveUninstall {
                    request_id: 0,
                    conn_id: 0,
                },
            );
        } else {
            guard.uninstalling.remove(&node_id);
        }
    }

    /// 原子检查并置位节点卸载进行中标记；节点不在线或已在进行中时返回对应错误。
    pub(super) fn try_begin_uninstall(
        &self,
        node_id: i64,
        request_id: u64,
    ) -> Result<u64, BeginUninstallError> {
        let mut guard = self.inner.hub_state.write().unwrap();
        if guard.uninstalling.contains_key(&node_id) {
            return Err(BeginUninstallError::InProgress);
        }
        let Some(active) = guard.connections.get(&node_id) else {
            return Err(BeginUninstallError::Offline);
        };
        let conn_id = active.conn_id;
        guard.uninstalling.insert(
            node_id,
            ActiveUninstall {
                request_id,
                conn_id,
            },
        );
        self.inner.relays.disconnect_node(node_id);
        Ok(conn_id)
    }

    /// 仅当进行中记录仍属于该 `request_id` 时释放卸载进行中标记。
    pub(super) fn finish_uninstall(&self, node_id: i64, request_id: u64) {
        let mut guard = self.inner.hub_state.write().unwrap();
        if guard
            .uninstalling
            .get(&node_id)
            .is_some_and(|active| active.request_id == request_id)
        {
            guard.uninstalling.remove(&node_id);
        }
    }

    /// 解除待卸载节点恢复正常后的业务消息拦截。
    pub(super) fn clear_uninstall_blocked(&self, node_id: i64) {
        let mut guard = self.inner.hub_state.write().unwrap();
        if let Some(active) = guard.connections.get_mut(&node_id) {
            active.uninstall_blocked = false;
        }
    }

    fn evict_node_history(&self, node_id: i64) {
        if let Some(evictor) = self.inner.history_evictor.get() {
            evictor.evict_node(node_id);
        }
    }

    async fn lock_uuid(&self, uuid: &str) -> UuidLockGuard {
        let mutex = {
            let mut locks = self.inner.uuid_locks.lock().unwrap();
            if let Some(existing) = locks.get(uuid).and_then(Weak::upgrade) {
                existing
            } else {
                let created = Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(uuid.to_owned(), Arc::downgrade(&created));
                created
            }
        };
        let guard = mutex.lock_owned().await;
        UuidLockGuard {
            guard: Some(guard),
            hub: Arc::clone(&self.inner),
            uuid: uuid.to_owned(),
        }
    }

    /// 生成严格递增的非零请求标识（不超过 `i64::MAX`，重启后不重复，api.md §10.5）。
    pub fn next_request_id(&self) -> u64 {
        let now = self.now_ms().max(1) as u64;
        let mut current = LAST_REQUEST_ID.load(Ordering::Relaxed);
        loop {
            let next = now.max(current.saturating_add(1)).min(i64::MAX as u64);
            match LAST_REQUEST_ID.compare_exchange_weak(
                current,
                next,
                Ordering::SeqCst,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    /// 启动时从数据库恢复离线节点的 `last_seen_at` 与 `last_metrics`。
    pub async fn load_from_db(&self) -> CoreResult<()> {
        let persisted = node::load_node_states(&self.inner.database).await?;
        let mut guard = self.inner.hub_state.write().unwrap();
        for item in persisted {
            guard.states.entry(item.id).or_insert_with(|| LiveEntry {
                state: NodeLiveState {
                    node_id: item.id,
                    uuid: item.uuid,
                    connected: false,
                    protocol_version: None,
                    protocol_matched: false,
                    last_seen_at: item.last_seen_at,
                    metrics: item.last_metrics,
                },
                dirty: false,
                report: node::NodeReport::default(),
                last_conn_id: None,
                config_write: Arc::default(),
            });
        }
        Ok(())
    }

    /// 注册指标样本处理接入点（供 M02 挂载）。
    pub fn register_metrics_sink(&self, sink: Arc<dyn MetricsSink>) {
        self.inner.metrics_sinks.write().unwrap().push(sink);
    }

    /// 订阅节点上线、离线与公网地址变化事件。
    pub fn subscribe_events(&self) -> broadcast::Receiver<NodeEvent> {
        self.inner.events.subscribe()
    }

    /// 订阅节点上行结果消息（`UpdateResult`、`UninstallResult`、`EndpointResult` 等）。
    pub fn subscribe_results(&self) -> broadcast::Receiver<AgentResult> {
        self.inner.results.subscribe()
    }

    pub(super) fn register_probe_results(
        &self,
        results: mpsc::Sender<super::probe_scheduler::ReceivedProbe>,
        events: pikalot_core::monitoring::MonitoringEvents,
    ) {
        assert!(
            self.inner.probe_results.set(results).is_ok(),
            "监测结果接收器已注册"
        );
        assert!(
            self.inner.monitoring_events.set(events).is_ok(),
            "监测事件已注册"
        );
    }

    pub(super) fn node_monitoring_changed(&self, node_id: i64) {
        if let Some(events) = self.inner.monitoring_events.get() {
            events.node_changed(node_id);
        }
    }

    pub(super) fn register_probe_cleanup(&self, cleanup: super::probe_scheduler::ProbeCleanup) {
        assert!(
            self.inner.probe_cleanup.set(cleanup).is_ok(),
            "监测清理任务已注册"
        );
    }

    pub(super) fn probe_connections(&self) -> Vec<(i64, u64)> {
        self.inner
            .hub_state
            .read()
            .unwrap()
            .connections
            .iter()
            .map(|(&node_id, active)| (node_id, active.conn_id))
            .collect()
    }

    pub(super) fn probe_connection_online(&self, node_id: i64, conn_id: u64) -> bool {
        let guard = self.inner.hub_state.read().unwrap();
        guard.connections.get(&node_id).is_some_and(|active| {
            active.conn_id == conn_id
                && !active.close.is_cancelled()
                && guard.states[&node_id].state.is_online(self.now_ms())
        })
    }

    /// 同一节点的配置写入（含批量的读取合并）按顺序执行。
    pub(super) fn config_write_lock(&self, node_id: i64) -> Option<Arc<tokio::sync::Mutex<()>>> {
        let guard = self.inner.hub_state.read().unwrap();
        guard
            .states
            .get(&node_id)
            .map(|entry| entry.config_write.clone())
    }

    pub(super) async fn persist_config_flags(
        &self,
        node_id: i64,
        conn_id: u64,
        force_update_disabled: bool,
        remote_uninstall_disabled: bool,
    ) -> CoreResult<()> {
        let Some(uuid) = self.node_state(node_id).map(|state| state.uuid) else {
            return Ok(());
        };
        let _guard = self.lock_uuid(&uuid).await;
        // 重连的 Hello 已写入更新的状态，旧连接的结果不能覆盖它。
        let is_latest = self
            .inner
            .hub_state
            .read()
            .unwrap()
            .states
            .get(&node_id)
            .is_some_and(|entry| entry.last_conn_id == Some(conn_id));
        if is_latest {
            node::update_config_disable_flags(
                &self.inner.database,
                node_id,
                remote_uninstall_disabled,
            )
            .await?;
            self.update_node_report(node_id, conn_id, |report| {
                report.force_update_disabled = Some(force_update_disabled);
                report.remote_uninstall_disabled = Some(remote_uninstall_disabled);
            });
        }
        Ok(())
    }

    pub(super) fn try_send_probe(
        &self,
        node_id: i64,
        conn_id: u64,
        task: pikalot_protocol::ProbeTask,
    ) -> Result<ProbeDispatch, CommandError> {
        let (tx, bytes) = self.prepare_command(node_id, Payload::ProbeTask(task), Some(conn_id))?;
        match tx.try_send(OutboundFrame {
            bytes,
            flushed: None,
        }) {
            Ok(()) => Ok(ProbeDispatch::Sent),
            Err(mpsc::error::TrySendError::Full(_)) => Ok(ProbeDispatch::QueueFull),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(CommandError::SendFailed),
        }
    }

    /// 读取全部节点的实时状态快照（供快照生成与在线状态查询）。
    pub fn snapshot_states(&self) -> Vec<NodeLiveState> {
        self.inner
            .hub_state
            .read()
            .unwrap()
            .states
            .values()
            .map(|entry| entry.state.clone())
            .collect()
    }

    /// 读取单个节点的实时状态。
    pub fn node_state(&self, node_id: i64) -> Option<NodeLiveState> {
        self.inner
            .hub_state
            .read()
            .unwrap()
            .states
            .get(&node_id)
            .map(|entry| entry.state.clone())
    }

    fn prepare_command(
        &self,
        node_id: i64,
        payload: Payload,
        expected_connection: Option<u64>,
    ) -> Result<(mpsc::Sender<OutboundFrame>, Vec<u8>), CommandError> {
        let basic = match &payload {
            Payload::UpdateAgent(_) | Payload::Uninstall(_) => true,
            Payload::ProbeTask(_)
            | Payload::SwitchEndpoint(_)
            | Payload::RunTask(_)
            | Payload::ConfigGet(_)
            | Payload::ConfigView(_)
            | Payload::ConfigSet(_)
            | Payload::OpenStream(_) => false,
            _ => return Err(CommandError::InvalidDirection),
        };
        let envelope = Envelope {
            payload: Some(payload),
        };
        if envelope.encoded_len() > MAX_CONTROL_FRAME {
            return Err(CommandError::FrameTooLarge);
        }
        let encoded = envelope.encode_to_vec();

        let tx = {
            let guard = self.inner.hub_state.read().unwrap();
            let Some(active) = guard.connections.get(&node_id) else {
                return Err(CommandError::NodeOffline);
            };
            if let Some(conn_id) = expected_connection {
                if active.conn_id != conn_id
                    || active.close.is_cancelled()
                    || !guard.states[&node_id].state.is_online(self.now_ms())
                {
                    return Err(CommandError::NodeOffline);
                }
            }
            if !basic && (active.uninstall_blocked || guard.uninstalling.contains_key(&node_id)) {
                return Err(CommandError::SendFailed);
            }
            active.outbound.clone()
        };

        Ok((tx, encoded))
    }

    pub(super) async fn send_open_stream(
        &self,
        node_id: i64,
        connection: u64,
        open: OpenStream,
    ) -> Result<(), CommandError> {
        let (tx, bytes) =
            self.prepare_command(node_id, Payload::OpenStream(open), Some(connection))?;
        tx.send(OutboundFrame {
            bytes,
            flushed: None,
        })
        .await
        .map_err(|_| CommandError::SendFailed)
    }

    /// 按节点向当前控制连接下发一条协议指令。
    pub async fn send_command(&self, node_id: i64, payload: Payload) -> Result<(), CommandError> {
        let (tx, bytes) = self.prepare_command(node_id, payload, None)?;
        tx.send(OutboundFrame {
            bytes,
            flushed: None,
        })
        .await
        .map_err(|_| CommandError::SendFailed)
    }

    /// 下发协议指令并等待底层 WebSocket 连接将该帧写出（带上限超时，供 `close_after_dispatch` 使用）。
    pub async fn send_command_and_flush(
        &self,
        node_id: i64,
        payload: Payload,
        wait_timeout: Duration,
    ) -> Result<(), CommandError> {
        let (tx, bytes) = self.prepare_command(node_id, payload, None)?;
        let (flushed_tx, flushed_rx) = oneshot::channel();
        let deadline = Instant::now() + wait_timeout;
        match timeout_at(
            deadline,
            tx.send(OutboundFrame {
                bytes,
                flushed: Some(flushed_tx),
            }),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return Err(CommandError::SendFailed),
            Err(_) => return Err(CommandError::Timeout),
        }
        match timeout_at(deadline, flushed_rx).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(()))) | Ok(Err(_)) => Err(CommandError::SendFailed),
            Err(_) => Err(CommandError::Timeout),
        }
    }

    /// 在迁移锁内下发批量切换，记录尚未回报的指令。
    pub(super) async fn send_batch_endpoint(
        &self,
        node_id: i64,
        command: SwitchEndpoint,
        flush_timeout: Option<Duration>,
    ) -> Result<(), CommandError> {
        let conn_id = {
            let state = self.inner.hub_state.read().unwrap();
            if state.endpoint_waiters.contains_key(&node_id) {
                return Err(CommandError::SendFailed);
            }
            state
                .connections
                .get(&node_id)
                .ok_or(CommandError::NodeOffline)?
                .conn_id
        };
        let seq = command.seq;
        let (tx, bytes) = self.prepare_command(node_id, Payload::SwitchEndpoint(command), None)?;
        let previous = {
            let mut state = self.inner.hub_state.write().unwrap();
            if state.endpoint_waiters.contains_key(&node_id) {
                return Err(CommandError::SendFailed);
            }
            if !state
                .connections
                .get(&node_id)
                .is_some_and(|active| active.conn_id == conn_id && !active.close.is_cancelled())
            {
                return Err(CommandError::NodeOffline);
            }
            state.batch_endpoints.insert(node_id, (conn_id, seq))
        };
        let mut guard = BatchEndpointGuard {
            hub: self,
            node_id,
            current: (conn_id, seq),
            previous,
            queued: false,
        };
        let (flushed, receiver) = if flush_timeout.is_some() {
            let (tx, rx) = oneshot::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let deadline = flush_timeout.map(|duration| Instant::now() + duration);
        let send = tx.send(OutboundFrame { bytes, flushed });
        match deadline {
            Some(deadline) => timeout_at(deadline, send)
                .await
                .map_err(|_| CommandError::Timeout)?,
            None => send.await,
        }
        .map_err(|_| CommandError::SendFailed)?;
        guard.queued = true;
        if let (Some(deadline), Some(receiver)) = (deadline, receiver) {
            match timeout_at(deadline, receiver).await {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(()))) | Ok(Err(_)) => {
                    guard.queued = false;
                    return Err(CommandError::SendFailed);
                }
                Err(_) => return Err(CommandError::Timeout),
            }
        }
        Ok(())
    }

    fn finish_batch_endpoint(&self, node_id: i64, conn_id: u64, seq: u64) {
        let mut state = self.inner.hub_state.write().unwrap();
        if state.batch_endpoints.get(&node_id) == Some(&(conn_id, seq)) {
            state.batch_endpoints.remove(&node_id);
        }
    }

    /// 下发指令并在限定时间内等待匹配的上行结果（先订阅再发送，避免竞态）。
    pub async fn send_and_wait_result<F, R>(
        &self,
        node_id: i64,
        payload: Payload,
        wait_timeout: Duration,
        matcher: F,
    ) -> Result<R, CommandError>
    where
        F: Fn(&AgentResult) -> Option<R>,
    {
        self.wait_for_command_result(node_id, None, payload, wait_timeout, matcher)
            .await
    }

    /// 在已通过前置判断的连接上执行操作，连接替换后不将指令转发给新连接。
    pub(super) async fn send_and_wait_on_connection<F, R>(
        &self,
        node_id: i64,
        conn_id: u64,
        payload: Payload,
        wait_timeout: Duration,
        matcher: F,
    ) -> Result<R, CommandError>
    where
        F: Fn(&AgentResult) -> Option<R>,
    {
        #[cfg(test)]
        let wait_timeout = if matches!(&payload, Payload::ConfigView(_)) {
            self.inner
                .config
                .config_view_timeout
                .unwrap_or(wait_timeout)
        } else {
            wait_timeout
        };
        self.wait_for_command_result(node_id, Some(conn_id), payload, wait_timeout, matcher)
            .await
    }

    async fn wait_for_command_result<F, R>(
        &self,
        node_id: i64,
        conn_id: Option<u64>,
        payload: Payload,
        wait_timeout: Duration,
        matcher: F,
    ) -> Result<R, CommandError>
    where
        F: Fn(&AgentResult) -> Option<R>,
    {
        let mut rx = self.subscribe_results();
        let (tx, bytes) = self.prepare_command(node_id, payload, conn_id)?;
        let deadline = Instant::now() + wait_timeout;
        timeout_at(
            deadline,
            tx.send(OutboundFrame {
                bytes,
                flushed: None,
            }),
        )
        .await
        .map_err(|_| CommandError::Timeout)?
        .map_err(|_| CommandError::SendFailed)?;
        loop {
            match timeout_at(deadline, rx.recv()).await {
                Ok(Ok(result)) => {
                    if result.node_id == node_id {
                        if let Some(matched) = matcher(&result) {
                            return Ok(matched);
                        }
                    }
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(broadcast::error::RecvError::Closed)) => return Err(CommandError::Timeout),
                Err(_) => return Err(CommandError::Timeout),
            }
        }
    }

    pub(super) async fn switch_node_endpoint(
        &self,
        node_id: i64,
        address: String,
    ) -> Result<(), ApiError> {
        let offline = || ApiError::new(ErrorCode::NodeOffline, "节点不在线");
        let (reply, receiver) = oneshot::channel();
        let (conn_id, tls, close) = {
            let mut state = self.inner.hub_state.write().unwrap();
            let active = state
                .connections
                .get(&node_id)
                .filter(|active| !active.close.is_cancelled())
                .ok_or_else(offline)?;
            let entry = &state.states[&node_id];
            if !entry.state.is_online(self.now_ms()) {
                return Err(offline());
            }
            let connected_address = entry
                .report
                .connected_address
                .as_deref()
                .ok_or_else(offline)?;
            let tls = entry.report.connected_tls.ok_or_else(offline)?;
            if state.endpoint_waiters.contains_key(&node_id) {
                return Err(ApiError::new(ErrorCode::Conflict, "节点正在切换对接主控"));
            }
            if connection_migration::endpoints_match(
                Some(connected_address),
                Some(tls),
                &address,
                tls,
            ) {
                return Ok(());
            }
            let conn_id = active.conn_id;
            let close = active.close.clone();
            state.endpoint_waiters.insert(
                node_id,
                EndpointWaiter {
                    conn_id,
                    request_id: None,
                    reply: Some(reply),
                },
            );
            (conn_id, tls, close)
        };
        let _waiter = EndpointWaitGuard {
            hub: self,
            node_id,
            conn_id,
        };
        let wait_timeout = Duration::from_secs(5);
        #[cfg(test)]
        let wait_timeout = self
            .inner
            .config
            .endpoint_switch_timeout
            .unwrap_or(wait_timeout);
        let exchange = async {
            let dispatch_guard = match self.inner.migration_handler.get() {
                Some(handler) => Some(handler.lock_dispatch().await),
                None => None,
            };
            if self
                .inner
                .hub_state
                .read()
                .unwrap()
                .batch_endpoints
                .contains_key(&node_id)
            {
                return Err(ApiError::new(ErrorCode::Conflict, "节点正在切换对接主控"));
            }
            let seq = connection_migration::current_migration_seq(&self.inner.database)
                .await
                .map_err(|error| {
                    tracing::error!(node_id, %error, "分配节点切换请求标识失败");
                    ApiError::new(ErrorCode::Internal, "分配节点切换请求标识失败")
                })?;
            let request_id = self.next_request_id();
            {
                let mut state = self.inner.hub_state.write().unwrap();
                let waiter = state
                    .endpoint_waiters
                    .get_mut(&node_id)
                    .filter(|waiter| waiter.conn_id == conn_id)
                    .ok_or_else(offline)?;
                waiter.request_id = Some(request_id);
            }
            let payload = Payload::SwitchEndpoint(SwitchEndpoint {
                seq,
                address,
                tls,
                timeout_secs: Some(3),
                request_id: Some(request_id),
            });
            let (tx, bytes) = self
                .prepare_command(node_id, payload, Some(conn_id))
                .map_err(|error| match error {
                    CommandError::NodeOffline | CommandError::SendFailed => offline(),
                    _ => {
                        tracing::error!(node_id, %error, "节点切换指令发送失败");
                        ApiError::new(ErrorCode::Internal, "发送节点指令失败")
                    }
                })?;
            tx.send(OutboundFrame {
                bytes,
                flushed: None,
            })
            .await
            .map_err(|_| offline())?;
            drop(dispatch_guard);
            receiver.await.map_err(|_| offline())
        };
        let result = tokio::select! {
            biased;
            result = timeout(wait_timeout, exchange) => {
                result.map_err(|_| ApiError::new(ErrorCode::NodeTimeout, "等待节点响应超时"))??
            }
            () = close.cancelled() => return Err(offline()),
        };
        if !result.success {
            let mut error = ApiError::new(ErrorCode::UpstreamFailed, "节点无法连接新地址");
            error.detail = Some(result.error);
            return Err(error);
        }
        Ok(())
    }

    fn deliver_endpoint_result(
        &self,
        node_id: i64,
        conn_id: u64,
        request_id: u64,
        result: EndpointResult,
    ) {
        let mut state = self.inner.hub_state.write().unwrap();
        if let Some(reply) = state
            .endpoint_waiters
            .get_mut(&node_id)
            .filter(|waiter| waiter.conn_id == conn_id && waiter.request_id == Some(request_id))
            .and_then(|waiter| waiter.reply.take())
        {
            let _ = reply.send(result);
        }
    }

    /// 断开指定节点当前的控制连接，返回该节点当时是否在线连接。
    pub fn disconnect_node(&self, node_id: i64) -> bool {
        let token = self
            .inner
            .hub_state
            .read()
            .unwrap()
            .connections
            .get(&node_id)
            .map(|active| active.close.clone());
        if let Some(token) = token {
            token.cancel();
            true
        } else {
            false
        }
    }

    /// 断开指定监听端口上的全部控制连接与探测连接，返回断开数量。
    pub fn disconnect_port(&self, port: u16) -> usize {
        let (_, total) = self.disconnect_port_inner(port);
        total
    }

    /// 断开指定监听端口上的全部控制连接与探测连接，并返回当时经该端口连接的控制节点 ID 列表。
    pub(super) fn disconnect_port_and_list_nodes(&self, port: u16) -> Vec<i64> {
        self.disconnect_port_inner(port).0
    }

    fn disconnect_port_inner(&self, port: u16) -> (Vec<i64>, usize) {
        let mut node_ids = Vec::new();
        let mut tokens = Vec::new();
        for (&node_id, active) in &self.inner.hub_state.read().unwrap().connections {
            if active.port == port {
                node_ids.push(node_id);
                tokens.push(active.close.clone());
            }
        }
        for probe in self.inner.probes.lock().unwrap().values() {
            if probe.port == port {
                tokens.push(probe.close.clone());
            }
        }
        self.inner.relays.disconnect_port(port);
        let count = tokens.len();
        for token in tokens {
            token.cancel();
        }
        (node_ids, count)
    }

    /// 立即移除该节点的活跃连接与内存实时状态并取消其连接。
    pub fn remove_node(&self, node_id: i64) {
        let removed_conn = {
            let mut guard = self.inner.hub_state.write().unwrap();
            self.inner.relays.disconnect_node(node_id);
            guard.states.remove(&node_id);
            guard.uninstalling.remove(&node_id);
            guard.endpoint_waiters.remove(&node_id);
            guard.batch_endpoints.remove(&node_id);
            guard.connections.remove(&node_id)
        };
        if let Some(active) = removed_conn {
            active.close.cancel();
        }
    }

    /// 与该节点的握手登记、字段落库串行执行节点删除。
    ///
    /// 供节点删除流程调用。事务成功后断开连接、清理实时状态。节点不存在时返回 `Ok(None)`。
    pub async fn delete_node_with<T, F>(
        &self,
        node_id: i64,
        delete_in_tx: F,
    ) -> CoreResult<Option<T>>
    where
        T: Send + 'static,
        F: FnOnce(&pikalot_core::storage::Transaction<'_>) -> CoreResult<T> + Send + 'static,
    {
        let uuid = {
            let from_mem = self
                .inner
                .hub_state
                .read()
                .unwrap()
                .states
                .get(&node_id)
                .map(|entry| entry.state.uuid.clone());
            match from_mem {
                Some(uuid) => Some(uuid),
                None => node::lookup_node_uuid(&self.inner.database, node_id).await?,
            }
        };
        let Some(uuid) = uuid else {
            return Ok(None);
        };

        self.delete_nodes_with(vec![(node_id, uuid)], move |tx| {
            delete_in_tx(tx).map(|value| (value, true))
        })
        .await
        .map(Some)
    }

    pub(super) async fn delete_nodes(
        &self,
        mut ids: Vec<i64>,
        owner_id: Option<i64>,
    ) -> CoreResult<bool> {
        ids.sort_unstable();
        ids.dedup();
        let Some(targets) = node::lookup_node_uuids(&self.inner.database, ids.clone()).await?
        else {
            return Ok(false);
        };
        self.delete_nodes_with(targets, move |tx| {
            let deleted = node_management::delete_in_tx(tx, &ids, owner_id)?;
            Ok((deleted, deleted))
        })
        .await
    }

    /// 在与握手串行的 UUID 锁内确认节点仍离线后再持久化待卸载状态，消除与重连握手的竞态窗口。
    pub(super) async fn mark_uninstall_pending_if_offline(
        &self,
        node_id: i64,
        uuid: &str,
    ) -> CoreResult<MarkPendingOutcome> {
        let _uuid_guard = self.lock_uuid(uuid).await;
        if self.active_connection_info(node_id).is_some() {
            return Ok(MarkPendingOutcome::Online);
        }
        if node::mark_uninstall_pending(&self.inner.database, node_id).await? {
            Ok(MarkPendingOutcome::Marked)
        } else {
            Ok(MarkPendingOutcome::NotFound)
        }
    }

    /// 复用批量删除机制在 `uninstall_request_id` 匹配时删除单个节点并执行提交后清理。
    pub(super) async fn delete_node_if_uninstall_matches(
        &self,
        node_id: i64,
        request_id: u64,
    ) -> CoreResult<bool> {
        let uuid = {
            let from_mem = self
                .inner
                .hub_state
                .read()
                .unwrap()
                .states
                .get(&node_id)
                .map(|entry| entry.state.uuid.clone());
            match from_mem {
                Some(uuid) => Some(uuid),
                None => node::lookup_node_uuid(&self.inner.database, node_id).await?,
            }
        };
        let Some(uuid) = uuid else {
            return Ok(false);
        };
        self.delete_nodes_with(vec![(node_id, uuid)], move |tx| {
            let deleted = node::delete_if_uninstall_request_matches_in_tx(tx, node_id, request_id)?;
            Ok((deleted, deleted))
        })
        .await
    }

    async fn delete_nodes_with<T, F>(
        &self,
        mut targets: Vec<(i64, String)>,
        delete_in_tx: F,
    ) -> CoreResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&pikalot_core::storage::Transaction<'_>) -> CoreResult<(T, bool)>
            + Send
            + 'static,
    {
        // 握手只持有一把 UUID 锁。所有批次按相同顺序加锁，且持锁至事务回调执行完毕。
        targets.sort_unstable_by(|a, b| a.1.cmp(&b.1));
        let mut guards = Vec::with_capacity(targets.len());
        for (_, uuid) in &targets {
            guards.push(self.lock_uuid(uuid).await);
        }
        let hub = self.clone();
        let task = self.inner.deletion_tasks.spawn(async move {
            let completion_hub = hub.clone();
            let (value, deleted) = hub
                .inner
                .database
                .write_with_completion(move |tx| {
                    let written = delete_in_tx(tx);
                    let deleted = matches!(&written, Ok((_, true)));
                    (written, move |committed| {
                        // 与刷盘共享写线程，下一笔事务看不到已删除节点的待写指标。
                        if committed && deleted {
                            completion_hub.finish_node_deletion(&targets);
                            if let Some(cleanup) = completion_hub.inner.probe_cleanup.get() {
                                cleanup.trigger();
                            }
                        }
                        drop(guards);
                    })
                })
                .await?;
            if deleted {
                if let Some(handler) = hub.inner.migration_handler.get() {
                    handler.on_nodes_deleted(&hub).await;
                }
            }
            Ok(value)
        });
        task.await?
    }

    fn finish_node_deletion(&self, targets: &[(i64, String)]) {
        let mut connections = Vec::new();
        {
            let mut guard = self.inner.hub_state.write().unwrap();
            for (id, _) in targets {
                self.inner.relays.disconnect_node(*id);
                guard.states.remove(id);
                guard.uninstalling.remove(id);
                guard.endpoint_waiters.remove(id);
                guard.batch_endpoints.remove(id);
                connections.extend(guard.connections.remove(id));
            }
        }
        for connection in connections {
            connection.close.cancel();
        }
        let sinks = self.inner.metrics_sinks.read().unwrap().clone();
        for (id, _) in targets {
            if let Some(events) = self.inner.monitoring_events.get() {
                events.node_deleted(*id);
            }
            for sink in &sinks {
                sink.on_node_removed(*id);
            }
            self.evict_node_history(*id);
        }
    }

    /// 将内存中变动的 `last_seen_at` / `last_metrics` 与全部已注册 `MetricsSink` 在同一事务中落盘。
    ///
    /// 快照、事务和完成回调都在同一写线程任务中执行，调用方取消等待不影响已入队的刷盘。
    pub async fn flush_metrics(&self, reason: FlushReason) -> CoreResult<()> {
        let hub = self.clone();
        self.inner
            .database
            .write_with_completion(move |tx| {
                let dirty = {
                    let mut guard = hub.inner.hub_state.write().unwrap();
                    let mut items = Vec::new();
                    for entry in guard.states.values_mut() {
                        if entry.dirty {
                            entry.dirty = false;
                            items.push(DirtyNodeMetrics {
                                node_id: entry.state.node_id,
                                last_seen_at: entry.state.last_seen_at,
                                last_metrics: entry.state.metrics.clone(),
                            });
                        }
                    }
                    items
                };
                let sinks = hub.inner.metrics_sinks.read().unwrap().clone();
                let now_ms = hub.now_ms();
                let written = (|| {
                    node::flush_node_metrics_in_tx(tx, &dirty)?;
                    for sink in &sinks {
                        sink.flush_in_tx(tx, now_ms, reason)?;
                    }
                    Ok(())
                })();
                (written, move |committed| {
                    if committed {
                        for sink in &sinks {
                            sink.on_flush_committed(now_ms, reason);
                        }
                    } else {
                        // 只恢复本次快照中仍存在的节点，保留期间到达的新指标。
                        let mut guard = hub.inner.hub_state.write().unwrap();
                        for item in dirty {
                            if let Some(entry) = guard.states.get_mut(&item.node_id) {
                                entry.dirty = true;
                            }
                        }
                    }
                })
            })
            .await
    }

    /// 定期刷盘入口（`FlushReason::Periodic`）。
    pub async fn flush_dirty_metrics(&self) -> CoreResult<()> {
        self.flush_metrics(FlushReason::Periodic).await
    }

    /// 停机补写入口（`FlushReason::Shutdown`）。
    pub async fn flush_on_shutdown(&self) -> CoreResult<()> {
        self.flush_metrics(FlushReason::Shutdown).await
    }

    /// 每分钟刷盘后台循环（由 `service.rs` 启动，停机时经 `stop` 退出）。
    pub async fn run_flush_loop(self, stop: CancellationToken) {
        let period = self.inner.config.metrics_flush_interval;
        let mut ticker = interval_at(Instant::now() + period, period);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                _ = ticker.tick() => {
                    if let Err(error) = self.flush_dirty_metrics().await {
                        tracing::error!(%error, "定期持久化节点实时状态失败");
                    }
                }
            }
        }
    }

    /// 停机时主动关闭全部节点连接，等待 WebSocket 和节点删除任务退出。
    pub async fn shutdown(&self) {
        self.inner.relays.stop();
        let mut tokens = Vec::new();
        for active in self.inner.hub_state.read().unwrap().connections.values() {
            tokens.push(active.close.clone());
        }
        for probe in self.inner.probes.lock().unwrap().values() {
            tokens.push(probe.close.clone());
        }
        for token in tokens {
            token.cancel();
        }
        while self.inner.active_tasks.load(Ordering::Acquire) > 0 {
            let notified = self.inner.tasks_drained.notified();
            if self.inner.active_tasks.load(Ordering::Acquire) == 0 {
                break;
            }
            notified.await;
        }
        self.inner.deletion_tasks.close();
        self.inner.deletion_tasks.wait().await;
        self.inner.relays.wait().await;
    }

    fn track_task(&self) -> TaskGuard {
        self.inner.active_tasks.fetch_add(1, Ordering::AcqRel);
        TaskGuard {
            inner: Arc::clone(&self.inner),
        }
    }

    fn is_active_connection(&self, node_id: i64, conn_id: u64) -> bool {
        let guard = self.inner.hub_state.read().unwrap();
        guard
            .connections
            .get(&node_id)
            .is_some_and(|active| active.conn_id == conn_id)
            && guard.states.contains_key(&node_id)
    }

    fn register_connection(
        &self,
        registered: &RegisteredNode,
        hello: &Hello,
        port: u16,
        outbound: mpsc::Sender<OutboundFrame>,
        close: CancellationToken,
        now_ms: i64,
    ) -> u64 {
        let protocol_matched = hello.protocol_version == self.master_protocol_version();
        let uninstall_blocked = registered.uninstall_pending && !hello.remote_uninstall_disabled;
        let conn_id = self.inner.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let previous = {
            let mut guard = self.inner.hub_state.write().unwrap();
            let prev = guard.connections.insert(
                registered.id,
                ActiveConnection {
                    conn_id,
                    port,
                    uninstall_blocked,
                    outbound,
                    close,
                },
            );
            if let Some(old) = prev.as_ref() {
                guard.endpoint_waiters.remove(&registered.id);
                guard.batch_endpoints.remove(&registered.id);
                if guard
                    .uninstalling
                    .get(&registered.id)
                    .is_some_and(|active| active.conn_id == old.conn_id)
                {
                    guard.uninstalling.remove(&registered.id);
                }
            }
            let entry = guard
                .states
                .entry(registered.id)
                .or_insert_with(|| LiveEntry {
                    state: NodeLiveState {
                        node_id: registered.id,
                        uuid: registered.uuid.clone(),
                        connected: true,
                        protocol_version: Some(hello.protocol_version),
                        protocol_matched,
                        last_seen_at: Some(now_ms),
                        metrics: registered.last_metrics.clone(),
                    },
                    dirty: true,
                    report: node::NodeReport::default(),
                    last_conn_id: None,
                    config_write: Arc::default(),
                });
            entry.last_conn_id = Some(conn_id);
            entry.report.agent_version = Some(hello.agent_version.clone());
            entry.report.protocol_version = Some(hello.protocol_version);
            entry.report.connected_address = Some(hello.server_address.clone());
            entry.report.connected_tls = Some(hello.tls);
            entry.report.force_update_disabled = Some(hello.force_update_disabled);
            entry.report.remote_uninstall_disabled = Some(hello.remote_uninstall_disabled);
            entry.state.connected = true;
            entry.state.protocol_version = Some(hello.protocol_version);
            entry.state.protocol_matched = protocol_matched;
            entry.state.last_seen_at = Some(
                entry
                    .state
                    .last_seen_at
                    .map_or(now_ms, |prev_seen| prev_seen.max(now_ms)),
            );
            if entry.state.metrics.is_none() {
                entry.state.metrics = registered.last_metrics.clone();
            }
            entry.dirty = true;
            // 在写锁内发送事件，确保 Online/Offline 顺序与连接状态变更顺序完全一致。
            let _ = self.inner.events.send(NodeEvent::Online(NodeOnlineEvent {
                node_id: registered.id,
                uuid: registered.uuid.clone(),
                owner_id: registered.owner_id,
                is_new: registered.is_new,
                protocol_version: hello.protocol_version,
                protocol_matched,
                agent_version: hello.agent_version.clone(),
                connected_address: hello.server_address.clone(),
                connected_tls: hello.tls,
                force_update_disabled: hello.force_update_disabled,
                remote_uninstall_disabled: hello.remote_uninstall_disabled,
                port,
                at_ms: now_ms,
            }));
            prev
        };
        if let Some(old) = previous {
            old.close.cancel();
        }
        conn_id
    }

    fn unregister_connection(&self, node_id: i64, uuid: String, conn_id: u64) {
        self.inner
            .relays
            .disconnect_mcp_connection(node_id, conn_id);
        let mut guard = self.inner.hub_state.write().unwrap();
        let is_current = guard
            .connections
            .get(&node_id)
            .is_some_and(|active| active.conn_id == conn_id);
        if !is_current {
            return;
        }
        guard.connections.remove(&node_id);
        guard.endpoint_waiters.remove(&node_id);
        guard.batch_endpoints.remove(&node_id);
        self.inner.task_results.disconnected(node_id, conn_id);
        if guard
            .uninstalling
            .get(&node_id)
            .is_some_and(|active| active.conn_id == conn_id)
        {
            guard.uninstalling.remove(&node_id);
        }
        if let Some(entry) = guard.states.get_mut(&node_id) {
            entry.state.connected = false;
        }
        // 在写锁内发送事件，避免旧连接注销后、发送前被新连接抢先发出 Online。
        let _ = self.inner.events.send(NodeEvent::Offline(NodeOfflineEvent {
            node_id,
            uuid,
            at_ms: self.now_ms(),
        }));
    }

    fn touch_last_seen(&self, node_id: i64, conn_id: u64, now_ms: i64) -> bool {
        let mut guard = self.inner.hub_state.write().unwrap();
        if !guard
            .connections
            .get(&node_id)
            .is_some_and(|active| active.conn_id == conn_id)
        {
            return false;
        }
        let Some(entry) = guard.states.get_mut(&node_id) else {
            return false;
        };
        entry.state.last_seen_at = Some(
            entry
                .state
                .last_seen_at
                .map_or(now_ms, |prev| prev.max(now_ms)),
        );
        entry.dirty = true;
        true
    }

    fn record_metrics(
        &self,
        node_id: i64,
        conn_id: u64,
        metrics: NodeMetrics,
        now_ms: i64,
    ) -> bool {
        let sinks = self.inner.metrics_sinks.read().unwrap().clone();
        let mut guard = self.inner.hub_state.write().unwrap();
        if !guard
            .connections
            .get(&node_id)
            .is_some_and(|active| active.conn_id == conn_id)
        {
            return false;
        }
        let Some(entry) = guard.states.get_mut(&node_id) else {
            return false;
        };
        entry.state.last_seen_at = Some(
            entry
                .state
                .last_seen_at
                .map_or(now_ms, |prev| prev.max(now_ms)),
        );
        entry.state.metrics = Some(metrics.clone());
        entry.dirty = true;
        let sample = MetricsSample {
            node_id,
            received_at: now_ms,
            metrics,
        };
        for sink in &sinks {
            sink.on_metrics(&sample);
        }
        true
    }

    fn emit_result(
        &self,
        node_id: i64,
        conn_id: u64,
        received_at: i64,
        payload: AgentResultPayload,
    ) -> bool {
        let guard = self.inner.hub_state.read().unwrap();
        if !guard
            .connections
            .get(&node_id)
            .is_some_and(|active| active.conn_id == conn_id)
            || !guard.states.contains_key(&node_id)
        {
            return false;
        }
        if let AgentResultPayload::TaskResult(result) = &payload {
            self.inner
                .task_results
                .deliver(node_id, conn_id, result.clone());
        }
        if self
            .inner
            .results
            .send(AgentResult {
                node_id,
                received_at,
                payload,
            })
            .is_err()
        {
            tracing::debug!(node_id, "无活跃订阅者，忽略节点上行结果");
        }
        true
    }

    fn emit_public_ip_changed(
        &self,
        node_id: i64,
        conn_id: u64,
        change: PublicIpChange,
        received_at: i64,
    ) {
        let guard = self.inner.hub_state.read().unwrap();
        if !guard
            .connections
            .get(&node_id)
            .is_some_and(|active| active.conn_id == conn_id)
            || !guard.states.contains_key(&node_id)
        {
            return;
        }
        let _ = self
            .inner
            .events
            .send(NodeEvent::PublicIpChanged(PublicIpChangedEvent {
                node_id,
                old_ipv4: change.old_ipv4,
                old_ipv6: change.old_ipv6,
                old_use_ipv6_for_region: change.old_use_ipv6_for_region,
                ipv4: change.ipv4,
                ipv6: change.ipv6,
                use_ipv6_for_region: change.use_ipv6_for_region,
                at_ms: received_at,
            }));
    }
}

struct TaskGuard {
    inner: Arc<AgentHubInner>,
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        if self.inner.active_tasks.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.inner.tasks_drained.notify_waiters();
        }
    }
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/agent/v1/ws", get(ws_handler))
        .route("/agent/v1/stream/{token}", get(relay::node_ws))
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Extension(hub): Extension<AgentHub>,
    Extension(client_ip): Extension<ClientIp>,
    Extension(port_closing): Extension<PortClosing>,
    Extension(local_port): Extension<LocalPort>,
) -> Result<Response, ApiError> {
    let permit = hub
        .inner
        .handshake_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| rate_limit::limited())?;
    if !hub
        .inner
        .handshake_limits
        .admit(client_ip.0, Instant::now())
    {
        return Err(rate_limit::limited());
    }
    Ok(ws
        .max_frame_size(MAX_CONTROL_FRAME)
        .max_message_size(MAX_CONTROL_FRAME)
        .on_upgrade(move |socket| async move {
            let _guard = hub.track_task();
            let close = port_closing.0.child_token();
            let id = hub.inner.next_conn_id.fetch_add(1, Ordering::Relaxed);
            let ip = client_ip.0.to_canonical();
            hub.inner
                .sockets
                .lock()
                .unwrap()
                .insert(id, (ip, close.clone()));
            // 注册后复查封禁，覆盖 HTTP 检查与 WebSocket 升级之间的提交。
            if !hub.inner.database.waf().is_manually_blocked(ip) {
                handle_socket(socket, hub.clone(), client_ip, close, local_port.0, permit).await;
            }
            hub.inner.sockets.lock().unwrap().remove(&id);
        })
        .into_response())
}

async fn handle_socket(
    mut socket: WebSocket,
    hub: AgentHub,
    client_ip: ClientIp,
    port_closing: CancellationToken,
    port: u16,
    permit: OwnedSemaphorePermit,
) {
    let write_timeout = hub.config().write_timeout;
    let Some(hello) = recv_hello(&mut socket, hub.config().hello_timeout, &port_closing).await
    else {
        let _ = send_close(&mut socket, write_timeout, &port_closing).await;
        return;
    };

    if !valid_hello(&hello) {
        tracing::warn!(ip = %client_ip.0, "节点 Hello 字段非法，断开连接");
        let _ = send_close(&mut socket, write_timeout, &port_closing).await;
        return;
    }

    let uuid_lower = hello.uuid.to_ascii_lowercase();
    let precheck = match node::precheck_hello(
        &hub.inner.database,
        hello.secret.clone(),
        uuid_lower.clone(),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::error!(%error, ip = %client_ip.0, "节点 Hello 只读认证数据库错误");
            let _ = send_close(&mut socket, write_timeout, &port_closing).await;
            return;
        }
    };

    let expected_existing_node_id = match precheck {
        PreAuthOutcome::AuthFailed => {
            tracing::warn!(ip = %client_ip.0, "节点连接密钥无效，拒绝连接");
            let _ = send_envelope(
                &mut socket,
                Payload::Reject(Reject {
                    reason: RejectReason::AuthFailed as i32,
                    detail: "连接密钥无效".into(),
                }),
                write_timeout,
                None,
                &port_closing,
            )
            .await;
            let _ = send_close(&mut socket, write_timeout, &port_closing).await;
            return;
        }
        PreAuthOutcome::OwnerMismatch => {
            tracing::warn!(ip = %client_ip.0, "节点 UUID 属于其他用户，拒绝连接");
            let _ = send_envelope(
                &mut socket,
                Payload::Reject(Reject {
                    reason: RejectReason::OwnerMismatch as i32,
                    detail: "节点 UUID 属于其他用户".into(),
                }),
                write_timeout,
                None,
                &port_closing,
            )
            .await;
            let _ = send_close(&mut socket, write_timeout, &port_closing).await;
            return;
        }
        PreAuthOutcome::Allowed { .. } if hello.probe => {
            drop(permit);
            handle_probe(socket, hub, port_closing, port).await;
            return;
        }
        PreAuthOutcome::Allowed {
            existing_node_id, ..
        } => existing_node_id,
    };

    // 正式控制连接：按 UUID 串行执行写库认证与内存注册，确保库中字段与内存活跃连接一致，
    // 且与节点删除互斥。
    let (registered, conn_id, outbound_rx, conn_close) = {
        let _uuid_guard = hub.lock_uuid(&uuid_lower).await;
        if port_closing.is_cancelled() {
            let _ = send_close(&mut socket, write_timeout, &port_closing).await;
            return;
        }
        let now_ms = hub.now_ms();
        let registration = HelloRegistration {
            secret: hello.secret.clone(),
            uuid: uuid_lower.clone(),
            protocol_version: hello.protocol_version,
            agent_version: hello.agent_version.clone(),
            server_address: hello.server_address.clone(),
            tls: hello.tls,
            force_update_disabled: hello.force_update_disabled,
            remote_uninstall_disabled: hello.remote_uninstall_disabled,
            probe: false,
            now_ms,
        };
        let outcome = match node::register_hello_after_precheck(
            &hub.inner.database,
            registration,
            expected_existing_node_id,
        )
        .await
        {
            Ok(Some(outcome)) => outcome,
            Ok(None) => {
                tracing::info!(uuid = %uuid_lower, "握手期间节点已被删除，放弃注册");
                let _ = send_close(&mut socket, write_timeout, &port_closing).await;
                return;
            }
            Err(error) => {
                tracing::error!(%error, ip = %client_ip.0, "节点 Hello 认证数据库错误");
                let _ = send_close(&mut socket, write_timeout, &port_closing).await;
                return;
            }
        };

        match outcome {
            AuthOutcome::AuthFailed => {
                drop(_uuid_guard);
                tracing::warn!(ip = %client_ip.0, "节点连接密钥无效，拒绝连接");
                let _ = send_envelope(
                    &mut socket,
                    Payload::Reject(Reject {
                        reason: RejectReason::AuthFailed as i32,
                        detail: "连接密钥无效".into(),
                    }),
                    write_timeout,
                    None,
                    &port_closing,
                )
                .await;
                let _ = send_close(&mut socket, write_timeout, &port_closing).await;
                return;
            }
            AuthOutcome::OwnerMismatch => {
                drop(_uuid_guard);
                tracing::warn!(ip = %client_ip.0, "节点 UUID 属于其他用户，拒绝连接");
                let _ = send_envelope(
                    &mut socket,
                    Payload::Reject(Reject {
                        reason: RejectReason::OwnerMismatch as i32,
                        detail: "节点 UUID 属于其他用户".into(),
                    }),
                    write_timeout,
                    None,
                    &port_closing,
                )
                .await;
                let _ = send_close(&mut socket, write_timeout, &port_closing).await;
                return;
            }
            AuthOutcome::ProbeAccepted { .. } => unreachable!("probe 已在只读分支处理"),
            AuthOutcome::Connected(registered) => {
                let (outbound_tx, outbound_rx) =
                    mpsc::channel::<OutboundFrame>(OUTBOUND_QUEUE_CAPACITY);
                let conn_close = CancellationToken::new();
                let conn_id = hub.register_connection(
                    &registered,
                    &hello,
                    port,
                    outbound_tx,
                    conn_close.clone(),
                    now_ms,
                );
                (*registered, conn_id, outbound_rx, conn_close)
            }
        }
    };

    drop(permit);
    handle_control(
        socket,
        hub,
        registered,
        conn_id,
        outbound_rx,
        conn_close,
        hello,
        port_closing,
    )
    .await;
}

async fn recv_hello(
    socket: &mut WebSocket,
    hello_timeout: Duration,
    port_closing: &CancellationToken,
) -> Option<Hello> {
    let deadline = Instant::now() + hello_timeout;
    loop {
        let message = tokio::select! {
            biased;
            () = port_closing.cancelled() => return None,
            result = timeout_at(deadline, socket.recv()) => match result {
                Ok(Some(Ok(message))) => message,
                _ => return None,
            },
        };
        match message {
            Message::Binary(bytes) => match decode_envelope(&bytes) {
                Ok(Some(Payload::Hello(hello))) => return Some(hello),
                Ok(None) => continue,
                Ok(Some(_)) | Err(_) => return None,
            },
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(_) | Message::Text(_) => return None,
        }
    }
}

async fn handle_probe(
    mut socket: WebSocket,
    hub: AgentHub,
    port_closing: CancellationToken,
    port: u16,
) {
    let write_timeout = hub.config().write_timeout;
    if send_envelope(
        &mut socket,
        Payload::Welcome(Welcome {
            protocol_version: hub.master_protocol_version(),
            update_policy: None,
        }),
        write_timeout,
        None,
        &port_closing,
    )
    .await
    .is_err()
    {
        return;
    }

    let probe_id = hub.inner.next_conn_id.fetch_add(1, Ordering::Relaxed);
    let close = CancellationToken::new();
    hub.inner.probes.lock().unwrap().insert(
        probe_id,
        ProbeConnection {
            port,
            close: close.clone(),
        },
    );

    let deadline = Instant::now() + hub.config().probe_close_delay;
    loop {
        tokio::select! {
            biased;
            () = close.cancelled() => break,
            () = port_closing.cancelled() => break,
            () = tokio::time::sleep_until(deadline) => break,
            message = socket.recv() => match message {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => continue,
            },
        }
    }

    hub.inner.probes.lock().unwrap().remove(&probe_id);
    let _ = send_close(&mut socket, write_timeout, &port_closing).await;
}

#[allow(clippy::too_many_arguments)]
async fn handle_control(
    mut socket: WebSocket,
    hub: AgentHub,
    registered: RegisteredNode,
    conn_id: u64,
    mut outbound_rx: mpsc::Receiver<OutboundFrame>,
    conn_close: CancellationToken,
    hello: Hello,
    port_closing: CancellationToken,
) {
    let master_version = hub.master_protocol_version();
    let write_timeout = hub.config().write_timeout;
    let node_id = registered.id;
    let uuid = registered.uuid;
    let mut policy_changes = hub.inner.update_policy_changes.subscribe();
    let mut policy = match hub.update_policy(node_id).await {
        Ok(policy) => policy,
        Err(error) => {
            tracing::error!(node_id, %error, "读取节点更新策略失败");
            hub.unregister_connection(node_id, uuid, conn_id);
            return;
        }
    };

    if send_envelope(
        &mut socket,
        Payload::Welcome(Welcome {
            protocol_version: master_version,
            update_policy: Some(policy.clone()),
        }),
        write_timeout,
        Some(&conn_close),
        &port_closing,
    )
    .await
    .is_err()
    {
        drop(outbound_rx);
        hub.unregister_connection(node_id, uuid, conn_id);
        return;
    }

    if registered.uninstall_pending {
        if let Some(handler) = hub.inner.uninstall_handler.get() {
            handler
                .on_pending_node_connected(&hub, node_id, conn_id)
                .await;
        }
    }

    if let Some(handler) = hub.inner.migration_handler.get() {
        handler
            .on_node_connected(&hub, node_id, conn_id, &hello.server_address, hello.tls)
            .await;
    }

    let arch = hello.arch;
    let ping_period = hub.config().ping_period;
    let idle_timeout = hub.config().idle_timeout;
    let mut ping_interval = interval_at(Instant::now() + ping_period, ping_period);
    ping_interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut idle_deadline = Instant::now() + idle_timeout;
    let mut skip_close_frame = false;

    let (mut sink, mut stream) = socket.split();

    loop {
        tokio::select! {
            biased;
            () = conn_close.cancelled() => break,
            () = port_closing.cancelled() => break,
            change = policy_changes.recv() => {
                match change {
                    Ok(Some(id)) if id != node_id => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                    _ => {}
                }
                match hub.update_policy(node_id).await {
                    Ok(next) if next != policy => {
                        policy = next;
                        let bytes = Envelope { payload: Some(Payload::UpdatePolicy(policy.clone())) }.encode_to_vec();
                        if run_cancellable_write(write_timeout, Some(&conn_close), &port_closing, sink.send(Message::Binary(bytes.into()))).await.is_err() {
                            skip_close_frame = true;
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => tracing::error!(node_id, %error, "刷新节点更新策略失败"),
                }
            }
            outbound = outbound_rx.recv() => match outbound {
                Some(frame) => {
                    let write_res = run_cancellable_write(
                        write_timeout,
                        Some(&conn_close),
                        &port_closing,
                        sink.send(Message::Binary(frame.bytes.into())),
                    )
                    .await;
                    if let Some(tx) = frame.flushed {
                        let _ = tx.send(write_res);
                    }
                    if write_res.is_err() {
                        skip_close_frame = true;
                        break;
                    }
                }
                None => break,
            },
            _ = ping_interval.tick() => {
                if run_cancellable_write(
                    write_timeout,
                    Some(&conn_close),
                    &port_closing,
                    sink.send(Message::Ping(Default::default())),
                )
                .await
                .is_err()
                {
                    skip_close_frame = true;
                    break;
                }
            }
            incoming = timeout_at(idle_deadline, stream.next()) => match incoming {
                Ok(Some(Ok(Message::Binary(bytes)))) => {
                    idle_deadline = Instant::now() + idle_timeout;
                    let received_at = hub.now_ms();
                    if !hub.touch_last_seen(node_id, conn_id, received_at) {
                        break;
                    }
                    match decode_envelope(&bytes) {
                        Ok(Some(payload)) => {
                            handle_uplink_payload(
                                &hub,
                                node_id,
                                conn_id,
                                &uuid,
                                &arch,
                                payload,
                                received_at,
                            )
                            .await;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            tracing::warn!(node_id, %error, "节点发送无法解码的帧，断开连接");
                            break;
                        }
                    }
                }
                Ok(Some(Ok(Message::Ping(_)))) => {
                    idle_deadline = Instant::now() + idle_timeout;
                    if !hub.touch_last_seen(node_id, conn_id, hub.now_ms()) {
                        break;
                    }
                    if run_cancellable_write(
                        write_timeout,
                        Some(&conn_close),
                        &port_closing,
                        sink.flush(),
                    )
                    .await
                    .is_err()
                    {
                        skip_close_frame = true;
                        break;
                    }
                }
                Ok(Some(Ok(Message::Pong(_)))) => {
                    idle_deadline = Instant::now() + idle_timeout;
                    if !hub.touch_last_seen(node_id, conn_id, hub.now_ms()) {
                        break;
                    }
                }
                Ok(Some(Ok(Message::Close(_)))) | Ok(None) => break,
                Ok(Some(Ok(Message::Text(_)))) => {
                    tracing::warn!(node_id, "控制连接收到非二进制文本帧，断开连接");
                    break;
                }
                Ok(Some(Err(error))) => {
                    tracing::debug!(node_id, %error, "节点 WebSocket 读取失败");
                    break;
                }
                Err(_) => {
                    tracing::info!(node_id, "节点控制连接保活超时，断开连接");
                    break;
                }
            },
        }
    }

    // 退出循环后立即丢弃发送队列并注销连接，再尝试发送 Close，防止失效连接继续接收指令。
    drop(outbound_rx);
    hub.unregister_connection(node_id, uuid, conn_id);
    if !skip_close_frame {
        let close_timeout = write_timeout.min(Duration::from_secs(2));
        let _ = timeout(close_timeout, sink.send(Message::Close(None))).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_uplink_payload(
    hub: &AgentHub,
    node_id: i64,
    conn_id: u64,
    uuid: &str,
    arch: &str,
    payload: Payload,
    received_at: i64,
) {
    // 基础通道上行结果：协议版本不一致时也正常处理，未知 status 按失败保留（api.md §10.2）。
    match payload {
        Payload::UpdateState(state) => {
            if update_channels::valid_channel(&state.channel) {
                hub.update_node_report(node_id, conn_id, |report| {
                    report.update_channel = Some(state.channel);
                    report.automatic = Some(state.automatic);
                });
            }
            return;
        }
        Payload::UpdateResult(result) => {
            if let Some(recorder) = hub.inner.update_result_recorder.get() {
                recorder.handle_update_result(node_id, &result).await;
            }
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::UpdateResult(result),
            );
            return;
        }
        Payload::UninstallResult(result) => {
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::UninstallResult(result.clone()),
            );
            if let Some(handler) = hub.inner.uninstall_handler.get() {
                handler
                    .handle_uninstall_result(hub, node_id, conn_id, &result)
                    .await;
            }
            return;
        }
        _ => {}
    }

    match payload {
        Payload::HostInfo(info) => {
            let Some((stored, supports_terminal, supports_large_packet)) =
                validate_host_info(info, arch)
            else {
                tracing::warn!(node_id, "HostInfo 字段非法，已丢弃");
                return;
            };
            let _uuid_guard = hub.lock_uuid(uuid).await;
            if !hub.is_active_connection(node_id, conn_id) {
                return;
            }
            let hub_check = hub.clone();
            match hub
                .inner
                .database
                .write(move |tx| {
                    if !hub_check.is_active_connection(node_id, conn_id) {
                        return Ok(false);
                    }
                    node::update_host_info_in_tx(tx, node_id, &stored, received_at)?;
                    Ok(true)
                })
                .await
            {
                Ok(true) => {
                    let changed = hub.update_node_report(node_id, conn_id, |report| {
                        report.supports_terminal = Some(supports_terminal);
                        report.supports_large_packet.replace(supports_large_packet)
                            != Some(supports_large_packet)
                    });
                    if changed == Some(true) {
                        hub.node_monitoring_changed(node_id);
                    }
                }
                Ok(false) => {}
                Err(error) => tracing::error!(node_id, %error, "持久化 HostInfo 失败"),
            }
        }
        Payload::Metrics(metrics) => {
            let Some(validated) = validate_metrics(metrics) else {
                tracing::warn!(node_id, "Metrics 字段非法，已丢弃");
                return;
            };
            tracing::debug!(
                node_id,
                cpu = validated.cpu,
                mem_used = validated.mem_used,
                "收到节点实时指标"
            );
            hub.record_metrics(node_id, conn_id, validated, received_at);
        }
        Payload::PublicIp(ip) => {
            let Some((ipv4, ipv6, use_ipv6_for_region)) = validate_public_ip(ip) else {
                tracing::warn!(node_id, "PublicIp 字段非法，已丢弃");
                return;
            };
            let _uuid_guard = hub.lock_uuid(uuid).await;
            if !hub.is_active_connection(node_id, conn_id) {
                return;
            }
            let selected_ip = geo::select_ip(ipv4.as_deref(), ipv6.as_deref(), use_ipv6_for_region);
            let reported_ipv4 = ipv4.clone();
            let reported_ipv6 = ipv6.clone();
            let hub_check = hub.clone();
            match hub
                .inner
                .database
                .write_with_completion(move |tx| {
                    let updated = if hub_check.is_active_connection(node_id, conn_id) {
                        node::update_public_ip_in_tx(
                            tx,
                            node_id,
                            ipv4,
                            ipv6,
                            use_ipv6_for_region,
                            received_at,
                        )
                    } else {
                        Ok(None)
                    };
                    let reported = matches!(&updated, Ok(Some(_)));
                    (updated, move |committed| {
                        if committed && reported {
                            if let Some(geo) = hub_check.inner.geo.get() {
                                geo.report(node_id, selected_ip);
                            }
                        }
                    })
                })
                .await
            {
                Ok(Some(change)) => {
                    hub.update_node_report(node_id, conn_id, |report| {
                        report.ipv4 = reported_ipv4;
                        report.ipv6 = reported_ipv6;
                        report.use_ipv6_for_region = Some(use_ipv6_for_region);
                    });
                    if change.changed {
                        hub.emit_public_ip_changed(node_id, conn_id, change, received_at);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::error!(node_id, %error, "持久化 PublicIp 失败");
                }
            }
        }
        Payload::ProbeStats(stats) => {
            hub.update_node_report(node_id, conn_id, |report| {
                (report.probe_interval_min_ms, report.probe_interval_max_ms) =
                    match (stats.min_interval_ms, stats.max_interval_ms) {
                        (Some(min), Some(max)) => (Some(min), Some(max)),
                        _ => (None, None),
                    };
            });
        }
        Payload::ProbeResult(result) => {
            if !valid_probe_result(&result) {
                tracing::warn!(node_id, "ProbeResult 字段非法，已丢弃");
                return;
            }
            if !hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::ProbeResult(result.clone()),
            ) {
                return;
            }
            if let Some(results) = hub.inner.probe_results.get() {
                let _ = results
                    .send(super::probe_scheduler::ReceivedProbe {
                        node_id,
                        conn_id,
                        received_at,
                        received_instant: Instant::now(),
                        result,
                    })
                    .await;
            }
        }
        Payload::TaskResult(result) => {
            if !valid_task_result(&result) {
                tracing::warn!(node_id, "TaskResult 字段非法，已丢弃");
                return;
            }
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::TaskResult(result),
            );
        }
        Payload::EndpointResult(result) => {
            if let Some(request_id) = result.request_id {
                hub.deliver_endpoint_result(node_id, conn_id, request_id, result);
                return;
            }
            hub.finish_batch_endpoint(node_id, conn_id, result.seq);
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::EndpointResult(result.clone()),
            );
            if let Some(handler) = hub.inner.migration_handler.get() {
                handler.on_endpoint_result(node_id, &result).await;
            }
        }
        Payload::ConfigData(result) => {
            if !valid_config_data(&result) {
                tracing::warn!(node_id, "ConfigData 字段非法，已丢弃");
                return;
            }
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::ConfigData(result),
            );
        }
        Payload::ConfigViewData(result) => {
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::ConfigViewData(result),
            );
        }
        Payload::ConfigSetResult(result) => {
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::ConfigSetResult(result),
            );
        }
        Payload::StreamError(result) => {
            if !valid_stream_error(&result) {
                tracing::warn!(node_id, "StreamError 字段非法，已丢弃");
                return;
            }
            hub.relays().stream_error(node_id, conn_id, result.clone());
            hub.emit_result(
                node_id,
                conn_id,
                received_at,
                AgentResultPayload::StreamError(result),
            );
        }
        _ => {
            tracing::warn!(node_id, "收到非上行方向的协议消息，已丢弃");
        }
    }
}

fn valid_hello(hello: &Hello) -> bool {
    if hello.protocol_version == 0
        || hello.agent_version.is_empty()
        || hello.secret.is_empty()
        || !valid_uuid(&hello.uuid)
        || !valid_agent_address(&hello.server_address)
    {
        return false;
    }
    match hello.os.as_str() {
        "linux" => matches!(hello.arch.as_str(), "x86_64" | "aarch64"),
        "windows" => hello.arch == "x86_64",
        _ => false,
    }
}

fn validate_host_info(info: HostInfo, arch: &str) -> Option<(StoredHostInfo, bool, bool)> {
    if info.boot_time > i64::MAX as u64 {
        return None;
    }
    Some((
        StoredHostInfo {
            platform: info.platform,
            platform_version: info.platform_version,
            arch: arch.to_owned(),
            cpu_model: info.cpu_model,
            cpu_cores: info.cpu_cores,
            mem_total: info.mem_total,
            swap_total: info.swap_total,
            disk_total: info.disk_total,
            virtualization: info.virtualization,
            boot_time: info.boot_time,
        },
        info.supports_terminal,
        info.supports_large_packet,
    ))
}

fn validate_metrics(metrics: Metrics) -> Option<NodeMetrics> {
    if !metrics.cpu.is_finite()
        || !(0.0..=100.0).contains(&metrics.cpu)
        || !metrics.net_up_speed.is_finite()
        || metrics.net_up_speed < 0.0
        || !metrics.net_down_speed.is_finite()
        || metrics.net_down_speed < 0.0
        || metrics.net_up_total > i64::MAX as u64
        || metrics.net_down_total > i64::MAX as u64
        || metrics.boot_time > i64::MAX as u64
    {
        return None;
    }
    for load in [metrics.load1, metrics.load5, metrics.load15]
        .into_iter()
        .flatten()
    {
        if !load.is_finite() || load < 0.0 {
            return None;
        }
    }
    if let Some(temp) = metrics.temperature {
        if !temp.is_finite() {
            return None;
        }
    }
    Some(NodeMetrics {
        cpu: metrics.cpu,
        mem_used: metrics.mem_used,
        swap_used: metrics.swap_used,
        disk_used: metrics.disk_used,
        net_up_speed: metrics.net_up_speed,
        net_down_speed: metrics.net_down_speed,
        net_up_total: metrics.net_up_total,
        net_down_total: metrics.net_down_total,
        uptime: metrics.uptime,
        boot_time: metrics.boot_time,
        load1: metrics.load1,
        load5: metrics.load5,
        load15: metrics.load15,
        tcp_count: metrics.tcp_count,
        udp_count: metrics.udp_count,
        process_count: metrics.process_count,
        temperature: metrics.temperature,
    })
}

#[cfg(test)]
#[test]
fn validates_sqlite_integer_bounds_for_traffic_metrics() {
    let max = i64::MAX as u64;
    let metrics = Metrics {
        net_up_total: max,
        net_down_total: max,
        boot_time: max,
        ..Metrics::default()
    };
    assert!(validate_metrics(metrics).is_some());
    assert!(validate_metrics(Metrics {
        net_up_total: max + 1,
        ..metrics
    })
    .is_none());
    assert!(validate_metrics(Metrics {
        net_down_total: max + 1,
        ..metrics
    })
    .is_none());
    assert!(validate_metrics(Metrics {
        boot_time: max + 1,
        ..metrics
    })
    .is_none());
}

fn validate_public_ip(ip: PublicIp) -> Option<(Option<String>, Option<String>, bool)> {
    if let Some(ref v4) = ip.ipv4 {
        v4.parse::<Ipv4Addr>().ok()?;
    }
    if let Some(ref v6) = ip.ipv6 {
        v6.parse::<Ipv6Addr>().ok()?;
    }
    Some((ip.ipv4, ip.ipv6, ip.use_ipv6_for_region))
}

fn valid_probe_result(result: &ProbeResult) -> bool {
    if result.success {
        result.latency_ms.is_some_and(|v| v.is_finite() && v >= 0.0)
    } else {
        result.latency_ms.is_none()
    }
}

fn valid_task_result(result: &TaskResult) -> bool {
    match result.error_code {
        Some(code) => {
            matches!(
                TaskErrorCode::try_from(code),
                Ok(TaskErrorCode::TaskErrorDisabled
                    | TaskErrorCode::TaskErrorTimeout
                    | TaskErrorCode::TaskErrorFailed)
            ) && result.error.is_some()
                && result.exit_code.is_none()
        }
        None => result.error.is_none() && result.exit_code.is_some(),
    }
}

fn valid_config_data(data: &ConfigData) -> bool {
    match data.error_code {
        Some(code) => {
            matches!(
                ConfigErrorCode::try_from(code),
                Ok(ConfigErrorCode::ConfigErrorFailed)
            ) && data.config.is_none()
        }
        None => data.config.is_some() && data.error.is_none(),
    }
}

fn valid_stream_error(error: &StreamError) -> bool {
    !error.token.is_empty()
        && matches!(
            StreamErrorCode::try_from(error.code),
            Ok(StreamErrorCode::StreamErrorDisabled
                | StreamErrorCode::StreamErrorUnsupported
                | StreamErrorCode::StreamErrorFailed)
        )
}

fn decode_envelope(bytes: &[u8]) -> Result<Option<Payload>, String> {
    let mut fields = bytes;
    let mut has_payload = false;
    while !fields.is_empty() {
        let (tag, wire) = encoding::decode_key(&mut fields).map_err(|e| e.to_string())?;
        if matches!(tag, 1..=7 | 20..=39) {
            if has_payload {
                return Err("Envelope 包含多条消息".into());
            }
            has_payload = true;
        }
        encoding::skip_field(wire, tag, &mut fields, encoding::DecodeContext::default())
            .map_err(|e| e.to_string())?;
    }
    Ok(Envelope::decode(bytes).map_err(|e| e.to_string())?.payload)
}

#[cfg(test)]
#[test]
fn decode_envelope_counts_update_state_as_payload() {
    let metrics = Envelope {
        payload: Some(Payload::Metrics(Metrics::default())),
    }
    .encode_to_vec();
    let update_state = Envelope {
        payload: Some(Payload::UpdateState(pikalot_protocol::UpdateState {
            channel: "dev".into(),
            automatic: true,
        })),
    }
    .encode_to_vec();
    let mut frame = metrics;
    frame.extend_from_slice(&update_state);

    assert_eq!(decode_envelope(&frame), Err("Envelope 包含多条消息".into()));
    assert!(matches!(
        decode_envelope(&update_state),
        Ok(Some(Payload::UpdateState(state))) if state.channel == "dev" && state.automatic
    ));
}

async fn run_cancellable_write<F, E>(
    write_timeout: Duration,
    conn_close: Option<&CancellationToken>,
    port_closing: &CancellationToken,
    fut: F,
) -> Result<(), ()>
where
    F: Future<Output = Result<(), E>>,
{
    match conn_close {
        Some(close) => tokio::select! {
            biased;
            () = close.cancelled() => Err(()),
            () = port_closing.cancelled() => Err(()),
            res = timeout(write_timeout, fut) => match res {
                Ok(Ok(())) => Ok(()),
                _ => Err(()),
            },
        },
        None => tokio::select! {
            biased;
            () = port_closing.cancelled() => Err(()),
            res = timeout(write_timeout, fut) => match res {
                Ok(Ok(())) => Ok(()),
                _ => Err(()),
            },
        },
    }
}

async fn send_envelope(
    socket: &mut WebSocket,
    payload: Payload,
    write_timeout: Duration,
    conn_close: Option<&CancellationToken>,
    port_closing: &CancellationToken,
) -> Result<(), ()> {
    let bytes = Envelope {
        payload: Some(payload),
    }
    .encode_to_vec();
    run_cancellable_write(
        write_timeout,
        conn_close,
        port_closing,
        socket.send(Message::Binary(bytes.into())),
    )
    .await
}

async fn send_close(
    socket: &mut WebSocket,
    write_timeout: Duration,
    port_closing: &CancellationToken,
) -> Result<(), ()> {
    let close_timeout = write_timeout.min(Duration::from_secs(2));
    run_cancellable_write(
        close_timeout,
        None,
        port_closing,
        socket.send(Message::Close(None)),
    )
    .await
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
