use crate::storage::{Database, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use std::collections::{BTreeMap, HashMap};

/// 每小时毫秒数。
pub const HOUR_MS: i64 = 3_600_000;

/// 将 UTC 毫秒时间戳向下取整到所属小时起点。
pub fn hour_bucket_start(ts_ms: i64) -> i64 {
    ts_ms.div_euclid(HOUR_MS) * HOUR_MS
}

/// 节点流量累计基线，对应 `transfer_baselines` 表。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferBaseline {
    pub boot_time: i64,
    pub rx_total: i64,
    pub tx_total: i64,
}

/// 单节点单小时的流量增量记录，对应 `transfer_records` 表。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferRecord {
    pub node_id: i64,
    pub ts: i64,
    pub rx_bytes: i64,
    pub tx_bytes: i64,
}

/// 某次写出点从内存拷出的待落盘批次（记录与对应基线配对）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferFlushBatch {
    pub records: Vec<TransferRecord>,
    pub baselines: Vec<(i64, TransferBaseline)>,
    pub flushed_hour: i64,
}

impl TransferFlushBatch {
    pub fn is_empty(&self) -> bool {
        self.records.is_empty() && self.baselines.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
struct NodeBaselineState {
    current: TransferBaseline,
    persisted: Option<TransferBaseline>,
}

/// 核心流量内存累加器（纯逻辑，不涉及锁与 I/O）。
pub struct TransferAccumulator {
    /// 上次成功写出所在的小时起点（UTC 毫秒），启动时以启动时刻所在小时为初值。
    last_flushed_hour: i64,
    /// 各节点基线状态：上界为已登记节点数 N，节点删除时移除。
    baselines: HashMap<i64, NodeBaselineState>,
    /// 待写小时桶：`(node_id, ts) -> (rx_bytes, tx_bytes)`，写库提交后扣除。
    pending: BTreeMap<(i64, i64), (i64, i64)>,
}

impl TransferAccumulator {
    /// 从已持久化的基线与启动时刻构造累加器。
    pub fn new(initial_baselines: Vec<(i64, TransferBaseline)>, startup_ms: i64) -> Self {
        let mut baselines = HashMap::with_capacity(initial_baselines.len());
        for (node_id, baseline) in initial_baselines {
            baselines.insert(
                node_id,
                NodeBaselineState {
                    current: baseline,
                    persisted: Some(baseline),
                },
            );
        }
        Self {
            last_flushed_hour: hour_bucket_start(startup_ms),
            baselines,
            pending: BTreeMap::new(),
        }
    }

    /// 录入一条节点网卡累计样本，按方向换算增量并累加到接收时刻所属小时桶。
    /// 任一方向超限时返回 false，两个方向均不累加，基线仍更新。
    pub fn record_sample(
        &mut self,
        node_id: i64,
        received_at: i64,
        boot_time: i64,
        rx_total: i64,
        tx_total: i64,
    ) -> bool {
        let next = TransferBaseline {
            boot_time,
            rx_total,
            tx_total,
        };
        let Some(state) = self.baselines.get_mut(&node_id) else {
            // 某节点首次出现（内存与库中均无基线）：只记基线，不产生增量。
            self.baselines.insert(
                node_id,
                NodeBaselineState {
                    current: next,
                    persisted: None,
                },
            );
            return true;
        };

        let prev = state.current;
        let (rx_delta, tx_delta) = if next.boot_time != prev.boot_time {
            (next.rx_total, next.tx_total)
        } else {
            let rx = if next.rx_total < prev.rx_total {
                next.rx_total
            } else {
                next.rx_total - prev.rx_total
            };
            let tx = if next.tx_total < prev.tx_total {
                next.tx_total
            } else {
                next.tx_total - prev.tx_total
            };
            (rx, tx)
        };
        state.current = next;

        if rx_delta > 0 || tx_delta > 0 {
            let ts = hour_bucket_start(received_at);
            let entry = self.pending.entry((node_id, ts)).or_insert((0, 0));
            let (Some(rx), Some(tx)) =
                (entry.0.checked_add(rx_delta), entry.1.checked_add(tx_delta))
            else {
                return false;
            };
            *entry = (rx, tx);
        }
        true
    }

    /// 节点删除后清除其内存基线与待写增量。
    pub fn remove_node(&mut self, node_id: i64) {
        self.baselines.remove(&node_id);
        self.pending.retain(|&(id, _), _| id != node_id);
    }

    pub fn pending_totals(&self, node_id: i64, start: i64, end: i64) -> (f64, f64) {
        self.pending
            .range((node_id, start)..=(node_id, end))
            .fold((0.0, 0.0), |(rx, tx), (_, &(next_rx, next_tx))| {
                (rx + next_rx as f64, tx + next_tx as f64)
            })
    }

    /// 判断当前时刻是否到达写出点：当前小时晚于上次成功写出所在小时，或强制写出（停机）。
    pub fn should_flush(&self, now_ms: i64, force: bool) -> bool {
        force || hour_bucket_start(now_ms) > self.last_flushed_hour
    }

    /// 若到达写出点，拷出内存中全部待写桶与待写基线；不修改内存状态。
    pub fn snapshot_flush(&self, now_ms: i64, force: bool) -> Option<TransferFlushBatch> {
        if !self.should_flush(now_ms, force) {
            return None;
        }
        let records = self
            .pending
            .iter()
            .map(|(&(node_id, ts), &(rx_bytes, tx_bytes))| TransferRecord {
                node_id,
                ts,
                rx_bytes,
                tx_bytes,
            })
            .collect();
        let mut baselines: Vec<(i64, TransferBaseline)> = self
            .baselines
            .iter()
            .filter(|(_, state)| state.persisted != Some(state.current))
            .map(|(&node_id, state)| (node_id, state.current))
            .collect();
        baselines.sort_unstable_by_key(|(node_id, _)| *node_id);
        Some(TransferFlushBatch {
            records,
            baselines,
            flushed_hour: hour_bucket_start(now_ms),
        })
    }

    /// 在刷盘事务提交成功后调用：扣除本批已写入或因超限丢弃的增量，推进基线与已写出小时。
    pub fn commit_flush(&mut self, batch: &TransferFlushBatch) {
        self.last_flushed_hour = self.last_flushed_hour.max(batch.flushed_hour);
        for rec in &batch.records {
            if let Some(bucket) = self.pending.get_mut(&(rec.node_id, rec.ts)) {
                bucket.0 -= rec.rx_bytes;
                bucket.1 -= rec.tx_bytes;
                if bucket.0 == 0 && bucket.1 == 0 {
                    self.pending.remove(&(rec.node_id, rec.ts));
                }
            }
        }
        for &(node_id, baseline) in &batch.baselines {
            if let Some(state) = self.baselines.get_mut(&node_id) {
                state.persisted = Some(baseline);
            }
        }
    }
}

/// 启动时从 `transfer_baselines` 读入全部节点的持久化基线（行数上界为节点数 N）。
pub async fn load_transfer_baselines(database: &Database) -> Result<Vec<(i64, TransferBaseline)>> {
    database
        .read(|connection| {
            let mut stmt = connection
                .prepare("SELECT node_id, boot_time, rx_total, tx_total FROM transfer_baselines")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    TransferBaseline {
                        boot_time: row.get(1)?,
                        rx_total: row.get(2)?,
                        tx_total: row.get(3)?,
                    },
                ))
            })?;
            let mut baselines = Vec::new();
            for row in rows {
                baselines.push(row?);
            }
            Ok(baselines)
        })
        .await
}

