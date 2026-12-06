use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

use pikalot_protocol::{envelope::Payload, NodeConfig, ProbeStats, ProbeTask};
use tokio::{
    sync::{mpsc, watch},
    task::{spawn_blocking, JoinHandle},
    time::{interval, interval_at, Instant, MissedTickBehavior},
};

use crate::{
    auto_update,
    collect::{self, Collector, Options},
    lifecycle::LifecycleManager,
    probe, public_ip, AgentError, Config, ControlHandler, SendError, Session,
};

const HOST_PERIOD: Duration = Duration::from_secs(60);
const TEMPERATURE_PERIOD: Duration = Duration::from_secs(30);
const PROBE_STATS_PERIOD: Duration = Duration::from_secs(60);
const PROBE_STALE_AFTER: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(crate) struct ProbeIntervals {
    arrivals: HashMap<u64, VecDeque<Instant>>,
}

impl ProbeIntervals {
    pub(crate) fn record(&mut self, service_id: u64, now: Instant, disabled: bool) {
        if disabled {
            return;
        }
        let arrivals = self.arrivals.entry(service_id).or_default();
        if arrivals.len() == 6 {
            arrivals.pop_front();
        }
        arrivals.push_back(now);
    }

    pub(crate) fn snapshot(&mut self, now: Instant, disabled: bool) -> ProbeStats {
        self.arrivals.retain(|_, arrivals| {
            now.duration_since(*arrivals.back().unwrap()) <= PROBE_STALE_AFTER
        });
        let mut min: Option<f64> = None;
        let mut max: Option<f64> = None;
        if !disabled {
            for arrivals in self
                .arrivals
                .values()
                .filter(|arrivals| arrivals.len() >= 2)
            {
                let elapsed = arrivals
                    .back()
                    .unwrap()
                    .duration_since(*arrivals.front().unwrap());
                let average = elapsed.as_secs_f64() * 1000.0 / (arrivals.len() - 1) as f64;
                min = Some(min.map_or(average, |value| value.min(average)));
                max = Some(max.map_or(average, |value| value.max(average)));
            }
        }
        ProbeStats {
            min_interval_ms: min.map(|value| value.round() as u32),
            max_interval_ms: max.map(|value| value.round() as u32),
        }
    }
}

struct Task<T>(JoinHandle<T>);

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct AutoUpdate {
    sessions: watch::Sender<Option<Session>>,
    _task: Task<()>,
}

#[derive(Default)]
pub struct Agent {
    tasks: Vec<Task<()>>,
    auto_update: Option<AutoUpdate>,
    lifecycle: Arc<LifecycleManager>,
    probes: Option<mpsc::UnboundedSender<ProbeTask>>,
    probe_intervals: Option<Arc<Mutex<ProbeIntervals>>>,
}

impl Agent {
    #[cfg(test)]
    pub(crate) fn with_lifecycle(lifecycle: Arc<LifecycleManager>) -> Self {
        Self {
            lifecycle,
            ..Self::default()
        }
    }
}

impl ControlHandler for Agent {
    fn connected(&mut self, session: &Session, config: &Config) {
        let pending_session = session.clone();
        let lifecycle = Arc::clone(&self.lifecycle);
        self.tasks.push(Task(tokio::spawn(async move {
            lifecycle.report_pending_result(pending_session).await;
        })));

        let updater = self.auto_update.get_or_insert_with(|| {
            let (sessions, receiver) = watch::channel(None);
            let task = tokio::spawn(auto_update::run(
                receiver,
                self.lifecycle.clone(),
                config.auto_update_period_mins,
            ));
            AutoUpdate {
                sessions,
                _task: Task(task),
            }
        });
        updater.sessions.send_replace(Some(session.clone()));
        let (sender, receiver) = mpsc::unbounded_channel();
        self.probes = Some(sender);
        let probe_session = session.clone();
        self.tasks.push(Task(tokio::spawn(async move {
            probe::report(probe_session, receiver).await;
        })));
        let intervals = Arc::clone(&session.probe_intervals);
        self.probe_intervals = Some(Arc::clone(&intervals));
        let stats_session = session.clone();
        let first_stats = Instant::now() + PROBE_STATS_PERIOD;
        self.tasks.push(Task(tokio::spawn(async move {
            log_report_error(
                "监测间隔上报",
                report_probe_stats(stats_session, intervals, first_stats).await,
            );
        })));

        let ipv6_region = config.use_ipv6_country_code;
        let (temperature_writer, temperature_reader) = watch::channel(None);
        let temperature_config = session.subscribe_config();
        self.tasks.push(Task(tokio::spawn(async move {
            log_report_error(
                "温度刷新",
                refresh_temperature(temperature_writer, temperature_config).await,
            );
        })));
        let metrics_session = session.clone();
        self.tasks.push(Task(tokio::spawn(async move {
            log_report_error(
                "主机与指标上报",
                report_metrics(metrics_session, temperature_reader).await,
            );
        })));
        let ip_session = session.clone();
        self.tasks.push(Task(tokio::spawn(async move {
            log_report_error(
                "公网地址上报",
                public_ip::report(ip_session, ipv6_region).await,
            );
        })));
    }

    fn disconnected(&mut self) {
        if let Some(updater) = &self.auto_update {
            updater.sessions.send_replace(None);
        }
        self.tasks.clear();
        self.probes = None;
        self.probe_intervals = None;
    }

