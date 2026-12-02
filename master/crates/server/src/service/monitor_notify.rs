use super::{
    notify::{LatencyDirection, Message, MessageBody, MonitorState, NodeContext, Notifier},
    task_runner::TaskRunner,
};
use pikalot_core::{
    alert::Silence,
    monitoring::{MonitoringService, ServiceConfig},
    storage::Result,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const RECENT_RESULTS: usize = 30;
const EXPIRY_WINDOW_MS: i64 = 7 * 86_400_000;

#[derive(Clone)]
pub(super) struct ObservedCertificate {
    pub not_after: i64,
    pub issuer: String,
    pub verified: bool,
}

pub(super) struct Observation {
    pub node_id: i64,
    pub at: i64,
    pub success: bool,
    pub error: Option<String>,
    pub latency_ms: Option<f64>,
    pub certificate: Option<ObservedCertificate>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Availability {
    #[default]
    Healthy,
    Low,
    Failed,
}

impl Availability {
    fn from_results(results: &VecDeque<(i64, bool)>) -> Self {
        let count = results.len();
        let successes = results.iter().filter(|(_, success)| *success).count();
        if count == 0 || successes * 100 > count * 95 {
            Self::Healthy
        } else if successes * 100 > count * 80 {
            Self::Low
        } else {
            Self::Failed
        }
    }

    fn message(self) -> MonitorState {
        match self {
            Self::Healthy => MonitorState::Healthy,
            Self::Low => MonitorState::LowAvailability,
            Self::Failed => MonitorState::Failed,
        }
    }
}

#[derive(Default)]
struct NodeMemory {
    certificate: Option<ObservedCertificate>,
    latency_high: Silence,
    latency_low: Silence,
    expiry: Silence,
    change: Silence,
}

struct ServiceMemory {
    kind: String,
    target: String,
    results: VecDeque<(i64, bool)>,
    status: Availability,
    nodes: BTreeMap<i64, NodeMemory>,
}

impl ServiceMemory {
    fn new(config: &ServiceConfig) -> Self {
        Self {
            kind: config.kind.clone(),
            target: config.target.clone(),
            results: VecDeque::with_capacity(RECENT_RESULTS),
            status: Availability::Healthy,
            nodes: BTreeMap::new(),
        }
    }

    fn matches(&self, config: &ServiceConfig) -> bool {
        self.kind == config.kind && self.target == config.target
    }

    fn retain_nodes(&mut self, allowed: impl Fn(i64) -> bool) {
        self.results.retain(|&(node_id, _)| allowed(node_id));
        self.nodes.retain(|&node_id, _| allowed(node_id));
        self.status = Availability::from_results(&self.results);
    }
}

#[derive(Default)]
struct Effects {
    messages: Vec<MessageBody>,
    task_ids: Vec<i64>,
}

#[derive(Default)]
struct Memory {
    services: BTreeMap<i64, ServiceMemory>,
}

impl Memory {
    fn observe(
        &mut self,
        service_id: i64,
        config: &ServiceConfig,
        context: &NodeContext,
        observation: Observation,
    ) -> Effects {
        let state = self
            .services
            .entry(service_id)
            .or_insert_with(|| ServiceMemory::new(config));
        if !state.matches(config) {
            *state = ServiceMemory::new(config);
        }
        if state.results.len() == RECENT_RESULTS {
            state.results.pop_front();
        }
        state
            .results
            .push_back((observation.node_id, observation.success));
        let status = Availability::from_results(&state.results);
        let mut effects = Effects::default();
        if status != state.status {
            if config.notify_failure {
                let successes = state.results.iter().filter(|(_, success)| *success).count();
                effects.messages.push(MessageBody::Monitor {
                    service: config.name.clone(),
                    node: context.name.clone(),
                    state: status.message(),
                    availability: successes as f64 / state.results.len() as f64 * 100.0,
                    error: observation.error,
                });
            }
            if config.enable_trigger_tasks {
                if state.status == Availability::Healthy {
                    effects.task_ids = config.failure_task_ids.clone();
                } else if status == Availability::Healthy {
                    effects.task_ids = config.recover_task_ids.clone();
                }
            }
            state.status = status;
        }
        let node = state.nodes.entry(observation.node_id).or_default();
        if let Some(value) = observation.latency_ms {
            let high = config.max_latency_ms != 0 && value > config.max_latency_ms as f64;
            let low = config.min_latency_ms != 0 && value < config.min_latency_ms as f64;
            if !high && !low {
                node.latency_high = Silence::default();
                node.latency_low = Silence::default();
            }
            if config.notify_latency {
                for (abnormal, silence, threshold, direction) in [
                    (
                        high,
                        &mut node.latency_high,
                        config.max_latency_ms,
                        LatencyDirection::AboveMaximum,
                    ),
                    (
                        low,
                        &mut node.latency_low,
                        config.min_latency_ms,
                        LatencyDirection::BelowMinimum,
                    ),
                ] {
                    if abnormal && silence.allow(observation.at) {
                        effects.messages.push(MessageBody::Latency {
                            service: config.name.clone(),
                            node: context.name.clone(),
                            value,
                            threshold: threshold as f64,
                            direction,
                        });
                    }
                }
            }
        }
        if let Some(certificate) = observation.certificate {
            let expires = certificate.not_after.saturating_sub(observation.at) <= EXPIRY_WINDOW_MS;
            if !expires {
                node.expiry = Silence::default();
            } else if config.notify_failure && node.expiry.allow(observation.at) {
                effects.messages.push(MessageBody::CertificateExpiry {
                    service: config.name.clone(),
                    node: context.name.clone(),
                    not_after: certificate.not_after / 1000,
                });
            }
            if certificate.verified {
                if let Some(previous) = node.certificate.replace(certificate.clone()) {
                    if previous.issuer != certificate.issuer
                        && previous.not_after != certificate.not_after
                        && config.notify_failure
                        && node.change.allow(observation.at)
                    {
                        effects.messages.push(MessageBody::CertificateChange {
                            service: config.name.clone(),
                            node: context.name.clone(),
                            old_issuer: previous.issuer,
                            issuer: certificate.issuer,
                            old_not_after: previous.not_after / 1000,
                            not_after: certificate.not_after / 1000,
                        });
                    }
                }
            }
        }
        effects
    }

    fn reconcile(&mut self, configs: &BTreeMap<i64, &ServiceConfig>, node_ids: &BTreeSet<i64>) {
        self.services.retain(|id, state| {
            let Some(config) = configs.get(id).filter(|config| state.matches(config)) else {
                return false;
            };
            state.retain_nodes(|node_id| node_ids.contains(&node_id) && config.covers(node_id));
            true
        });
    }

    fn remove_node(&mut self, node_id: i64) {
        for service in self.services.values_mut() {
            service.retain_nodes(|id| id != node_id);
        }
    }
}

pub(super) struct MonitorNotify {
    memory: Memory,
    notifier: Notifier,
    tasks: TaskRunner,
}

impl MonitorNotify {
    pub(super) fn new(notifier: Notifier, tasks: TaskRunner) -> Self {
        Self {
            memory: Memory::default(),
            notifier,
            tasks,
        }
    }

    pub(super) fn reconcile(&mut self, services: &[MonitoringService], node_ids: &BTreeSet<i64>) {
        let configs = services
            .iter()
            .map(|service| (service.id, &service.config))
            .collect();
        self.memory.reconcile(&configs, node_ids);
    }

    pub(super) fn remove_services(&mut self, ids: &BTreeSet<i64>) {
        self.memory.services.retain(|id, _| !ids.contains(id));
    }

    pub(super) fn remove_node(&mut self, node_id: i64) {
        self.memory.remove_node(node_id);
    }

    pub(super) async fn accept(
        &mut self,
        service_id: i64,
        config: ServiceConfig,
        observation: Observation,
    ) -> Result<()> {
        let Some(context) = self.notifier.capture_node(observation.node_id).await? else {
            return Ok(());
        };
        let effects = self
            .memory
            .observe(service_id, &config, &context, observation);
        for body in effects.messages {
            self.notifier.enqueue(
                config.notification_group_id,
                Message {
                    body,
                    node: Some(context.clone()),
                },
            );
        }
        if !effects.task_ids.is_empty() {
            self.tasks.trigger(effects.task_ids, context.id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
