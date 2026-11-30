use std::{sync::Arc, time::Duration};

use pikalot_protocol::envelope::Payload;
use tokio::{
    sync::watch,
    task::{spawn_blocking, JoinHandle},
    time::{interval, interval_at, Instant, MissedTickBehavior},
};

use crate::{
    collect::{self, Collector, Options},
    lifecycle::LifecycleManager,
    public_ip, AgentError, Config, ControlHandler, SendError, Session,
};

const HOST_PERIOD: Duration = Duration::from_secs(60);
const TEMPERATURE_PERIOD: Duration = Duration::from_secs(30);

struct Task<T>(JoinHandle<T>);

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
pub struct Agent {
    tasks: Vec<Task<()>>,
    lifecycle: Arc<LifecycleManager>,
    disable_force_update: bool,
    disable_remote_uninstall: bool,
}

impl Agent {
    #[cfg(test)]
    pub(crate) fn with_lifecycle(lifecycle: Arc<LifecycleManager>) -> Self {
        Self {
            tasks: Vec::new(),
            lifecycle,
            disable_force_update: false,
            disable_remote_uninstall: false,
        }
    }
}

impl ControlHandler for Agent {
    fn connected(&mut self, session: &Session, config: &Config) {
        self.disable_force_update = config.disable_force_update;
        self.disable_remote_uninstall = config.disable_remote_uninstall;

        let pending_session = session.clone();
        let lifecycle = Arc::clone(&self.lifecycle);
        self.tasks.push(Task(tokio::spawn(async move {
            lifecycle.report_pending_result(pending_session).await;
        })));

        if !session.business_enabled() {
            return;
        }
        let options = Options::from(config);
        let metrics_period = Duration::from_secs(config.report_interval_secs.into());
        let ip_period = Duration::from_secs(config.ip_report_period_secs.into());
        let ipv6_region = config.use_ipv6_country_code;
        let (temperature_writer, temperature_reader) = watch::channel(None);
        if config.temperature {
            self.tasks.push(Task(tokio::spawn(async move {
                log_report_error("温度刷新", refresh_temperature(temperature_writer).await);
            })));
        }
        let metrics_session = session.clone();
        self.tasks.push(Task(tokio::spawn(async move {
            log_report_error(
                "主机与指标上报",
                report_metrics(metrics_session, options, metrics_period, temperature_reader).await,
            );
        })));
        let ip_session = session.clone();
        self.tasks.push(Task(tokio::spawn(async move {
            log_report_error(
                "公网地址上报",
                public_ip::report(ip_session, ip_period, ipv6_region).await,
            );
        })));
    }

    fn disconnected(&mut self) {
        self.tasks.clear();
    }

    fn message(&mut self, session: &Session, payload: Payload) -> bool {
        match payload {
            Payload::UpdateAgent(request) => {
                self.lifecycle
                    .handle_update(session.clone(), self.disable_force_update, request);
                true
            }
            Payload::Uninstall(request) => {
                self.lifecycle.handle_uninstall(
                    session.clone(),
                    self.disable_remote_uninstall,
                    request,
                );
                true
            }
            _ => false,
        }
    }
}

fn log_report_error(task: &str, result: Result<(), AgentError>) {
    if let Err(error) = result {
        if !matches!(
            error.downcast_ref::<SendError>(),
            Some(SendError::Disconnected)
        ) {
            tracing::warn!(task, %error, "节点上报任务结束");
        }
    }
}

async fn refresh_temperature(writer: watch::Sender<Option<f64>>) -> Result<(), AgentError> {
    let mut ticks = interval(TEMPERATURE_PERIOD);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        let sample = blocking(collect::temperature).await?;
        writer.send_replace(sample);
    }
}

async fn report_metrics(
    session: Session,
    options: Options,
    period: Duration,
    temperature: watch::Receiver<Option<f64>>,
) -> Result<(), AgentError> {
    let (mut collector, mut previous_host, baseline) = blocking(move || {
        let mut collector = Collector::new(options)?;
        let baseline = Instant::now();
        let host = collector.host_info();
        Ok::<_, AgentError>((collector, host, baseline))
    })
    .await??;
    session
        .send(Payload::HostInfo(previous_host.clone()))
        .await?;

    let mut hosts = interval_at(baseline + HOST_PERIOD, HOST_PERIOD);
    hosts.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut metrics = interval_at(baseline + period, period);
    metrics.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = hosts.tick() => {
                let (next, host) = blocking(move || {
                    let host = collector.host_info();
                    (collector, host)
                }).await?;
                collector = next;
                if host != previous_host {
                    session.send(Payload::HostInfo(host.clone())).await?;
                    previous_host = host;
                }
            }
            _ = metrics.tick() => {
                let temperature = *temperature.borrow();
                let (next, message) = blocking(move || {
                    let message = collector.metrics(temperature);
                    (collector, message)
                }).await?;
                collector = next;
                if let Some(message) = message {
                    session.send(Payload::Metrics(message)).await?;
                }
            }
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AgentError> {
    let mut task = Task(spawn_blocking(work));
    Ok((&mut task.0).await?)
}
