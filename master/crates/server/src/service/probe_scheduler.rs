use super::{
    agent::{AgentHub, CommandError, NodeEvent, ProbeDispatch},
    monitor_notify::{MonitorNotify, Observation, ObservedCertificate},
};
use pikalot_core::{
    monitoring::{
        self, Certificate, MonitoringEvent, MonitoringEvents, ProbeWrite, ScheduledProbe,
    },
    storage::Database,
};
use pikalot_protocol::{ProbeResult, ProbeTask, ProbeType};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::pending,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{broadcast, mpsc, Notify},
    task::JoinHandle,
    time::{sleep, Instant},
};
use tokio_util::sync::CancellationToken;

// 节点 HTTP 探测最长 30 秒，另留出上下行传输时间。
const RESULT_WINDOW: Duration = Duration::from_secs(60);
const RESULT_QUEUE_CAPACITY: usize = 256;
const QUEUE_RETRY_DELAY: Duration = Duration::from_secs(1);

#[derive(Clone, Default)]
pub(super) struct ProbeCleanup(Arc<Notify>);

impl ProbeCleanup {
    pub fn trigger(&self) {
        self.0.notify_one();
    }

    pub fn start(
        &self,
        database: Arc<Database>,
        hub: AgentHub,
        stop: CancellationToken,
    ) -> JoinHandle<()> {
        let notify = self.0.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    () = notify.notified() => {}
                }
                let stopped = stop.clone();
                if let Err(error) = database
                    .cleanup_probes_until(hub.now_ms(), move || stopped.is_cancelled())
                    .await
                {
                    tracing::error!(%error, "删除后的监测记录清理失败");
                }
            }
        })
    }
}

pub(super) struct ReceivedProbe {
    pub node_id: i64,
    pub conn_id: u64,
    pub received_at: i64,
    pub received_instant: Instant,
    pub result: ProbeResult,
}

type ProbeKey = (i64, i64); // 服务 ID、节点 ID

struct NodeProbes {
    conn_id: u64,
    online: bool,
    probes: Vec<ScheduledProbe>,
}

struct ProbeSlot {
    conn_id: u64,
    config: ScheduledProbe,
    phase: (usize, usize),
    due: Duration,
    retrying: bool,
    pending: VecDeque<(u64, Duration)>,
}

struct ProbeHistory {
    kind: String,
    target: String,
    count: u64,
    average: f64,
    failures: u64,
}

impl ProbeHistory {
    fn record(
        &mut self,
        success: bool,
        latency_ms: Option<f64>,
        average_count: u64,
    ) -> (Option<f64>, Option<f64>) {
        self.count += 1;
        self.failures += u64::from(!success);
        if success {
            let latency = latency_ms.expect("成功探测已校验延迟");
            let successes = self.count - self.failures;
            self.average += (latency - self.average) / successes as f64;
        }
        if self.count == average_count {
            let packet_loss = 100.0 * self.failures as f64 / self.count as f64;
            let average = std::mem::take(&mut self.average);
            self.count = 0;
            self.failures = 0;
            (Some(packet_loss), Some(average))
        } else {
            (None, None)
        }
    }
}

struct Scheduler {
    database: Arc<Database>,
    hub: AgentHub,
    avg_ping_count: u64,
    epoch: Instant,
    nodes: BTreeMap<i64, NodeProbes>,
    slots: BTreeMap<ProbeKey, ProbeSlot>,
    history: BTreeMap<ProbeKey, ProbeHistory>,
    last_sent: BTreeMap<ProbeKey, Duration>,
    deadlines: BTreeSet<(Duration, ProbeKey)>,
    notifications: Option<MonitorNotify>,
}

