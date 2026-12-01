use super::agent::{FlushReason, MetricsSample, MetricsSink};
use axum::Router;
use pikalot_core::storage::{Database, Result as StorageResult, Transaction};
use pikalot_ext_api::TrafficSample;
use pikalot_ext_traffic::{TrafficAccumulator, TrafficBatch};
use rusqlite::Result;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

mod api;

struct TrafficState {
    active: Option<TrafficAccumulator>,
    in_flight: Option<TrafficBatch>,
    transition: Option<Transition>,
}

enum Transition {
    Enabling,
    Disabling(Vec<TrafficSample>),
}

pub(super) struct TrafficRecorder {
    state: Mutex<TrafficState>,
    public_cache: Mutex<Option<api::PublicCache>>,
}

impl TrafficRecorder {
    pub(super) async fn load_from_db(database: &Database) -> StorageResult<Self> {
        let active = database
            .read(|conn| {
                let tx = conn.unchecked_transaction()?;
                Ok(if pikalot_ext_traffic::enabled(&tx)? {
                    Some(TrafficAccumulator::load(&tx)?)
                } else {
                    None
                })
            })
            .await?;
        Ok(Self {
            public_cache: Mutex::default(),
            state: Mutex::new(TrafficState {
                active,
                in_flight: None,
                transition: None,
            }),
        })
    }

    /// 由数据库写线程串行执行。取快照的时刻为停用的样本边界。
    pub(super) fn set_enabled_in_tx(
        &self,
        tx: &Transaction<'_>,
        enabled: bool,
    ) -> StorageResult<()> {
        if pikalot_ext_traffic::enabled(tx)? == enabled {
            return Ok(());
        }
        if enabled {
            self.state.lock().unwrap().transition = Some(Transition::Enabling);
        } else {
            let batch = {
                let mut state = self.state.lock().unwrap();
                state.transition = Some(Transition::Disabling(Vec::new()));
                state.active.as_ref().unwrap().snapshot()
            };
            batch.flush_before_disable(tx)?;
        }
        pikalot_ext_traffic::set_enabled(tx, enabled)?;
        Ok(())
    }

    pub(super) fn on_enabled_completed(&self, committed: bool) {
        let mut state = self.state.lock().unwrap();
        match state.transition.take() {
            Some(Transition::Enabling) if committed => {
                state.active = Some(TrafficAccumulator::default());
            }
            Some(Transition::Disabling(_)) if committed => {
                state.active = None;
                state.in_flight = None;
            }
            Some(Transition::Disabling(samples)) => {
                // 停用未生效，按原顺序补记事务期间的样本。
                let active = state.active.as_mut().unwrap();
                for sample in samples {
                    record_sample(active, &sample);
                }
            }
            _ => {}
        }
    }

    fn write_pending_in_tx(&self, tx: &Transaction<'_>) -> StorageResult<Option<TrafficBatch>> {
        let batch = self
            .state
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(TrafficAccumulator::snapshot);
        if let Some(batch) = &batch {
            batch.write_in_tx(tx)?;
        }
        Ok(batch)
    }

    fn commit_pending(&self, batch: TrafficBatch) {
        self.state
            .lock()
            .unwrap()
            .active
            .as_mut()
            .unwrap()
            .commit(batch);
    }
}

fn record_sample(active: &mut TrafficAccumulator, sample: &TrafficSample) {
    if let Err(error) = active.record_sample(sample) {
        tracing::error!(node_id = sample.node_id, %error, "累计扩展流量样本失败");
    }
}

impl MetricsSink for TrafficRecorder {
    fn on_metrics(&self, sample: &MetricsSample) {
        let sample = TrafficSample {
            node_id: sample.node_id,
            received_at_ms: sample.received_at,
            boot_time: sample.metrics.boot_time,
            net_down_total: sample.metrics.net_down_total,
            net_up_total: sample.metrics.net_up_total,
        };
        let mut state = self.state.lock().unwrap();
        if let Some(Transition::Disabling(samples)) = &mut state.transition {
            samples.push(sample);
        } else if let Some(active) = &mut state.active {
            record_sample(active, &sample);
        }
    }

    fn flush_in_tx(&self, tx: &Transaction<'_>, _: i64, _: FlushReason) -> StorageResult<()> {
        self.state.lock().unwrap().in_flight = None;
        let batch = self.write_pending_in_tx(tx)?;
        self.state.lock().unwrap().in_flight = batch;
        Ok(())
    }

    fn on_flush_committed(&self, _: i64, _: FlushReason) {
        let batch = self.state.lock().unwrap().in_flight.take();
        if let Some(batch) = batch {
            self.commit_pending(batch);
        }
    }

    fn on_node_removed(&self, node_id: i64) {
        if let Some(active) = &mut self.state.lock().unwrap().active {
            active.remove_node(node_id);
        }
    }
}

pub(super) fn mount(router: Router) -> Router {
    api::mount(router)
}

pub(super) fn clean_orphans(tx: &Transaction<'_>) -> Result<()> {
    for table in [
        "ext_traffic_config",
        "ext_traffic_records",
        "ext_traffic_baselines",
        "ext_traffic_calibrations",
        "ext_traffic_retention",
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE node_id NOT IN (SELECT id FROM nodes)"),
            [],
        )?;
    }
    Ok(())
}

pub(super) async fn cleanup(
    database: &Database,
    now_ms: i64,
    stop: &CancellationToken,
) -> StorageResult<()> {
    let mut last_id = 0;
    while !stop.is_cancelled() {
        let next_id = database
            .read(move |connection| {
                Ok(pikalot_ext_traffic::next_cleanup_node(connection, last_id)?)
            })
            .await?;
        let Some(node_id) = next_id else { break };
        while !stop.is_cancelled() {
            let stop = stop.clone();
            let removed = database
                .write(move |tx| {
                    if stop.is_cancelled() || !pikalot_ext_traffic::enabled(tx)? {
                        return Ok(false);
                    }
                    Ok(pikalot_ext_traffic::cleanup_node_batch(tx, node_id, now_ms)? > 0)
                })
                .await?;
            if !removed {
                break;
            }
        }
        last_id = node_id;
    }
    Ok(())
}
