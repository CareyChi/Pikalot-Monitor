pub mod account;
pub mod agent;
mod alert_api;
mod alert_engine;
mod api_tokens;
pub mod http;
pub mod listeners;
mod maintenance;
mod master_update;
mod mcp;
mod nat;
mod nat_proxy;

mod connection_settings;
#[cfg(test)]
mod d06_measure;
mod data;
mod ddns;
mod ext_netcard;
mod ext_traffic;
pub(crate) mod extensions;
mod geo;
mod history_cache;
mod ip_notify;
mod monitor_notify;
mod monitoring;
mod node_config;
mod node_removal;
mod node_upgrade;
mod notification_api;
mod notify;
pub(crate) mod oauth;
mod outbound;
mod presence;
mod probe_scheduler;
mod rate_limit;
mod realtime;
mod relay;
mod remote_node;
mod resource_history;
mod server_management;
mod snapshot;
mod system_settings;
mod task_api;
mod task_runner;
mod theme;
mod traffic;
mod waf_management;

use crate::Config;
use axum::Router;
use listeners::Listeners;
use pikalot_core::storage::{Database, Result};
use std::{future::Future, io, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio::time::{timeout_at, Instant};
use tokio_util::sync::CancellationToken;
use tracing::{
    field::{Field, Visit},
    Event, Subscriber,
};
use tracing_subscriber::{
    filter::LevelFilter,
    layer::{Context, SubscriberExt},
    util::SubscriberInitExt,
    Layer,
};

const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);

fn init_logging(level: tracing::Level) -> Result<()> {
    tracing_subscriber::registry()
        .with(LevelFilter::from_level(level))
        .with(WebSocketLogFilter)
        .with(mcp::logging::McpLogFilter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(io::stderr),
        )
        .try_init()?;
    Ok(())
}

struct WebSocketLogFilter;

impl<S: Subscriber> Layer<S> for WebSocketLogFilter {
    fn event_enabled(&self, event: &Event<'_>, _: Context<'_, S>) -> bool {
        let target = event.metadata().target();
        if target == "log" {
            // tracing-log 将桥接事件的原始目标保存为 log.target。
            let mut target = WebSocketLogTarget::default();
            event.record(&mut target);
            !target.excluded
        } else {
            !is_websocket_log_target(target)
        }
    }
}

fn is_websocket_log_target(target: &str) -> bool {
    matches!(
        target.split("::").next(),
        Some("tungstenite" | "tokio_tungstenite")
    )
}

#[derive(Default)]
struct WebSocketLogTarget {
    excluded: bool,
}

impl Visit for WebSocketLogTarget {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "log.target" {
            self.excluded = is_websocket_log_target(value);
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

#[tokio::main]
pub(crate) async fn run(config: Config, path: PathBuf) -> Result<()> {
    init_logging(config.log_level.parse()?)?;

    let shutdown = ShutdownSignal::new()?;
    match path.metadata() {
        Ok(_) => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err("数据库不存在，请先运行 init".into());
        }
        Err(error) => return Err(error.into()),
    }
    let history_path = config.history_path(&path)?;
    let mut history = resource_history::ResourceHistory::default();
    let database = Arc::new(Database::open(path)?);
    let agent_hub = agent::AgentHub::new(database.clone());
    let auth = account::AuthContext::new(database.clone()).with_relays(agent_hub.relays().clone());
    let auth_tasks = auth.auth_tasks();
    let startup_ms = agent_hub.now_ms();
    let listeners = Listeners::new();
    let mut maintenance_stop = None;
    let mut history_stop = None;
    let mut agent_flush_stop = None;
    let mut geo_stop = None;
    let mut snapshot_stop = None;
    let mut node_upgrade_stop = None;
    let mut probe_stop = None;
    let mut extension_cleanup = None;
    let mut netcard_stop = None;
    let mut notifier_stop = None;
    let mut task_stop = None;
    let mut alert_stop = None;
    let mut ddns_stop = None;
    let mut ip_notify_stop = None;
    let mut task_runner_handle: Option<task_runner::TaskRunner> = None;
    let mut mcp_handle: Option<mcp::McpContext> = None;
    let mut node_removal_handle: Option<node_removal::NodeRemovalService> = None;
    let mut connection_migration_handle: Option<connection_settings::ConnectionMigrationService> =
        None;
    let mut hooks = ShutdownHooks::default();
    {
        let hub = agent_hub.clone();
        hooks.add(Box::new(move |_| {
            let hub = hub.clone();
            Box::pin(async move { hub.flush_on_shutdown().await })
        }));
    }

