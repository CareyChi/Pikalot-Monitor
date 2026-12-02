use super::{
    agent::{AgentHub, FlushReason, MetricsSample, MetricsSink, NodeLiveState},
    notify::{Message, MessageBody, NodeContext, Notifier},
    task_runner::TaskRunner,
    traffic::TrafficRecorder,
};
use pikalot_core::{
    alert::{self, AlertChanges, AlertEvent, Condition},
    node::StoredHostInfo,
    storage::{Database, Result, Transaction},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};
use tokio_util::sync::CancellationToken;

struct Samples {
    rows: VecDeque<Box<[u64]>>,
    limit: usize,
}

impl Samples {
    fn new(conditions: &[Condition]) -> Self {
        Self {
            rows: VecDeque::new(),
            limit: conditions
                .iter()
                .map(|condition| condition.duration as usize)
                .max()
                .unwrap_or(1),
        }
    }

    fn push(&mut self, failures: &[bool]) {
        let mut words = vec![0_u64; failures.len().div_ceil(64)];
        for (index, failed) in failures.iter().enumerate() {
            if *failed {
                words[index / 64] |= 1 << (index % 64);
            }
        }
        if self.rows.len() == self.limit {
            self.rows.pop_front();
        }
        self.rows.push_back(words.into_boxed_slice());
    }

    fn ready(&self, conditions: &[Condition]) -> bool {
        conditions
            .iter()
            .all(|condition| condition.is_cycle() || self.rows.len() >= condition.duration as usize)
    }

    fn abnormal(&self, conditions: &[Condition]) -> bool {
        conditions.iter().enumerate().all(|(index, condition)| {
            let failed = |row: &[u64]| row[index / 64] & (1 << (index % 64)) != 0;
            if condition.is_cycle() {
                return self.rows.back().is_some_and(|row| failed(row));
            }
            let duration = condition.duration as usize;
            if self.rows.len() < duration {
                return false;
            }
            let failures = self
                .rows
                .iter()
                .rev()
                .take(duration)
                .filter(|row| failed(row))
                .count();
            if condition.kind == "offline" {
                failures == duration
            } else {
                failures as u64 * 10 > u64::from(condition.duration) * 7
            }
        })
    }
}

#[derive(Default)]
struct Memory(Mutex<BTreeMap<(i64, i64), Samples>>);

impl MetricsSink for Memory {
    fn on_metrics(&self, _sample: &MetricsSample) {}
    fn flush_in_tx(
        &self,
        _transaction: &Transaction<'_>,
        _now: i64,
        _reason: FlushReason,
    ) -> Result<()> {
        Ok(())
    }
    fn on_flush_committed(&self, _now: i64, _reason: FlushReason) {}
    fn on_node_removed(&self, node_id: i64) {
        self.0.lock().unwrap().retain(|&(_, id), _| id != node_id);
    }
}

struct Sample {
    context: NodeContext,
    online: bool,
}

fn metric(condition: &Condition, sample: &Sample) -> Option<f64> {
    let metrics = sample.context.metrics.as_ref()?;
    let host = sample.context.host.as_ref();
    let percentage = |used: u64, total: Option<u64>| {
        total
            .filter(|total| *total > 0)
            .map(|total| used as f64 / total as f64 * 100.0)
    };
    match condition.kind.as_str() {
        "cpu" => Some(metrics.cpu),
        "memory" => percentage(metrics.mem_used, host.map(|host| host.mem_total)),
        "swap" => percentage(metrics.swap_used, host.map(|host| host.swap_total)),
        "disk" => percentage(metrics.disk_used, host.map(|host| host.disk_total)),
        "net_in_speed" => Some(metrics.net_down_speed),
        "net_out_speed" => Some(metrics.net_up_speed),
        "net_all_speed" => Some(metrics.net_down_speed + metrics.net_up_speed),
        "transfer_in" => Some(metrics.net_down_total as f64),
        "transfer_out" => Some(metrics.net_up_total as f64),
        "transfer_all" => Some(metrics.net_down_total as f64 + metrics.net_up_total as f64),
        "load1" => metrics.load1,
        "load5" => metrics.load5,
        "load15" => metrics.load15,
        "tcp_conn_count" => metrics.tcp_count.map(|value| value as f64),
        "udp_conn_count" => metrics.udp_count.map(|value| value as f64),
        "process_count" => metrics.process_count.map(|value| value as f64),
        "temperature_max" => metrics.temperature,
        _ => None,
    }
}

fn failed(condition: &Condition, sample: &Sample, cycle: Option<(f64, f64)>) -> bool {
    if !condition.covers(sample.context.id) {
        return false;
    }
    if condition.kind == "offline" {
        return !sample.online;
    }
    if !sample.online {
        return false;
    }
    let value = match condition.kind.as_str() {
        "transfer_in_cycle" => cycle.map(|(rx, _)| rx),
        "transfer_out_cycle" => cycle.map(|(_, tx)| tx),
        "transfer_all_cycle" => cycle.map(|(rx, tx)| rx + tx),
        _ => metric(condition, sample),
    };
    value.is_some_and(|value| condition.outside(value))
}

fn node_samples(
    transaction: &Transaction<'_>,
    states: BTreeMap<i64, NodeLiveState>,
    now: i64,
) -> Result<BTreeMap<i64, Sample>> {
    let mut query =
        transaction.prepare("SELECT id,name,ipv4,ipv6,host_info FROM nodes ORDER BY id")?;
    let mut rows = query.query([])?;
    let mut nodes = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let state = states.get(&id);
        let host: Option<String> = row.get(4)?;
        nodes.insert(
            id,
            Sample {
                context: NodeContext {
                    id,
                    name: row.get(1)?,
                    ipv4: row.get(2)?,
                    ipv6: row.get(3)?,
                    host: host
                        .as_deref()
                        .map(serde_json::from_str::<StoredHostInfo>)
                        .transpose()?,
                    metrics: state.and_then(|state| state.metrics.clone()),
                },
                online: state.is_some_and(|state| state.is_online(now)),
            },
        );
    }
    Ok(nodes)
}