pub(super) fn start(
    database: Arc<Database>,
    hub: AgentHub,
    events: &MonitoringEvents,
    avg_ping_count: u64,
    stop: CancellationToken,
    notifications: Option<MonitorNotify>,
) -> JoinHandle<()> {
    let mut changes = events.subscribe();
    let mut nodes = hub.subscribe_events();
    let (send_results, mut results) = mpsc::channel(RESULT_QUEUE_CAPACITY);
    hub.register_probe_results(send_results, events.clone());
    let mut scheduler = Scheduler {
        database,
        hub,
        avg_ping_count,
        epoch: Instant::now(),
        nodes: BTreeMap::new(),
        slots: BTreeMap::new(),
        history: BTreeMap::new(),
        last_sent: BTreeMap::new(),
        deadlines: BTreeSet::new(),
        notifications,
    };
    tokio::spawn(async move {
        scheduler.refresh_all().await;
        let mut liveness = tokio::time::interval(Duration::from_secs(1));
        liveness.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let next = scheduler.deadlines.first().copied();
            let elapsed = scheduler.epoch.elapsed();
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                change = changes.recv() => match change {
                    Ok(MonitoringEvent::Changed) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        scheduler.refresh_all().await;
                    }
                    Ok(MonitoringEvent::Deleted(ids)) => {
                        let ids: BTreeSet<_> = ids.into_iter().collect();
                        if let Some(notifications) = &mut scheduler.notifications {
                            notifications.remove_services(&ids);
                        }
                        scheduler.history.retain(|(id, _), _| !ids.contains(id));
                        scheduler.last_sent.retain(|(id, _), _| !ids.contains(id));
                        scheduler.refresh_all().await;
                    }
                    Ok(MonitoringEvent::NodeChanged(id)) => scheduler.refresh_node(id).await,
                    Ok(MonitoringEvent::NodeDeleted(id)) => {
                        if let Some(notifications) = &mut scheduler.notifications {
                            notifications.remove_node(id);
                        }
                        scheduler.history.retain(|(_, node), _| *node != id);
                        scheduler.last_sent.retain(|(_, node), _| *node != id);
                        scheduler.disconnect(id);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                node = nodes.recv() => match node {
                    Ok(NodeEvent::Online(event)) => scheduler.refresh_node(event.node_id).await,
                    Ok(NodeEvent::Offline(event)) => {
                        if scheduler.hub.active_connection_info(event.node_id).is_none() {
                            scheduler.disconnect(event.node_id);
                        }
                    }
                    Ok(NodeEvent::PublicIpChanged(_)) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => scheduler.refresh_all().await,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                _ = liveness.tick() => scheduler.refresh_liveness(),
                result = results.recv() => {
                    let Some(result) = result else { break };
                    scheduler.accept(result).await;
                }
                () = wait_for_deadline(next, elapsed) => {
                    if let Some((due, key)) = next.filter(|(due, _)| *due <= scheduler.epoch.elapsed()) {
                        scheduler.dispatch(due, key);
                    }
                }
            }
        }
    })
}

async fn wait_for_deadline(next: Option<(Duration, ProbeKey)>, elapsed: Duration) {
    match next {
        Some((due, _)) if due <= elapsed => {}
        // 分段等待超长间隔，以免平台的 Instant 表示溢出。
        Some((due, _)) => sleep(due.saturating_sub(elapsed).min(Duration::from_secs(86_400))).await,
        None => pending().await,
    }
}

impl Scheduler {
    async fn configured_node(&mut self, node_id: i64, connection: Option<u64>) {
        let supports_large_packet = self
            .hub
            .node_report(node_id)
            .and_then(|report| report.supports_large_packet);
        match monitoring::probes_for_node(&self.database, node_id, supports_large_packet).await {
            Ok(probes) => {
                self.history.retain(|&(service, node), history| {
                    node != node_id
                        || probes
                            .binary_search_by_key(&service, |probe| probe.service_id)
                            .is_ok_and(|i| {
                                history.kind == probes[i].kind && history.target == probes[i].target
                            })
                });
                if let Some(conn_id) = connection {
                    let online = self.hub.probe_connection_online(node_id, conn_id);
                    self.nodes.insert(
                        node_id,
                        NodeProbes {
                            conn_id,
                            online,
                            probes,
                        },
                    );
                }
            }
            Err(error) => {
                tracing::error!(node_id, %error, "读取节点监测配置失败");
            }
        }
    }

    async fn refresh_all(&mut self) {
        let online: BTreeMap<_, _> = self.hub.probe_connections().into_iter().collect();
        let nodes: BTreeSet<_> = online
            .keys()
            .copied()
            .chain(self.history.keys().map(|&(_, node)| node))
            .collect();
        self.nodes.clear();
        for node_id in nodes {
            self.configured_node(node_id, online.get(&node_id).copied())
                .await;
        }
        self.reconcile();
        if let Some(notifications) = &mut self.notifications {
            match monitoring::list(&self.database, None, self.hub.large_packet_support()).await {
                Ok(services) => {
                    let nodes = self
                        .hub
                        .snapshot_states()
                        .into_iter()
                        .map(|state| state.node_id)
                        .collect();
                    notifications.reconcile(&services, &nodes);
                }
                Err(error) => tracing::error!(%error, "读取监测通知配置失败"),
            }
        }
    }

    async fn refresh_node(&mut self, node_id: i64) {
        self.nodes.remove(&node_id);
        let connection = self.hub.active_connection_info(node_id);
        self.configured_node(node_id, connection).await;
        self.reconcile();
    }