    fn message(&mut self, session: &Session, payload: Payload) -> bool {
        match payload {
            Payload::ProbeTask(request) => {
                if let Some(probes) = &self.probes {
                    self.probe_intervals
                        .as_ref()
                        .expect("监测统计与队列同时存活")
                        .lock()
                        .unwrap()
                        .record(
                            request.service_id,
                            Instant::now(),
                            session.node_config().disable_probe,
                        );
                    probes.send(request).expect("监测队列与控制连接同时存活");
                    true
                } else {
                    false
                }
            }
            Payload::UpdateAgent(request) => {
                self.lifecycle.handle_update(
                    session.clone(),
                    session.node_config().disable_force_update,
                    request,
                );
                true
            }
            Payload::Uninstall(request) => {
                self.lifecycle.handle_uninstall(
                    session.clone(),
                    session.node_config().disable_remote_uninstall,
                    request,
                );
                true
            }
            _ => false,
        }
    }
}

async fn report_probe_stats(
    session: Session,
    intervals: Arc<Mutex<ProbeIntervals>>,
    first_tick: Instant,
) -> Result<(), AgentError> {
    let mut ticks = interval_at(first_tick, PROBE_STATS_PERIOD);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        let stats = intervals
            .lock()
            .unwrap()
            .snapshot(Instant::now(), session.node_config().disable_probe);
        session.send(Payload::ProbeStats(stats)).await?;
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

async fn refresh_temperature(
    writer: watch::Sender<Option<f64>>,
    mut settings: watch::Receiver<NodeConfig>,
) -> Result<(), AgentError> {
    let mut enabled = settings.borrow_and_update().temperature;
    let mut ticks = interval(TEMPERATURE_PERIOD);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            changed = async {
                Ok::<_, watch::error::RecvError>(
                    settings.wait_for(|config| config.temperature != enabled).await?.temperature
                )
            } => {
                enabled = changed?;
                if enabled {
                    ticks.reset_immediately();
                } else {
                    writer.send_replace(None);
                }
            }
            _ = ticks.tick(), if enabled => {
                let sample = blocking(collect::temperature).await?;
                writer.send_replace(sample);
            }
        }
    }
}

pub(super) async fn report_metrics(
    session: Session,
    temperature: watch::Receiver<Option<f64>>,
) -> Result<(), AgentError> {
    let mut settings = session.subscribe_config();
    let config = settings.borrow_and_update().clone();
    let options = Options::from(&config);
    let mut period = Duration::from_secs(config.report_interval_secs.into());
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
    let mut last_sample = baseline;
    let mut metrics = interval_at(baseline + period, period);
    metrics.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            changed = settings.changed() => {
                changed?;
                let config = settings.borrow_and_update().clone();
                let next_period = Duration::from_secs(config.report_interval_secs.into());
                if next_period != period {
                    period = next_period;
                    metrics = interval_at(last_sample + period, period);
                    metrics.set_missed_tick_behavior(MissedTickBehavior::Delay);
                }
                let (next, host) = blocking(move || {
                    let disks_changed = collector.update_options(Options::from(&config));
                    let host = disks_changed.then(|| collector.host_info());
                    (collector, host)
                }).await?;
                collector = next;
                if let Some(host) = host.filter(|host| *host != previous_host) {
                    session.send(Payload::HostInfo(host.clone())).await?;
                    previous_host = host;
                }
                // 后续采样先处理在阻塞采集期间到达的更新。
                continue;
            }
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
                last_sample = Instant::now();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_intervals(stats: ProbeStats, min: Option<u32>, max: Option<u32>) {
        assert_eq!(stats.min_interval_ms, min);
        assert_eq!(stats.max_interval_ms, max);
    }

    #[test]
    fn probe_intervals_report_minimum_and_maximum() {
        let start = Instant::now();
        let mut intervals = ProbeIntervals::default();
        for seconds in [0, 6, 12] {
            intervals.record(1, start + Duration::from_secs(seconds), false);
        }
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(12), false),
            Some(6000),
            Some(6000),
        );
        intervals.record(2, start, false);
        intervals.record(2, start + Duration::from_secs(10), false);
        intervals.record(3, start + Duration::from_secs(12), false);
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(12), false),
            Some(6000),
            Some(10000),
        );
    }

    #[test]
    fn probe_intervals_ignore_single_and_stale_arrivals() {
        let start = Instant::now();
        let mut intervals = ProbeIntervals::default();
        intervals.record(1, start, false);
        assert_intervals(intervals.snapshot(start, false), None, None);
        intervals.record(2, start, false);
        intervals.record(2, start + Duration::from_secs(6), false);
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(306), false),
            Some(6000),
            Some(6000),
        );
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(307), false),
            None,
            None,
        );
    }

    #[test]
    fn disabled_probe_does_not_record_or_report_intervals() {
        let start = Instant::now();
        let mut intervals = ProbeIntervals::default();
        intervals.record(1, start, true);
        intervals.record(1, start + Duration::from_secs(6), false);
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(6), false),
            None,
            None,
        );
        intervals.record(1, start + Duration::from_secs(12), false);
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(12), true),
            None,
            None,
        );
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(12), false),
            Some(6000),
            Some(6000),
        );
    }

    #[test]
    fn probe_intervals_keep_only_five_latest_and_round() {
        let start = Instant::now();
        let mut intervals = ProbeIntervals::default();
        for millis in [0, 6000, 8000, 10000, 12000, 14000] {
            intervals.record(1, start + Duration::from_millis(millis), false);
        }
        assert_intervals(
            intervals.snapshot(start + Duration::from_secs(14), false),
            Some(2800),
            Some(2800),
        );
        intervals.record(1, start + Duration::from_millis(16003), false);
        assert_intervals(
            intervals.snapshot(start + Duration::from_millis(16003), false),
            Some(2001),
            Some(2001),
        );
    }
}
