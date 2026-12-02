use super::agent::{FlushReason, MetricsSample, MetricsSink};
use pikalot_core::{
    storage::{Database, Result as CoreResult, Transaction},
    transfer::{
        flush_transfer_batch_in_tx, hour_bucket_start, load_transfer_baselines,
        TransferAccumulator, TransferFlushBatch,
    },
};
use std::sync::Mutex;

pub(super) const CYCLE_TOTAL_SQL: &str = "SELECT total(rx_bytes),total(tx_bytes) FROM transfer_records\n    WHERE node_id=?1 AND ts>=?2 AND ts<=?3";

struct TrafficState {
    accumulator: TransferAccumulator,
    in_flight: Option<TransferFlushBatch>,
}

/// 核心流量记录器：接收 `AgentHub` 的实时指标样本，按小时累计并在整点与停机时落盘。
pub struct TrafficRecorder {
    state: Mutex<TrafficState>,
}

impl TrafficRecorder {
    pub(super) fn cycle_total_in_tx(
        &self,
        connection: &pikalot_core::storage::Transaction<'_>,
        node_id: i64,
        start: i64,
        end: i64,
    ) -> CoreResult<(f64, f64)> {
        let pending = self
            .state
            .lock()
            .unwrap()
            .accumulator
            .pending_totals(node_id, start, end);
        let stored: (f64, f64) = connection.query_row(
            CYCLE_TOTAL_SQL,
            rusqlite::params![node_id, start, end],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((stored.0 + pending.0, stored.1 + pending.1))
    }

    /// 启动时从 `transfer_baselines` 读入基线并初始化记录器。
    pub async fn load_from_db(database: &Database, startup_ms: i64) -> CoreResult<Self> {
        let baselines = load_transfer_baselines(database).await?;
        Ok(Self {
            state: Mutex::new(TrafficState {
                accumulator: TransferAccumulator::new(baselines, startup_ms),
                in_flight: None,
            }),
        })
    }
}

impl MetricsSink for TrafficRecorder {
    fn on_metrics(&self, sample: &MetricsSample) {
        // 协议边界已校验这三个字段可用 SQLite INTEGER 表示。
        let counted = self.state.lock().unwrap().accumulator.record_sample(
            sample.node_id,
            sample.received_at,
            sample.metrics.boot_time as i64,
            sample.metrics.net_down_total as i64,
            sample.metrics.net_up_total as i64,
        );
        if !counted {
            tracing::error!(
                node_id = sample.node_id,
                ts = hour_bucket_start(sample.received_at),
                "小时流量累计超出整数范围，丢弃本样本双向增量"
            );
        }
    }

    fn flush_in_tx(
        &self,
        tx: &Transaction<'_>,
        now_ms: i64,
        reason: FlushReason,
    ) -> CoreResult<()> {
        let force = reason == FlushReason::Shutdown;
        // 短锁拷出待写批次后立即释放锁，不在持锁期间执行 SQL。
        let batch = {
            let mut state = self.state.lock().unwrap();
            state.in_flight = None;
            state.accumulator.snapshot_flush(now_ms, force)
        };
        if let Some(batch) = batch {
            for (node_id, ts) in flush_transfer_batch_in_tx(tx, &batch)? {
                tracing::error!(
                    node_id,
                    ts,
                    "小时流量写入超出整数范围，丢弃本批该行双向增量"
                );
            }
            self.state.lock().unwrap().in_flight = Some(batch);
        }
        Ok(())
    }

    fn on_flush_committed(&self, _now_ms: i64, _reason: FlushReason) {
        let mut state = self.state.lock().unwrap();
        if let Some(batch) = state.in_flight.take() {
            state.accumulator.commit_flush(&batch);
        }
    }