    fn disconnect(&mut self, node_id: i64) {
        self.nodes.remove(&node_id);
        self.reconcile();
    }

    fn refresh_liveness(&mut self) {
        // 节点可能在控制连接尚未关闭时超过活跃阈值。只读内存状态。
        let mut changed = false;
        for (&id, node) in &mut self.nodes {
            let online = self.hub.probe_connection_online(id, node.conn_id);
            changed |= node.online != online;
            node.online = online;
        }
        if changed {
            self.reconcile();
        }
    }

    fn reconcile(&mut self) {
        let now = self.epoch.elapsed();
        let mut counts = BTreeMap::new();
        for node in self.nodes.values().filter(|node| node.online) {
            for probe in &node.probes {
                *counts.entry(probe.service_id).or_insert(0) += 1;
            }
        }
        let mut ranks = BTreeMap::new();
        let mut old = std::mem::take(&mut self.slots);
        self.deadlines.clear();
        let mut rebuild = BTreeSet::new();
        for (&node_id, node) in self.nodes.iter().filter(|(_, node)| node.online) {
            for config in &node.probes {
                let key = (config.service_id, node_id);
                let rank = ranks.entry(config.service_id).or_insert(0);
                let phase = (*rank, counts[&config.service_id]);
                *rank += 1;
                let previous = old.remove(&key);
                if previous.as_ref().is_none_or(|slot| {
                    slot.phase != phase
                        || slot.config.interval_secs != config.interval_secs
                        || slot.conn_id != node.conn_id
                }) {
                    rebuild.insert(key.0);
                }
                let mut slot = previous
                    .filter(|slot| slot.conn_id == node.conn_id)
                    .unwrap_or_else(|| ProbeSlot {
                        conn_id: node.conn_id,
                        config: config.clone(),
                        phase,
                        due: now,
                        retrying: false,
                        pending: VecDeque::new(),
                    });
                slot.phase = phase;
                if slot.config != *config {
                    if slot.config.target != config.target
                        || slot.config.kind != config.kind
                        || slot.config.large_packet != config.large_packet
                        || slot.config.packet_size != config.packet_size
                    {
                        slot.pending.clear();
                    }
                    slot.config = config.clone();
                }
                self.slots.insert(key, slot);
            }
        }
        rebuild.extend(old.keys().map(|&(id, _)| id));
        for (&key, slot) in &mut self.slots {
            if rebuild.contains(&key.0) && !slot.retrying {
                let earliest = self.last_sent.get(&key).map_or(now, |&last| {
                    now.max(last + Duration::from_secs(slot.config.interval_secs as u64))
                });
                slot.due = phase_deadline(now, earliest, slot.config.interval_secs, slot.phase);
            }
            self.deadlines.insert((slot.due, key));
        }
    }

