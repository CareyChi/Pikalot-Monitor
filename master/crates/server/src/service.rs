pub mod account;
pub mod agent;
pub mod http;
pub mod listeners;
mod maintenance;

mod connection_settings;
mod data;
mod geo;
mod history_cache;
mod node_removal;
mod node_upgrade;
mod rate_limit;
mod realtime;
mod server_management;
mod snapshot;
mod system_settings;
mod traffic;

use crate::Config;
use axum::Router;
use listeners::Listeners;
use pikalot_core::storage::{migrations, Database, Result};
use std::{future::Future, io, path::PathBuf, pin::Pin, sync::Arc, time::Duration};
use tokio::time::{timeout_at, Instant};
use tokio_util::sync::CancellationToken;

const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);

#[tokio::main]
pub(crate) async fn run(config: Config, path: PathBuf) -> Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(config.log_level.parse::<tracing::Level>()?)
        .with_ansi(false)
        .with_writer(io::stderr)
        .try_init()?;

    let shutdown = ShutdownSignal::new()?;
    match path.metadata() {
        Ok(_) => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err("数据库不存在，请先运行 init".into());
        }
        Err(error) => return Err(error.into()),
    }
    let database = Arc::new(Database::open(path)?);
    let auth = account::AuthContext::new(database.clone());
    let login_tasks = auth.login_tasks();
    let agent_hub = agent::AgentHub::new(database.clone());
    let startup_ms = agent_hub.now_ms();
    let listeners = Listeners::new();
    let mut maintenance_stop = None;
    let mut agent_flush_stop = None;
    let mut geo_stop = None;
    let mut snapshot_stop = None;
    let mut node_upgrade_stop = None;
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
        database.migrate(vec![migrations::core()]).await?;
        agent_hub.load_from_db().await?;
        let traffic_recorder =
            Arc::new(traffic::TrafficRecorder::load_from_db(&database, startup_ms).await?);
        agent_hub.register_metrics_sink(traffic_recorder);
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
        let stop = CancellationToken::new();
        let (geo, worker) = geo::GeoService::start(database.clone(), stop.clone());
        geo_stop = Some((stop, worker));
        agent_hub.register_geo(geo.clone());
        let snapshot_store = snapshot::SnapshotStore::new(
            database.clone(),
            agent_hub.clone(),
            config.live_interval_secs,
        );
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
        let router = routes(
            auth.clone(),
            agent_hub.clone(),
            http::ClientIps::new(config.trusted_proxies, web_ip, agent_ip),
            geo,
            snapshot_store.clone(),
            node_upgrade.clone(),
            node_removal,
            connection_migration,
        );
        listeners.set_router(router);
        listeners.open_port(port)?;
        tracing::info!(port, "面板开始监听");
        for old_port in old_ports {
            listeners.open_port(old_port)?;
            tracing::info!(port = old_port, "保留旧端口开始监听");
        }
        let stop = CancellationToken::new();
        let worker = tokio::spawn(maintenance::run(database.clone(), stop.clone()));
        maintenance_stop = Some((stop, worker));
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

    auth.stop_login_admission();
    let deadline = Instant::now() + SHUTDOWN_LIMIT;
    let cleanup = async {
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
        let listeners_result = listeners.shutdown().await;
        login_tasks.wait().await;
        agent_hub.shutdown().await;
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
        let hooks_result = hooks.flush(&database).await;
        drop(hooks);
        drop(listeners);
        drop(agent_hub);
        let database = Arc::into_inner(database).ok_or("数据库仍被后台任务持有")?;
        let close_result = database.close().await;
        listeners_result
            .and(upgrade_result)
            .and(snapshot_result)
            .and(geo_result)
            .and(flush_result)
            .and(maintenance_result)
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
) -> Router {
    let mut router = http::routes();
    for mount in [
        account::mount,
        agent::mount,
        realtime::mount,
        server_management::mount,
        node_upgrade::mount,
        node_removal::mount,
        connection_settings::mount,
        system_settings::mount,
        data::mount,
    ] {
        router = mount(router);
    }
    http::finish(
        router
            .layer(axum::Extension(agent_hub))
            .layer(axum::Extension(geo))
            .layer(axum::Extension(snapshot_store))
            .layer(axum::Extension(node_upgrade))
            .layer(axum::Extension(node_removal))
            .layer(axum::Extension(connection_migration)),
        ips,
    )
    .layer(axum::Extension(auth))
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