    fn on_node_removed(&self, node_id: i64) {
        let mut state = self.state.lock().unwrap();
        state.accumulator.remove_node(node_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::agent::{AgentConfig, AgentHub};
    use pikalot_core::{
        node::{self, AuthOutcome, HelloRegistration, NodeMetrics},
        storage::{initialize, migrations, InitOptions, MAIN_DB_FILENAME},
        transfer::{TransferBaseline, HOUR_MS},
    };
    use std::sync::{
        atomic::{AtomicBool, AtomicI64, Ordering},
        Arc,
    };

    const H10: i64 = 1_700_000_000_000 / HOUR_MS * HOUR_MS;
    const H11: i64 = H10 + HOUR_MS;
    const H12: i64 = H10 + 2 * HOUR_MS;

    fn make_sample(
        node_id: i64,
        received_at: i64,
        boot_time: u64,
        rx_total: u64,
        tx_total: u64,
    ) -> MetricsSample {
        MetricsSample {
            node_id,
            received_at,
            metrics: NodeMetrics {
                cpu: 10.0,
                mem_used: 100,
                swap_used: 0,
                disk_used: 200,
                net_up_speed: 0.0,
                net_down_speed: 0.0,
                net_up_total: tx_total,
                net_down_total: rx_total,
                uptime: 100,
                boot_time,
                load1: None,
                load5: None,
                load15: None,
                tcp_count: None,
                udp_count: None,
                process_count: None,
                temperature: None,
            },
        }
    }

    async fn setup_env() -> (tempfile::TempDir, Arc<Database>, String) {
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
        let secret: String = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT agent_secret FROM users WHERE username = 'admin'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        (dir, db, secret)
    }

    async fn create_node(db: &Database, secret: &str, uuid: &str) -> i64 {
        match node::authenticate_hello(
            db,
            HelloRegistration {
                secret: secret.into(),
                uuid: uuid.into(),
                protocol_version: 1,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: H10,
            },
        )
        .await
        .unwrap()
        {
            AuthOutcome::Connected(reg) => reg.id,
            other => panic!("unexpected: {other:?}"),
        }
    }

    async fn query_records(db: &Database, node_id: i64) -> Vec<(i64, i64, i64)> {
        db.read(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT ts, rx_bytes, tx_bytes FROM transfer_records WHERE node_id = ?1 ORDER BY ts",
            )?;
            let rows = stmt.query_map([node_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .await
        .unwrap()
    }

    async fn query_baseline(db: &Database, node_id: i64) -> Option<TransferBaseline> {
        db.read(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT boot_time, rx_total, tx_total FROM transfer_baselines WHERE node_id = ?1",
            )?;
            let mut rows = stmt.query([node_id])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            Ok(Some(TransferBaseline {
                boot_time: row.get(0)?,
                rx_total: row.get(1)?,
                tx_total: row.get(2)?,
            }))
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn hourly_flush_non_flush_point_and_reboot_and_single_reset() {
        let (_dir, db, secret) = setup_env().await;
        let n1 = create_node(&db, &secret, "550e8400-e29b-41d4-a716-446655440101").await;

        let clock = Arc::new(AtomicI64::new(H10 + 1_000));
        let hub = AgentHub::with_config(
            db.clone(),
            AgentConfig::default(),
            Arc::new({
                let clock = clock.clone();
                move || clock.load(Ordering::SeqCst)
            }),
        );
        let recorder = Arc::new(
            TrafficRecorder::load_from_db(&db, hub.now_ms())
                .await
                .unwrap(),
        );
        hub.register_metrics_sink(recorder.clone());

        // 首次上报只记基线
        recorder.on_metrics(&make_sample(n1, H10 + 2_000, 100, 1_000, 2_000));
        // 正常递增 (+500, +600)
        recorder.on_metrics(&make_sample(n1, H10 + 5_000, 100, 1_500, 2_600));
        // boot_time 变化 (+300, +400)
        recorder.on_metrics(&make_sample(n1, H10 + 10_000, 200, 300, 400));
        // 仅 rx 回退 (+100, +50)
        recorder.on_metrics(&make_sample(n1, H10 + 15_000, 200, 100, 450));
        // 重复上报相同计数不会重复累计。
        recorder.on_metrics(&make_sample(n1, H10 + 16_000, 200, 100, 450));

        // 同一小时 H10 的周期刷盘：非写出点，不写两张表
        clock.store(H10 + 60_000, Ordering::SeqCst);
        hub.flush_dirty_metrics().await.unwrap();
        assert!(query_records(&db, n1).await.is_empty());
        assert!(query_baseline(&db, n1).await.is_none());

        // 跨整点到 H11：写出 H10 的累计增量与最新基线
        clock.store(H11 + 1_000, Ordering::SeqCst);
        hub.flush_dirty_metrics().await.unwrap();
        assert_eq!(query_records(&db, n1).await, vec![(H10, 900, 1_050)]);
        assert_eq!(
            query_baseline(&db, n1).await,
            Some(TransferBaseline {
                boot_time: 200,
                rx_total: 100,
                tx_total: 450,
            })
        );
    }

    #[tokio::test]
    async fn shutdown_flush_and_restart_accumulates_same_hour_and_preserves_inflight_samples() {
        struct InterleavingSink {
            recorder: Arc<TrafficRecorder>,
            node_id: i64,
            inject_once: AtomicBool,
            fail_next: AtomicBool,
        }

        impl MetricsSink for InterleavingSink {
            fn on_metrics(&self, _sample: &MetricsSample) {}
            fn flush_in_tx(
                &self,
                _tx: &Transaction<'_>,
                _now_ms: i64,
                _reason: FlushReason,
            ) -> CoreResult<()> {
                if self.inject_once.swap(false, Ordering::SeqCst) {
                    // 在 TrafficRecorder::flush_in_tx 之后、on_flush_committed 之前注入新样本
                    self.recorder.on_metrics(&make_sample(
                        self.node_id,
                        H11 + 5_000,
                        100,
                        1_800,
                        3_100,
                    ));
                }
                if self.fail_next.swap(false, Ordering::SeqCst) {
                    return Err("模拟同事务后续步骤失败".into());
                }
                Ok(())
            }
            fn on_flush_committed(&self, _now_ms: i64, _reason: FlushReason) {}
            fn on_node_removed(&self, _node_id: i64) {}
        }

        let (_dir, db, secret) = setup_env().await;
        let n1 = create_node(&db, &secret, "550e8400-e29b-41d4-a716-446655440102").await;

        let clock = Arc::new(AtomicI64::new(H10 + 1_000));
        let hub = AgentHub::with_config(
            db.clone(),
            AgentConfig::default(),
            Arc::new({
                let clock = clock.clone();
                move || clock.load(Ordering::SeqCst)
            }),
        );
        let recorder = Arc::new(
            TrafficRecorder::load_from_db(&db, hub.now_ms())
                .await
                .unwrap(),
        );
        let interleave = Arc::new(InterleavingSink {
            recorder: recorder.clone(),
            node_id: n1,
            inject_once: AtomicBool::new(false),
            fail_next: AtomicBool::new(true),
        });
        hub.register_metrics_sink(recorder.clone());
        hub.register_metrics_sink(interleave.clone());

        recorder.on_metrics(&make_sample(n1, H10 + 2_000, 100, 1_000, 2_000));
        recorder.on_metrics(&make_sample(n1, H10 + 5_000, 100, 1_200, 2_300));

        // 1. 跨整点刷盘但同事务内后续 sink 失败 -> 事务回滚，两表均不变，内存不丢不重
        clock.store(H11 + 1_000, Ordering::SeqCst);
        assert!(hub.flush_dirty_metrics().await.is_err());
        assert!(query_records(&db, n1).await.is_empty());
        assert!(query_baseline(&db, n1).await.is_none());

        // 2. 重试写出 H10 和当前 H11，并在提交确认前向同一个 H11 桶追加 (+500, +600)
        recorder.on_metrics(&make_sample(n1, H11 + 1_500, 100, 1_300, 2_500));
        interleave.inject_once.store(true, Ordering::SeqCst);
        clock.store(H11 + 2_000, Ordering::SeqCst);
        hub.flush_dirty_metrics().await.unwrap();
        assert_eq!(
            query_records(&db, n1).await,
            vec![(H10, 200, 300), (H11, 100, 200)]
        );
        assert_eq!(
            query_baseline(&db, n1).await,
            Some(TransferBaseline {
                boot_time: 100,
                rx_total: 1_300,
                tx_total: 2_500,
            })
        );

        // 3. 停机补写：将期间到达的 H11 新样本 (+500, +600) 落盘
        clock.store(H11 + 10_000, Ordering::SeqCst);
        hub.flush_on_shutdown().await.unwrap();
        assert_eq!(
            query_records(&db, n1).await,
            vec![(H10, 200, 300), (H11, 600, 800)]
        );
        assert_eq!(
            query_baseline(&db, n1).await,
            Some(TransferBaseline {
                boot_time: 100,
                rx_total: 1_800,
                tx_total: 3_100,
            })
        );

        // 4. 模拟主控在同小时 H11 重启，从库中基线重建记录器并继续上报 (+300, +100)，再次停机写出应累加到 H11
        let recorder2 = Arc::new(
            TrafficRecorder::load_from_db(&db, H11 + 20_000)
                .await
                .unwrap(),
        );
        let hub2 = AgentHub::with_config(
            db.clone(),
            AgentConfig::default(),
            Arc::new(|| H11 + 30_000),
        );
        hub2.register_metrics_sink(recorder2.clone());
        recorder2.on_metrics(&make_sample(n1, H11 + 25_000, 100, 2_100, 3_200));
        hub2.flush_on_shutdown().await.unwrap();
        hub2.flush_on_shutdown().await.unwrap();
        assert_eq!(
            query_records(&db, n1).await,
            vec![(H10, 200, 300), (H11, 900, 900)]
        );
        assert_eq!(
            query_baseline(&db, n1).await,
            Some(TransferBaseline {
                boot_time: 100,
                rx_total: 2_100,
                tx_total: 3_200,
            })
        );
    }

    #[tokio::test]
    async fn node_removal_clears_memory_and_does_not_fail_flush_or_leak_baseline() {
        let (_dir, db, secret) = setup_env().await;
        let uuid1 = "550e8400-e29b-41d4-a716-446655440103";
        let uuid2 = "550e8400-e29b-41d4-a716-446655440104";
        let n1 = create_node(&db, &secret, uuid1).await;
        let n2 = create_node(&db, &secret, uuid2).await;

        let clock = Arc::new(AtomicI64::new(H10 + 1_000));
        let hub = AgentHub::with_config(
            db.clone(),
            AgentConfig::default(),
            Arc::new({
                let clock = clock.clone();
                move || clock.load(Ordering::SeqCst)
            }),
        );
        hub.load_from_db().await.unwrap();
        let recorder = Arc::new(
            TrafficRecorder::load_from_db(&db, hub.now_ms())
                .await
                .unwrap(),
        );
        hub.register_metrics_sink(recorder.clone());

        // 两个节点都产生增量
        recorder.on_metrics(&make_sample(n1, H10 + 2_000, 100, 1_000, 2_000));
        recorder.on_metrics(&make_sample(n1, H10 + 3_000, 100, 1_500, 2_500));
        recorder.on_metrics(&make_sample(n2, H10 + 2_000, 100, 2_000, 3_000));
        recorder.on_metrics(&make_sample(n2, H10 + 3_000, 100, 2_400, 3_600));

        // 经 AgentHub 删除 n1（触发 on_node_removed 并删库）
        hub.delete_node_with(n1, move |tx| {
            tx.execute("DELETE FROM nodes WHERE id = ?1", [n1])?;
            Ok(())
        })
        .await
        .unwrap();

        // 刷盘事务应成功写出 n2，不受 n1 删除影响
        clock.store(H11 + 1_000, Ordering::SeqCst);
        hub.flush_dirty_metrics().await.unwrap();
        assert!(query_records(&db, n1).await.is_empty());
        assert_eq!(query_records(&db, n2).await, vec![(H10, 400, 600)]);

        // 同 UUID 重新登记得到新节点 ID（AUTOINCREMENT 不复用），不继承旧基线：首次上报不产生增量
        let n1_reborn = create_node(&db, &secret, uuid1).await;
        assert_ne!(n1_reborn, n1);
        recorder.on_metrics(&make_sample(n1_reborn, H11 + 5_000, 100, 1_800, 2_800));
        clock.store(H12 + 1_000, Ordering::SeqCst);
        hub.flush_dirty_metrics().await.unwrap();
        assert!(query_records(&db, n1_reborn).await.is_empty());
        assert_eq!(
            query_baseline(&db, n1_reborn).await,
            Some(TransferBaseline {
                boot_time: 100,
                rx_total: 1_800,
                tx_total: 2_800,
            })
        );
    }
}