    let startup_and_serve = async {
        database.migrate(extensions::migration_groups()).await?;
        history = resource_history::ResourceHistory::open(history_path)?;
        if let Some(sink) = history.sink() {
            agent_hub.register_metrics_sink(sink);
        }
        resource_history::cleanup(
            history.storage().as_deref(),
            &database,
            startup_ms,
            &CancellationToken::new(),
        )
        .await?;
        pikalot_core::mcp_audit::cleanup(&database, startup_ms, || false).await?;
        agent_hub.load_from_db().await?;
        let traffic_recorder =
            Arc::new(traffic::TrafficRecorder::load_from_db(&database, startup_ms).await?);
        agent_hub.register_metrics_sink(traffic_recorder.clone());
        let (port, old_ports, web_ip, agent_ip) = database
            .read(|connection| {
                if !connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM users WHERE role = 'admin')",
                    [],
                    |row| row.get::<_, bool>(0),
                )? {
                    return Err("数据库尚未初始化，请先运行 init".into());
                }
                let mut query = connection.prepare("SELECT value FROM settings WHERE key = ?1")?;
                let mut setting =
                    |key: &str| -> Result<String> { Ok(query.query_row([key], |row| row.get(0))?) };
                let port =
                    serde_json::from_str::<std::num::NonZeroU16>(&setting("panel_port")?)?.get();
                let mut old_port_stmt =
                    connection.prepare("SELECT port FROM endpoint_old_ports ORDER BY port ASC")?;
                let old_ports: Vec<u16> = old_port_stmt
                    .query_map([], |row| row.get::<_, u16>(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?
                    .into_iter()
                    .filter(|&p| p != port)
                    .collect();
                let web_ip = http::IpSource::new(
                    serde_json::from_str(&setting("web_use_direct_ip")?)?,
                    serde_json::from_str(&setting("web_real_ip_header")?)?,
                )?;
                let agent_ip = http::IpSource::new(
                    serde_json::from_str(&setting("agent_use_direct_ip")?)?,
                    serde_json::from_str(&setting("agent_real_ip_header")?)?,
                )?;
                Ok((port, old_ports, web_ip, agent_ip))
            })
            .await?;

        database
            .cleanup_p1(|| chrono::Utc::now().timestamp_millis())
            .await?;
        extensions::clean_orphans(&database).await?;
        theme::cleanup_imports(database.data_dir()).await?;
        ext_traffic::cleanup(&database, startup_ms, &CancellationToken::new()).await?;
        let ext_traffic = Arc::new(ext_traffic::TrafficRecorder::load_from_db(&database).await?);
        agent_hub.register_metrics_sink(ext_traffic.clone());
        let stop = CancellationToken::new();
        let (geo, worker) = geo::GeoService::start(database.clone(), stop.clone());
        geo_stop = Some((stop, worker));
        agent_hub.register_geo(geo.clone());
        let snapshot_store = snapshot::SnapshotStore::new(
            database.clone(),
            agent_hub.clone(),
            config.live_interval_secs,
        )
        .with_resource_history(history.storage().is_some());
        snapshot_store.refresh_once().await?;
        agent_hub.register_history_evictor(snapshot_store.history_evictor());
        let node_upgrade =
            node_upgrade::NodeUpgradeService::new(database.clone(), agent_hub.clone());
        agent_hub.register_update_result_recorder(node_upgrade.result_recorder());
        let node_removal =
            node_removal::NodeRemovalService::new(database.clone(), agent_hub.clone());
        agent_hub.register_uninstall_handler(node_removal.handler());
        node_removal_handle = Some(node_removal.clone());
        let connection_migration = connection_settings::ConnectionMigrationService::new(
            database.clone(),
            agent_hub.clone(),
            listeners.clone(),
        );
        agent_hub.register_migration_handler(connection_migration.handler());
        connection_migration_handle = Some(connection_migration.clone());
        let monitoring_events = pikalot_core::monitoring::MonitoringEvents::default();
        let stop = CancellationToken::new();
        let worker = extensions::start_cleanup(database.clone(), &monitoring_events, stop.clone());
        extension_cleanup = Some((stop, worker));
        let stop = CancellationToken::new();
        let (netcard, worker) = ext_netcard::NetcardService::start(
            database.clone(),
            &monitoring_events,
            snapshot_store.netcard_open(),
            stop.clone(),
        );
        netcard_stop = Some((stop, worker));
        let outbound = outbound::Outbound::new()?;
        let oauth = oauth::OAuth::new(config.oauth2.clone(), outbound.clone())?;
        let stop = CancellationToken::new();
        let (notifier, worker) = notify::Notifier::start(
            database.clone(),
            agent_hub.clone(),
            outbound.clone(),
            stop.clone(),
        );
        notifier_stop = Some((stop, worker));
        let stop = CancellationToken::new();
        let worker = ip_notify::start(database.clone(), &agent_hub, notifier.clone(), stop.clone());
        ip_notify_stop = Some((stop, worker));
        let stop = CancellationToken::new();
        let (task_runner, worker) = task_runner::TaskRunner::start(
            database.clone(),
            agent_hub.clone(),
            notifier.clone(),
            stop.clone(),
        )
        .await?;
        task_stop = Some((stop, worker));
        task_runner_handle = Some(task_runner.clone());
        let stop = CancellationToken::new();
        let probe_cleanup = probe_scheduler::ProbeCleanup::default();
        agent_hub.register_probe_cleanup(probe_cleanup.clone());
        let cleanup_worker = probe_cleanup.start(database.clone(), agent_hub.clone(), stop.clone());
        let worker = probe_scheduler::start(
            database.clone(),
            agent_hub.clone(),
            &monitoring_events,
            config.avg_ping_count,
            stop.clone(),
            Some(monitor_notify::MonitorNotify::new(
                notifier.clone(),
                task_runner.clone(),
            )),
        );
        probe_stop = Some((stop, worker, cleanup_worker));
        let stop = CancellationToken::new();
        let worker =
            ddns::DdnsService::start(database.clone(), agent_hub.clone(), outbound, stop.clone());
        ddns_stop = Some((stop, worker));
        let stop = CancellationToken::new();
        let (alert_engine, worker) = alert_engine::AlertEngine::start(
            database.clone(),
            agent_hub.clone(),
            traffic_recorder,
            notifier.clone(),
            task_runner.clone(),
            stop.clone(),
        );
        alert_stop = Some((stop, worker));
        let mcp_enabled = database
            .read(|connection| {
                let raw: String = connection.query_row(
                    "SELECT value FROM settings WHERE key='mcp_enabled'",
                    [],
                    |row| row.get(0),
                )?;
                Ok(serde_json::from_str::<bool>(&raw)?)
            })
            .await?;
        let mcp = mcp::McpContext::new(
            auth.clone(),
            agent_hub.clone(),
            task_runner.clone(),
            mcp_enabled,
        );
        mcp_handle = Some(mcp.clone());
        let router = routes(
            auth.clone(),
            agent_hub.clone(),
            http::ClientIps::new(config.trusted_proxies, web_ip, agent_ip),
            geo,
            snapshot_store.clone(),
            node_upgrade.clone(),
            node_removal,
            connection_migration,
            monitoring_events,
            probe_cleanup,
        );
        listeners.set_router(
            router
                .layer(axum::Extension(netcard))
                .layer(axum::Extension(ext_traffic))
                .layer(axum::Extension(history.clone()))
                .layer(axum::Extension(notifier))
                .layer(axum::Extension(task_runner))
                .layer(axum::Extension(alert_engine.changes().clone()))
                .layer(axum::Extension(oauth))
                .layer(axum::Extension(master_update::UpdateChannel(
                    config.channel.clone(),
                )))
                .layer(axum::Extension(mcp)),
        );
        listeners.open_port(port)?;
        tracing::info!(port, "面板开始监听");
        for old_port in old_ports {
            listeners.open_port(old_port)?;
            tracing::info!(port = old_port, "保留旧端口开始监听");
        }
        let stop = CancellationToken::new();
        let worker = tokio::spawn(maintenance::run(
            database.clone(),
            history.storage(),
            stop.clone(),
        ));
        maintenance_stop = Some((stop, worker));
        let stop = CancellationToken::new();
        let worker = tokio::spawn(history.clone().run(agent_hub.clone(), stop.clone()));
        history_stop = Some((stop, worker));
        let flush_stop = CancellationToken::new();
        let flush_worker = tokio::spawn(agent_hub.clone().run_flush_loop(flush_stop.clone()));
        agent_flush_stop = Some((flush_stop, flush_worker));
        let snap_stop = CancellationToken::new();
        let snap_worker = tokio::spawn(snapshot_store.run_loop(snap_stop.clone()));
        snapshot_stop = Some((snap_stop, snap_worker));
        let upgrade_stop = CancellationToken::new();
        let upgrade_worker = tokio::spawn(node_upgrade.run_loop(upgrade_stop.clone()));
        node_upgrade_stop = Some((upgrade_stop, upgrade_worker));

        listeners.wait_fatal_error().await
    };
    let result = tokio::select! {
        result = shutdown.recv() => result.map_err(Into::into),
        result = startup_and_serve => result,
    };