    fn dispatch(&mut self, due: Duration, key: ProbeKey) {
        self.deadlines.remove(&(due, key));
        let slot = self.slots.get_mut(&key).unwrap();
        let now = self.epoch.elapsed();
        let interval = Duration::from_secs(slot.config.interval_secs as u64);
        slot.pending.retain(|&(_, expires)| expires >= now);
        let task_id = self.hub.next_request_id();
        let task = ProbeTask {
            task_id,
            service_id: key.0 as u64,
            r#type: match slot.config.kind.as_str() {
                "http" => ProbeType::Http,
                "icmp" => ProbeType::Icmp,
                "tcp" => ProbeType::Tcp,
                _ => unreachable!("数据库约束监测类型"),
            } as i32,
            target: slot.config.target.clone(),
            large_packet: slot.config.large_packet,
            packet_size: slot.config.packet_size.map(|size| size as u32),
        };
        let outcome = self.hub.try_send_probe(key.1, slot.conn_id, task);
        slot.retrying = matches!(outcome, Ok(ProbeDispatch::QueueFull));
        slot.due = now
            + if slot.retrying {
                QUEUE_RETRY_DELAY
            } else {
                interval
            };
        self.deadlines.insert((slot.due, key));
        match outcome {
            Ok(ProbeDispatch::Sent) => {
                self.last_sent.insert(key, now);
                slot.pending.push_back((task_id, now + RESULT_WINDOW));
            }
            Ok(ProbeDispatch::QueueFull) | Err(CommandError::NodeOffline) => {}
            Err(error) => {
                tracing::warn!(node_id = key.1, service_id = key.0, %error, "下发监测任务失败")
            }
        }
    }

    async fn accept(&mut self, received: ReceivedProbe) {
        let ReceivedProbe {
            node_id,
            conn_id,
            received_at,
            received_instant,
            result,
        } = received;
        let Ok(service_id) = i64::try_from(result.service_id) else {
            return;
        };
        let Some(slot) = self.slots.get_mut(&(service_id, node_id)) else {
            return;
        };
        if slot.conn_id != conn_id || self.hub.active_connection_info(node_id) != Some(conn_id) {
            return;
        }
        let Some(index) = slot.pending.iter().position(|&(id, expires)| {
            id == result.task_id && received_instant.duration_since(self.epoch) <= expires
        }) else {
            return;
        };
        let certificate = result.certificate.and_then(|cert| {
            let not_after = i64::try_from(cert.not_after).ok()?;
            (slot.config.kind == "http"
                && slot
                    .config
                    .target
                    .get(..8)
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
                && cert.sha256.len() == 64
                && cert
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
            .then_some((
                Certificate {
                    not_after,
                    issuer: cert.issuer,
                    sha256: cert.sha256,
                },
                cert.verified == Some(true),
            ))
        });
        let observed_certificate =
            certificate
                .as_ref()
                .map(|(certificate, verified)| ObservedCertificate {
                    not_after: certificate.not_after,
                    issuer: certificate.issuer.clone(),
                    verified: *verified,
                });
        let certificate = certificate.map(|(certificate, _)| certificate);
        slot.pending.remove(index);
        let history = self
            .history
            .entry((service_id, node_id))
            .or_insert_with(|| ProbeHistory {
                kind: slot.config.kind.clone(),
                target: slot.config.target.clone(),
                count: 0,
                average: 0.0,
                failures: 0,
            });
        let (packet_loss, latency_ms) =
            history.record(result.success, result.latency_ms, self.avg_ping_count);
        if latency_ms.is_none() && certificate.is_none() && self.notifications.is_none() {
            return;
        }
        let observation = Observation {
            node_id,
            at: received_at,
            success: result.success,
            error: (!result.error.is_empty()).then_some(result.error),
            latency_ms: latency_ms.filter(|_| packet_loss != Some(100.0)),
            certificate: observed_certificate,
        };
        let write = ProbeWrite {
            node_id,
            service_id,
            kind: slot.config.kind.clone(),
            target: slot.config.target.clone(),
            received_at,
            latency_ms,
            packet_loss,
            certificate,
        };
        match monitoring::write_probe_result(&self.database, write).await {
            Ok(Some(config)) => {
                if let Some(notifications) = &mut self.notifications {
                    if let Err(error) = notifications.accept(service_id, config, observation).await
                    {
                        tracing::error!(node_id, service_id, %error, "生成监测通知失败");
                    }
                }
            }
            Ok(None) => {}
            Err(error) => tracing::error!(node_id, service_id, %error, "写入监测结果失败"),
        }
    }
}

fn phase_deadline(
    start: Duration,
    earliest: Duration,
    interval_secs: i64,
    (rank, count): (usize, usize),
) -> Duration {
    let interval = Duration::from_secs(interval_secs as u64);
    let offset = interval.as_nanos() * rank as u128 / count as u128;
    let phase = start
        + Duration::new(
            (offset / 1_000_000_000) as u64,
            (offset % 1_000_000_000) as u32,
        );
    if earliest <= phase {
        return phase;
    }
    let cycles = (earliest - phase).as_nanos().div_ceil(interval.as_nanos());
    phase + Duration::from_secs((cycles * interval_secs as u128) as u64)
}

#[cfg(test)]
mod p5_notify_tests;

#[cfg(test)]
mod tests {
    use super::ProbeHistory;

    fn history() -> ProbeHistory {
        ProbeHistory {
            kind: "icmp".into(),
            target: "example.com".into(),
            count: 0,
            average: 0.0,
            failures: 0,
        }
    }

    #[test]
    fn averages_successes_and_counts_failures_independently() {
        let mut samples = history();
        assert_eq!(samples.record(true, Some(12.0), 2), (None, None));
        assert_eq!(samples.record(false, None, 2), (Some(50.0), Some(12.0)));

        assert_eq!(samples.record(false, None, 3), (None, None));
        assert_eq!(samples.record(true, Some(10.0), 3), (None, None));
        assert_eq!(
            samples.record(true, Some(30.0), 3),
            (Some(100.0 / 3.0), Some(20.0))
        );
        assert_eq!(samples.record(false, None, 2), (None, None));
        assert_eq!(samples.record(false, None, 2), (Some(100.0), Some(0.0)));
    }

    #[test]
    fn reported_zero_latency_is_kept_as_zero() {
        let mut samples = history();
        assert_eq!(samples.record(true, Some(0.0), 2), (None, None));
        assert_eq!(samples.record(true, Some(0.0), 2), (Some(0.0), Some(0.0)));
    }
}