struct Action {
    group_id: Option<i64>,
    message: Message,
    task_ids: Vec<i64>,
    node_id: i64,
}

#[derive(Clone)]
pub(super) struct AlertEngine {
    database: Arc<Database>,
    hub: AgentHub,
    traffic: Arc<TrafficRecorder>,
    notifier: Notifier,
    tasks: TaskRunner,
    changes: AlertChanges,
    memory: Arc<Memory>,
}

impl AlertEngine {
    pub(super) fn start(
        database: Arc<Database>,
        hub: AgentHub,
        traffic: Arc<TrafficRecorder>,
        notifier: Notifier,
        tasks: TaskRunner,
        stop: CancellationToken,
    ) -> (Self, JoinHandle<()>) {
        let memory = Arc::new(Memory::default());
        hub.register_metrics_sink(memory.clone());
        let engine = Self {
            database,
            hub,
            traffic,
            notifier,
            tasks,
            changes: AlertChanges::default(),
            memory,
        };
        let worker = tokio::spawn(engine.clone().run(stop));
        (engine, worker)
    }

    pub(super) fn changes(&self) -> &AlertChanges {
        &self.changes
    }

    async fn collect(&self, now: i64) -> Result<Vec<Action>> {
        let states = self
            .hub
            .snapshot_states()
            .into_iter()
            .map(|state| (state.node_id, state))
            .collect();
        let memory = self.memory.clone();
        let traffic = self.traffic.clone();
        let changes = self.changes.clone();
        self.database
            .write(move |transaction| {
                let rules: BTreeMap<_, _> = alert::enabled(transaction)?
                    .into_iter()
                    .map(|rule| (rule.id, rule))
                    .collect();
                let nodes = node_samples(transaction, states, now)?;
                let invalidated = changes.take();
                let mut windows = memory.0.lock().unwrap();
                windows.retain(|&(rule_id, node_id), _| {
                    !invalidated.contains(&rule_id)
                        && nodes.contains_key(&node_id)
                        && rules
                            .get(&rule_id)
                            .is_some_and(|rule| rule.config.covers(node_id))
                });
                let mut totals = BTreeMap::new();
                let mut actions = Vec::new();
                for rule in rules.values() {
                    for (&node_id, sample) in &nodes {
                        if !rule.config.covers(node_id) {
                            continue;
                        }
                        let mut failures = Vec::with_capacity(rule.config.rules.len());
                        for condition in &rule.config.rules {
                            let cycle = if condition.is_cycle()
                                && sample.online
                                && condition.covers(node_id)
                            {
                                match condition.period_start(now) {
                                    Some(start) => {
                                        if let std::collections::btree_map::Entry::Vacant(entry) =
                                            totals.entry((node_id, start))
                                        {
                                            entry.insert(traffic.cycle_total_in_tx(
                                                transaction,
                                                node_id,
                                                start,
                                                now,
                                            )?);
                                        }
                                        totals.get(&(node_id, start)).copied()
                                    }
                                    None => None,
                                }
                            } else {
                                None
                            };
                            failures.push(failed(condition, sample, cycle));
                        }
                        let samples = windows
                            .entry((rule.id, node_id))
                            .or_insert_with(|| Samples::new(&rule.config.rules));
                        samples.push(&failures);
                        let offline_pass = !sample.online
                            && rule
                                .config
                                .rules
                                .iter()
                                .any(|condition| condition.kind != "offline");
                        let abnormal = !offline_pass && samples.abnormal(&rule.config.rules);
                        let previous = alert::read_state(transaction, rule.id, node_id)?;
                        if previous.abnormal && !offline_pass && !samples.ready(&rule.config.rules)
                        {
                            continue;
                        }
                        let mut state = previous;
                        let event = state.observe(abnormal, &rule.config.trigger_mode, now);
                        if state != previous {
                            alert::save_state(transaction, rule.id, node_id, state)?;
                        }
                        if let Some(event) = event {
                            actions.push(Action {
                                group_id: rule.config.notification_group_id,
                                message: Message {
                                    body: MessageBody::Alert {
                                        node: sample.context.name.clone(),
                                        rule: rule.config.name.clone(),
                                        recovered: event == AlertEvent::Recover,
                                    },
                                    node: Some(sample.context.clone()),
                                },
                                task_ids: match event {
                                    AlertEvent::Enter => rule.config.failure_task_ids.clone(),
                                    AlertEvent::Recover => rule.config.recover_task_ids.clone(),
                                    AlertEvent::Repeat => vec![],
                                },
                                node_id,
                            });
                        }
                    }
                }
                Ok(actions)
            })
            .await
    }

    async fn tick(&self) -> Result<()> {
        for action in self.collect(self.hub.now_ms()).await? {
            self.notifier.enqueue(action.group_id, action.message);
            if !action.task_ids.is_empty() {
                self.tasks.trigger(action.task_ids, action.node_id);
            }
        }
        Ok(())
    }

    async fn run(self, stop: CancellationToken) {
        let mut interval = tokio::time::interval_at(
            Instant::now() + Duration::from_secs(10),
            Duration::from_secs(3),
        );
        interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                _ = interval.tick() => {
                    if self.tick().await.is_err() {
                        tracing::warn!("警报采样或状态写入失败");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