    auth.stop_auth_admission();
    drop(auth);
    agent_hub.relays().stop();
    let deadline = Instant::now() + SHUTDOWN_LIMIT;
    let cleanup = async {
        if let Some((stop, _)) = &history_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &maintenance_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &agent_flush_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &geo_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &snapshot_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &node_upgrade_stop {
            stop.cancel();
        }
        if let Some((stop, _, _)) = &probe_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &netcard_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &notifier_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &ip_notify_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &ddns_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &alert_stop {
            stop.cancel();
        }
        if let Some((stop, _)) = &task_stop {
            stop.cancel();
        }
        if let Some(mcp) = &mcp_handle {
            mcp.stop();
        }
        let listeners_result = listeners.shutdown().await;
        if let Some(mcp) = mcp_handle.take() {
            mcp.wait().await;
        }
        auth_tasks.wait().await;
        agent_hub.shutdown().await;
        let extension_result = match extension_cleanup {
            Some((stop, worker)) => {
                stop.cancel();
                worker.await.map_err(Into::into)
            }
            None => Ok(()),
        };
        if let Some(migration) = connection_migration_handle.take() {
            migration.shutdown().await;
        }
        if let Some(removal) = node_removal_handle.take() {
            removal.shutdown().await;
        }
        let upgrade_result = match node_upgrade_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let probe_result = match probe_stop {
            Some((_, worker, cleanup)) => {
                let result = worker.await.map_err(Into::into);
                result.and(cleanup.await.map_err(Into::into))
            }
            None => Ok(()),
        };
        let netcard_result = match netcard_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let snapshot_result = match snapshot_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let geo_result = match geo_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let flush_result = match agent_flush_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let maintenance_result = match maintenance_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let history_result = match history_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        if let Some(runner) = task_runner_handle.take() {
            runner.shutdown().await;
        }
        let ip_notify_result = match ip_notify_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let ddns_result = match ddns_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let alert_result = match alert_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let task_result = match task_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let notifier_result = match notifier_stop {
            Some((_, worker)) => worker.await.map_err(Into::into),
            None => Ok(()),
        };
        let hooks_result = hooks.flush(&database).await;
        drop(hooks);
        drop(listeners);
        drop(agent_hub);
        let history_close = history.close().await;
        let database = Arc::into_inner(database).ok_or("数据库仍被后台任务持有")?;
        let close_result = database.close().await;
        listeners_result
            .and(upgrade_result)
            .and(probe_result)
            .and(netcard_result)
            .and(extension_result)
            .and(snapshot_result)
            .and(geo_result)
            .and(flush_result)
            .and(maintenance_result)
            .and(history_result)
            .and(notifier_result)
            .and(task_result)
            .and(alert_result)
            .and(ddns_result)
            .and(ip_notify_result)
            .and(history_close)
            .and(hooks_result)
            .and(close_result)
    };
    match timeout_at(deadline, cleanup).await {
        Ok(cleanup_result) => result.and(cleanup_result),
        Err(_) => {
            tracing::error!("停机超过 10 秒，强制退出");
            std::process::exit(1);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn routes(
    auth: account::AuthContext,
    agent_hub: agent::AgentHub,
    ips: http::ClientIps,
    geo: geo::GeoService,
    snapshot_store: snapshot::SnapshotStore,
    node_upgrade: node_upgrade::NodeUpgradeService,
    node_removal: node_removal::NodeRemovalService,
    connection_migration: connection_settings::ConnectionMigrationService,
    monitoring_events: pikalot_core::monitoring::MonitoringEvents,
    probe_cleanup: probe_scheduler::ProbeCleanup,
) -> Router {
    let nat_proxy = nat_proxy::NatProxy::new(auth.clone(), agent_hub.clone());
    let mut router = http::routes();
    for mount in [
        account::mount,
        oauth::mount,
        api_tokens::mount,
        notification_api::mount,
        nat::mount,
        task_api::mount,
        mcp::mount,
        alert_api::mount,
        ddns::mount,
        agent::mount,
        relay::mount,
        realtime::mount,
        resource_history::mount,
        server_management::mount,
        node_config::mount,
        node_upgrade::mount,
        node_removal::mount,
        connection_settings::mount,
        system_settings::mount,
        master_update::mount,
        theme::mount,
        monitoring::mount,
        extensions::mount,
        ext_traffic::mount,
        ext_netcard::mount,
        data::mount,
        presence::mount,
        waf_management::mount,
    ] {
        router = mount(router);
    }
    http::finish(
        router
            .layer(axum::Extension(monitoring_events))
            .layer(axum::Extension(probe_cleanup))
            .layer(axum::Extension(agent_hub))
            .layer(axum::Extension(geo))
            .layer(axum::Extension(snapshot_store.presence().clone()))
            .layer(axum::Extension(snapshot_store))
            .layer(axum::Extension(node_upgrade))
            .layer(axum::Extension(node_removal))
            .layer(axum::Extension(connection_migration)),
        ips,
    )
    .layer(axum::Extension(auth))
    .layer(axum::Extension(nat_proxy))
}

pub type ShutdownHook =
    Box<dyn for<'db> Fn(&'db Database) -> Pin<Box<dyn Future<Output = Result<()>> + 'db>>>;

#[derive(Default)]
pub struct ShutdownHooks(Vec<ShutdownHook>);

impl ShutdownHooks {
    pub fn add(&mut self, hook: ShutdownHook) {
        self.0.push(hook);
    }

    async fn flush(&mut self, database: &Database) -> Result<()> {
        let mut result = Ok(());
        for hook in &self.0 {
            result = result.and(hook(database).await);
        }
        result
    }
}

struct ShutdownSignal {
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
    #[cfg(windows)]
    interrupt: tokio::signal::windows::CtrlC,
}

impl ShutdownSignal {
    fn new() -> io::Result<Self> {
        #[cfg(unix)]
        use tokio::signal::unix::{signal, SignalKind};
        Ok(Self {
            #[cfg(unix)]
            terminate: signal(SignalKind::terminate())?,
            #[cfg(unix)]
            interrupt: signal(SignalKind::interrupt())?,
            #[cfg(windows)]
            interrupt: tokio::signal::windows::ctrl_c()?,
        })
    }

    async fn recv(mut self) -> io::Result<()> {
        #[cfg(unix)]
        let signal = tokio::select! {
            signal = self.terminate.recv() => signal,
            signal = self.interrupt.recv() => signal,
        };
        #[cfg(windows)]
        let signal = self.interrupt.recv().await;
        signal.ok_or_else(|| io::Error::other("停机信号通道关闭"))
    }
}

#[cfg(test)]
mod logging_tests {
    #[test]
    fn websocket_payloads_are_excluded_from_trace_logs() {
        use futures_util::{SinkExt, StreamExt};
        use std::io::Cursor;
        use tokio_tungstenite::tungstenite::{
            protocol::{
                frame::{
                    coding::{Data, OpCode},
                    Frame,
                },
                Role,
            },
            Message, WebSocket,
        };
        use tokio_tungstenite::WebSocketStream;

        const CHILD: &str = "PIKALOT_WEBSOCKET_LOG_TEST_CHILD";
        const PAYLOAD: &str = "relay-test-bridged-payload-marker";
        const SOCKET_PAYLOAD: &str = "relay-test-private-frame-marker";
        const CONTROL: &str = "relay-test-normal-trace-marker";

        // 全局日志桥只在单独的测试进程安装。
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "service::logging_tests::websocket_payloads_are_excluded_from_trace_logs",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let log = String::from_utf8_lossy(&output.stderr);
            assert!(log.contains(CONTROL), "未捕获普通 trace 日志");
            let received = log.lines().find(|line| {
                line.contains("tungstenite::protocol: Received message") && line.contains(PAYLOAD)
            });
            assert!(
                !log.contains(PAYLOAD),
                "stderr 含 PAYLOAD 载荷标记，协议日志为 {received:?}"
            );
            assert!(
                !log.contains(SOCKET_PAYLOAD),
                "stderr 含 WebSocket 转发帧载荷"
            );
            assert!(
                !log.contains("tokio_tungstenite::"),
                "真实帧收发产生了 tokio-tungstenite 桥接日志"
            );
            return;
        }

        super::init_logging(tracing::Level::TRACE).unwrap();
        tracing::trace!(CONTROL);

        // 同步读取直接触发 tungstenite::protocol 中的 log::trace!。
        let mut bytes = Vec::new();
        Frame::message(PAYLOAD.as_bytes(), OpCode::Data(Data::Text), true)
            .format(&mut bytes)
            .unwrap();
        let mut socket = WebSocket::from_raw_socket(Cursor::new(bytes), Role::Client, None);
        assert_eq!(socket.read().unwrap(), Message::Text(PAYLOAD.into()));

        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (sender, receiver) = tokio::io::duplex(4096);
                let mut sender = WebSocketStream::from_raw_socket(sender, Role::Client, None).await;
                let mut receiver =
                    WebSocketStream::from_raw_socket(receiver, Role::Server, None).await;
                sender
                    .send(Message::Text(SOCKET_PAYLOAD.into()))
                    .await
                    .unwrap();
                assert_eq!(
                    receiver.next().await.unwrap().unwrap(),
                    Message::Text(SOCKET_PAYLOAD.into())
                );
            });
    }
}