/// 在调用方写事务中将一批流量记录与基线写入 `transfer_records` 与 `transfer_baselines`。
///
/// 写前按主键确认节点仍存在于 `nodes`，已删除的节点会被跳过而不触发外键失败。
/// 返回因与已有记录相加超限而跳过的 (节点 ID, 小时起点)。
pub fn flush_transfer_batch_in_tx(
    tx: &Transaction<'_>,
    batch: &TransferFlushBatch,
) -> Result<Vec<(i64, i64)>> {
    let mut overflowed = Vec::new();
    if batch.is_empty() {
        return Ok(overflowed);
    }

    let mut exists_stmt = tx.prepare("SELECT 1 FROM nodes WHERE id = ?1")?;
    let mut existing_nodes: HashMap<i64, bool> = HashMap::new();
    let mut node_exists = |node_id: i64| -> rusqlite::Result<bool> {
        if let Some(&exists) = existing_nodes.get(&node_id) {
            return Ok(exists);
        }
        let exists = exists_stmt
            .query_row([node_id], |row| row.get::<_, i64>(0))
            .optional()?
            .is_some();
        existing_nodes.insert(node_id, exists);
        Ok(exists)
    };

    if !batch.records.is_empty() {
        // 先比较剩余容量，两个方向均可相加时才更新，避免 SQLite 将溢出的和转成 REAL。
        let mut record_stmt = tx.prepare(
            "INSERT INTO transfer_records (node_id, ts, rx_bytes, tx_bytes)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(node_id, ts) DO UPDATE SET
                 rx_bytes = transfer_records.rx_bytes + excluded.rx_bytes,
                 tx_bytes = transfer_records.tx_bytes + excluded.tx_bytes
             WHERE transfer_records.rx_bytes <= ?5 - excluded.rx_bytes
               AND transfer_records.tx_bytes <= ?5 - excluded.tx_bytes",
        )?;
        for rec in &batch.records {
            if node_exists(rec.node_id)?
                && record_stmt.execute(params![
                    rec.node_id,
                    rec.ts,
                    rec.rx_bytes,
                    rec.tx_bytes,
                    i64::MAX,
                ])? == 0
            {
                overflowed.push((rec.node_id, rec.ts));
            }
        }
    }

    if !batch.baselines.is_empty() {
        let mut baseline_stmt = tx.prepare(
            "INSERT INTO transfer_baselines (node_id, boot_time, rx_total, tx_total)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(node_id) DO UPDATE SET
                 boot_time = excluded.boot_time,
                 rx_total = excluded.rx_total,
                 tx_total = excluded.tx_total",
        )?;
        for &(node_id, baseline) in &batch.baselines {
            if node_exists(node_id)? {
                baseline_stmt.execute(params![
                    node_id,
                    baseline.boot_time,
                    baseline.rx_total,
                    baseline.tx_total
                ])?;
            }
        }
    }

    Ok(overflowed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{initialize, migrations, InitOptions, MAIN_DB_FILENAME};

    const H10: i64 = 1_700_000_000_000 / HOUR_MS * HOUR_MS;
    const H11: i64 = H10 + HOUR_MS;
    const H12: i64 = H10 + 2 * HOUR_MS;

    fn run_db_test(test: impl std::future::Future<Output = ()>) {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(test);
    }

    async fn setup_db() -> (tempfile::TempDir, Database, i64, i64) {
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
        let db = Database::open(path).unwrap();
        let (n1, n2) = db
            .write(|tx| {
                tx.execute(
                    "INSERT INTO nodes (uuid, owner_id, name) VALUES ('00000000-0000-4000-8000-000000000001', 1, 'node-a')",
                    [],
                )?;
                let n1 = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO nodes (uuid, owner_id, name) VALUES ('00000000-0000-4000-8000-000000000002', 1, 'node-b')",
                    [],
                )?;
                let n2 = tx.last_insert_rowid();
                Ok((n1, n2))
            })
            .await
            .unwrap();
        (dir, db, n1, n2)
    }

    #[test]
    fn delta_calculation_first_seen_normal_reboot_and_single_direction_reset() {
        let mut acc = TransferAccumulator::new(vec![], H10 + 1_000);

        // 首次出现只记基线，不产生增量
        acc.record_sample(1, H10 + 2_000, 100, 1_000, 2_000);
        let batch = acc.snapshot_flush(H10 + 2_000, true).unwrap();
        assert!(batch.records.is_empty());
        assert_eq!(
            batch.baselines,
            vec![(
                1,
                TransferBaseline {
                    boot_time: 100,
                    rx_total: 1_000,
                    tx_total: 2_000,
                }
            )]
        );

        // 正常递增
        acc.record_sample(1, H10 + 5_000, 100, 1_500, 2_800);
        let batch = acc.snapshot_flush(H10 + 5_000, true).unwrap();
        assert_eq!(
            batch.records,
            vec![TransferRecord {
                node_id: 1,
                ts: H10,
                rx_bytes: 500,
                tx_bytes: 800,
            }]
        );

        // boot_time 变化：两个方向都以本次累计值为增量
        acc.record_sample(1, H10 + 10_000, 200, 300, 400);
        let batch = acc.snapshot_flush(H10 + 10_000, true).unwrap();
        assert_eq!(
            batch.records,
            vec![TransferRecord {
                node_id: 1,
                ts: H10,
                rx_bytes: 800,
                tx_bytes: 1_200,
            }]
        );

        // boot_time 不变但仅 rx 回退：rx 取本次累计值，tx 仍取差值
        acc.record_sample(1, H10 + 15_000, 200, 120, 650);
        let batch = acc.snapshot_flush(H10 + 15_000, true).unwrap();
        assert_eq!(
            batch.records,
            vec![TransferRecord {
                node_id: 1,
                ts: H10,
                rx_bytes: 920,
                tx_bytes: 1_450,
            }]
        );

        // boot_time 不变但仅 tx 回退：tx 取本次累计值，rx 仍取差值
        acc.record_sample(1, H10 + 20_000, 200, 220, 50);
        let batch = acc.snapshot_flush(H10 + 20_000, true).unwrap();
        assert_eq!(
            batch.records,
            vec![TransferRecord {
                node_id: 1,
                ts: H10,
                rx_bytes: 1_020,
                tx_bytes: 1_500,
            }]
        );
    }

    #[test]
    fn hourly_boundary_and_two_phase_commit_and_rollback() {
        let mut acc = TransferAccumulator::new(vec![], H10 + 5_000);
        acc.record_sample(1, H10 + 10_000, 100, 1_000, 2_000);
        acc.record_sample(1, H10 + 20_000, 100, 1_300, 2_500);

        // 非写出点（同一小时、非强制）不产出批次
        assert!(acc.snapshot_flush(H10 + 30_000, false).is_none());

        // 跨整点产出批次，但模拟事务回滚（不调 commit_flush）
        let first_batch = acc.snapshot_flush(H11 + 1_000, false).unwrap();
        assert_eq!(first_batch.records.len(), 1);
        assert_eq!(first_batch.records[0].rx_bytes, 300);
        assert_eq!(first_batch.records[0].tx_bytes, 500);

        // 回滚后又有新样本到达（落入 H11 桶）
        acc.record_sample(1, H11 + 2_000, 100, 1_400, 2_700);

        // 再次跨整点刷盘：既保留 H10 的未提交增量，又包含 H11 的新增量，不丢不重
        let retry_batch = acc.snapshot_flush(H11 + 3_000, false).unwrap();
        assert_eq!(
            retry_batch.records,
            vec![
                TransferRecord {
                    node_id: 1,
                    ts: H10,
                    rx_bytes: 300,
                    tx_bytes: 500,
                },
                TransferRecord {
                    node_id: 1,
                    ts: H11,
                    rx_bytes: 100,
                    tx_bytes: 200,
                },
            ]
        );

        // 在 snapshot 与 commit 之间到达新样本（同属 H11 桶）
        acc.record_sample(1, H11 + 4_000, 100, 1_450, 2_760);

        // 提交 retry_batch：仅扣除已写出的部分，期间新到的 (50, 60) 与新基线保留
        acc.commit_flush(&retry_batch);

        // 同一小时 H11 内非强制刷盘不再写出
        assert!(acc.snapshot_flush(H11 + 5_000, false).is_none());

        // 下一小时 H12 写出剩余的 (50, 60) 与最新基线
        let next_batch = acc.snapshot_flush(H12 + 1_000, false).unwrap();
        assert_eq!(
            next_batch.records,
            vec![TransferRecord {
                node_id: 1,
                ts: H11,
                rx_bytes: 50,
                tx_bytes: 60,
            }]
        );
        assert_eq!(
            next_batch.baselines,
            vec![(
                1,
                TransferBaseline {
                    boot_time: 100,
                    rx_total: 1_450,
                    tx_total: 2_760,
                }
            )]
        );
    }

    #[test]
    fn shutdown_flush_reload_and_same_hour_upsert_accumulates() {
        run_db_test(async {
            let (_dir, db, n1, _n2) = setup_db().await;

            // 首次启动，同小时内累计并停机写出
            let mut acc1 =
                TransferAccumulator::new(load_transfer_baselines(&db).await.unwrap(), H10);
            acc1.record_sample(n1, H10 + 1_000, 100, 1_000, 2_000);
            acc1.record_sample(n1, H10 + 2_000, 100, 1_400, 2_600);
            let batch1 = acc1.snapshot_flush(H10 + 3_000, true).unwrap();
            let b1 = batch1.clone();
            db.write(move |tx| flush_transfer_batch_in_tx(tx, &b1))
                .await
                .unwrap();
            acc1.commit_flush(&batch1);

            // 主控重启：从库中基线重建累加器，仍在同一小时 H10 继续上报并停机写出
            let loaded = load_transfer_baselines(&db).await.unwrap();
            assert_eq!(
                loaded,
                vec![(
                    n1,
                    TransferBaseline {
                        boot_time: 100,
                        rx_total: 1_400,
                        tx_total: 2_600,
                    }
                )]
            );
            let mut acc2 = TransferAccumulator::new(loaded, H10 + 10_000);
            acc2.record_sample(n1, H10 + 12_000, 100, 1_700, 3_100);
            let batch2 = acc2.snapshot_flush(H10 + 15_000, true).unwrap();
            let b2 = batch2.clone();
            db.write(move |tx| flush_transfer_batch_in_tx(tx, &b2))
                .await
                .unwrap();
            acc2.commit_flush(&batch2);

            // 同小时记录应累加为 (400+300, 600+500) = (700, 1100)
            let (rx, tx): (i64, i64) = db
            .read(move |conn| {
                Ok(conn.query_row(
                    "SELECT rx_bytes, tx_bytes FROM transfer_records WHERE node_id = ?1 AND ts = ?2",
                    params![n1, H10],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .await
            .unwrap();
            assert_eq!((rx, tx), (700, 1_100));
            db.close().await.unwrap();
        });
    }

    #[test]
    fn deleted_node_is_skipped_without_failing_tx_and_rollback_leaves_both_tables_unchanged() {
        run_db_test(async {
            let (_dir, db, n1, n2) = setup_db().await;

            // 1. 删除 n1 后，包含 n1 与 n2 的批次应跳过 n1 并成功写入 n2
            db.write(move |tx| {
                tx.execute("DELETE FROM nodes WHERE id = ?1", [n1])?;
                Ok(())
            })
            .await
            .unwrap();

            let batch = TransferFlushBatch {
                records: vec![
                    TransferRecord {
                        node_id: n1,
                        ts: H10,
                        rx_bytes: 100,
                        tx_bytes: 200,
                    },
                    TransferRecord {
                        node_id: n2,
                        ts: H10,
                        rx_bytes: 300,
                        tx_bytes: 400,
                    },
                ],
                baselines: vec![
                    (
                        n1,
                        TransferBaseline {
                            boot_time: 10,
                            rx_total: 100,
                            tx_total: 200,
                        },
                    ),
                    (
                        n2,
                        TransferBaseline {
                            boot_time: 20,
                            rx_total: 300,
                            tx_total: 400,
                        },
                    ),
                ],
                flushed_hour: H11,
            };
            let batch_clone = batch.clone();
            db.write(move |tx| flush_transfer_batch_in_tx(tx, &batch_clone))
                .await
                .unwrap();

            let (rec_count, base_count): (i64, i64) = db
                .read(|conn| {
                    let r = conn.query_row("SELECT COUNT(*) FROM transfer_records", [], |row| {
                        row.get(0)
                    })?;
                    let b =
                        conn.query_row("SELECT COUNT(*) FROM transfer_baselines", [], |row| {
                            row.get(0)
                        })?;
                    Ok((r, b))
                })
                .await
                .unwrap();
            assert_eq!((rec_count, base_count), (1, 1));

            // 2. 同一事务内后续步骤失败时，transfer_records 与 transfer_baselines 均回滚不变
            let batch_fail = TransferFlushBatch {
                records: vec![TransferRecord {
                    node_id: n2,
                    ts: H10,
                    rx_bytes: 999,
                    tx_bytes: 888,
                }],
                baselines: vec![(
                    n2,
                    TransferBaseline {
                        boot_time: 20,
                        rx_total: 1_299,
                        tx_total: 1_288,
                    },
                )],
                flushed_hour: H12,
            };
            let err = db
                .write(move |tx| {
                    flush_transfer_batch_in_tx(tx, &batch_fail)?;
                    Err::<(), _>("模拟事务失败".into())
                })
                .await;
            assert!(err.is_err());

            let (rx, tx_b, base_rx, base_tx): (i64, i64, i64, i64) = db
            .read(move |conn| {
                let (rx, tx_b) = conn.query_row(
                    "SELECT rx_bytes, tx_bytes FROM transfer_records WHERE node_id = ?1 AND ts = ?2",
                    params![n2, H10],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                let (base_rx, base_tx) = conn.query_row(
                    "SELECT rx_total, tx_total FROM transfer_baselines WHERE node_id = ?1",
                    [n2],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                Ok((rx, tx_b, base_rx, base_tx))
            })
            .await
            .unwrap();
            assert_eq!((rx, tx_b, base_rx, base_tx), (300, 400, 300, 400));
            db.close().await.unwrap();
        });
    }

    #[test]
    fn integer_overflow_discards_only_affected_deltas_and_flush_continues() {
        use crate::node::{self, DirtyNodeMetrics, NodeMetrics};

        run_db_test(async {
            let (_dir, db, n1, n2) = setup_db().await;
            let mut acc = TransferAccumulator::new(Vec::new(), H10);
            assert!(acc.record_sample(n2, H10, 100, 0, 0));
            assert!(acc.record_sample(n2, H10, 100, i64::MAX, 0));
            assert!(acc.record_sample(n2, H10, 100, 0, 10));
            assert!(!acc.record_sample(n2, H10, 100, 1, 30));
            // 超限样本推进基线，同小时下一次仍可写入未达上限的方向。
            assert!(acc.record_sample(n2, H10, 100, 1, 34));
            acc.record_sample(n1, H10, 100, 100, 200);
            acc.record_sample(n1, H10, 100, 102, 203);
            let batch = acc.snapshot_flush(H10, true).unwrap();
            assert_eq!(
                (batch.records[1].rx_bytes, batch.records[1].tx_bytes),
                (i64::MAX, 14)
            );
            let first = batch.clone();
            let skipped = db
                .write(move |tx| flush_transfer_batch_in_tx(tx, &first))
                .await
                .unwrap();
            assert!(skipped.is_empty());
            acc.commit_flush(&batch);

            // 待写增量本身合法，与库中已有记录相加时仅 n2 的接收方向超限。
            acc.record_sample(n2, H10, 100, 2, 39);
            acc.record_sample(n1, H10, 100, 105, 207);
            let same_hour = acc.snapshot_flush(H10, true).unwrap();
            let pending = same_hour.clone();
            let skipped = db
                .write(move |tx| {
                    node::flush_node_metrics_in_tx(
                        tx,
                        &[DirtyNodeMetrics {
                            node_id: n1,
                            last_seen_at: Some(H10 + 1),
                            last_metrics: Some(NodeMetrics {
                                cpu: 17.0,
                                mem_used: 0,
                                swap_used: 0,
                                disk_used: 0,
                                net_up_speed: 0.0,
                                net_down_speed: 0.0,
                                net_up_total: 207,
                                net_down_total: 105,
                                uptime: 0,
                                boot_time: 100,
                                load1: None,
                                load5: None,
                                load15: None,
                                tcp_count: None,
                                udp_count: None,
                                process_count: None,
                                temperature: None,
                            }),
                        }],
                    )?;
                    flush_transfer_batch_in_tx(tx, &pending)
                })
                .await
                .unwrap();
            assert_eq!(skipped, vec![(n2, H10)]);
            acc.commit_flush(&same_hour);
            assert!(acc.snapshot_flush(H10, true).unwrap().is_empty());
            let mut baselines = load_transfer_baselines(&db).await.unwrap();
            baselines.sort_unstable_by_key(|(node_id, _)| *node_id);
            assert_eq!(baselines, same_hour.baselines);

            let metrics = node::load_node_states(&db).await.unwrap();
            let node = metrics.iter().find(|node| node.id == n1).unwrap();
            assert_eq!(node.last_seen_at, Some(H10 + 1));
            assert_eq!(node.last_metrics.as_ref().unwrap().cpu, 17.0);

            // 超限行已经从待写桶扣除，下一个小时可以继续累计和刷盘。
            assert!(acc.record_sample(n2, H11, 100, 5, 45));
            let next = acc.snapshot_flush(H11, false).unwrap();
            let skipped = db
                .write(move |tx| flush_transfer_batch_in_tx(tx, &next))
                .await
                .unwrap();
            assert!(skipped.is_empty());

            let records = db
                .read(move |conn| {
                    let mut stmt = conn.prepare(
                        "SELECT node_id, ts, rx_bytes, tx_bytes,
                                typeof(rx_bytes) = 'integer' AND typeof(tx_bytes) = 'integer'
                         FROM transfer_records WHERE node_id IN (?1, ?2) ORDER BY node_id, ts",
                    )?;
                    let rows = stmt.query_map(params![n1, n2], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, bool>(4)?,
                        ))
                    })?;
                    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
                })
                .await
                .unwrap();
            assert_eq!(
                records,
                vec![
                    (n1, H10, 5, 7, true),
                    (n2, H10, i64::MAX, 14, true),
                    (n2, H11, 3, 6, true),
                ]
            );
            db.close().await.unwrap();
        });
    }
}
