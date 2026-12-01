use pikalot_ext_api::TrafficSample;
use rusqlite::{params, Connection, Error, OptionalExtension, Result, Transaction};
use std::collections::{hash_map::Entry, BTreeMap, HashMap};

const MINUTE_MS: i64 = 60_000;
const CLEANUP_BATCH: u16 = 5_000;

// 先在北京时间确定相邻三个月的重置日，再转换回 UTC。
const PERIODS: &str = "
    WITH month_start(day) AS (
        SELECT date(?1, 'unixepoch', '+8 hours', 'start of month')
    ), months(day) AS (
        SELECT day FROM month_start
        UNION ALL SELECT date(day, '-1 month') FROM month_start
        UNION ALL SELECT date(day, '-2 months') FROM month_start
    ), boundaries(ts) AS (
        SELECT unixepoch(day, printf('+%d days',
            min(?2, CAST(strftime('%d', date(day, '+1 month', '-1 day')) AS INTEGER)) - 1),
            '-8 hours')
        FROM months
    )
    SELECT ts * 1000 FROM boundaries WHERE ts <= ?1 AND ?2 BETWEEN 1 AND 31
    ORDER BY ts DESC LIMIT 1 OFFSET ?3";

const MEASUREMENT: &str = "
    SELECT SUM(CASE ?4 WHEN 'in' THEN in_bytes WHEN 'out' THEN out_bytes
                       ELSE in_bytes + out_bytes END)
    FROM ext_traffic_records WHERE node_id = ?1 AND ts >= ?2 AND ts <= ?3";

const DELETE_OLD: &str = "
    DELETE FROM ext_traffic_records WHERE node_id = ?1 AND ts IN (
        SELECT ts FROM ext_traffic_records WHERE node_id = ?1 AND ts < ?2
        ORDER BY ts LIMIT ?3
    )";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    In,
    Out,
    Both,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
            Self::Both => "both",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "in" => Some(Self::In),
            "out" => Some(Self::Out),
            "both" => Some(Self::Both),
            _ => None,
        }
    }
}

/// 返回当前周期北京时间零点对应的 UTC 毫秒。
pub fn current_period_start(connection: &Connection, now_ms: i64, reset_day: u8) -> Result<i64> {
    period_start(connection, now_ms, reset_day, 0)
}

fn period_start(connection: &Connection, now_ms: i64, reset_day: u8, previous: u8) -> Result<i64> {
    connection.query_row(
        PERIODS,
        params![now_ms.div_euclid(1000), reset_day, previous],
        |row| row.get(0),
    )
}

/// 按调用方给出的单节点配置计算当前周期用量。没有分钟记录时返回 None。
pub fn current_period_measurement(
    connection: &Connection,
    node_id: i64,
    now_ms: i64,
    reset_day: u8,
    count_from_ms: i64,
    direction: Direction,
) -> Result<Option<i64>> {
    let from = current_period_start(connection, now_ms, reset_day)?.max(count_from_ms);
    connection.query_row(
        MEASUREMENT,
        params![node_id, from, now_ms, direction.as_str()],
        |row| row.get(0),
    )
}

pub fn next_cleanup_node(connection: &Connection, after_id: i64) -> Result<Option<i64>> {
    connection.query_row(
        "SELECT min(node_id) FROM (
             SELECT min(node_id) AS node_id FROM ext_traffic_config WHERE node_id > ?1
             UNION ALL
             SELECT min(node_id) FROM ext_traffic_retention WHERE node_id > ?1
         ) WHERE (SELECT enabled FROM ext_traffic_module WHERE id = 1)",
        [after_id],
        |row| row.get(0),
    )
}

/// 用本事务内的重置日决定保留边界。调用方每批使用单独事务。
pub fn cleanup_node_batch(tx: &Transaction<'_>, node_id: i64, now_ms: i64) -> Result<usize> {
    let Some(reset_day) = tx
        .query_row(
            "SELECT reset_day FROM ext_traffic_config WHERE node_id = ?1
             UNION ALL SELECT reset_day FROM ext_traffic_retention WHERE node_id = ?1",
            [node_id],
            |row| row.get(0),
        )
        .optional()?
    else {
        return Ok(0);
    };
    let before = period_start(tx, now_ms, reset_day, 1)?;
    tx.execute(DELETE_OLD, params![node_id, before, CLEANUP_BATCH])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Baseline {
    boot_time: i64,
    rx_total: i64,
    tx_total: i64,
}

#[derive(Clone, Copy)]
struct NodeState {
    current: Baseline,
    persisted: Option<Baseline>,
}

type Buckets = BTreeMap<(i64, i64), (u128, u128)>;

#[derive(Default)]
pub struct TrafficAccumulator {
    nodes: HashMap<i64, NodeState>,
    pending: Buckets,
}

impl TrafficAccumulator {
    pub fn load(connection: &Connection) -> Result<Self> {
        let mut query = connection
            .prepare("SELECT node_id, boot_time, rx_total, tx_total FROM ext_traffic_baselines")?;
        let nodes = query
            .query_map([], |row| {
                let baseline = Baseline {
                    boot_time: row.get(1)?,
                    rx_total: row.get(2)?,
                    tx_total: row.get(3)?,
                };
                Ok((
                    row.get(0)?,
                    NodeState {
                        current: baseline,
                        persisted: Some(baseline),
                    },
                ))
            })?
            .collect::<Result<_>>()?;
        Ok(Self {
            nodes,
            pending: BTreeMap::new(),
        })
    }

    pub fn record_sample(&mut self, sample: &TrafficSample) -> Result<()> {
        let current = Baseline {
            boot_time: sqlite_integer(sample.boot_time)?,
            rx_total: sqlite_integer(sample.net_down_total)?,
            tx_total: sqlite_integer(sample.net_up_total)?,
        };
        let state = match self.nodes.entry(sample.node_id) {
            Entry::Vacant(entry) => {
                entry.insert(NodeState {
                    current,
                    persisted: None,
                });
                return Ok(());
            }
            Entry::Occupied(entry) => entry.into_mut(),
        };
        let previous = std::mem::replace(&mut state.current, current);
        let restart = current.boot_time != previous.boot_time;
        let delta = |total: i64, previous| {
            if restart || total < previous {
                total
            } else {
                total - previous
            }
        };
        let ts = sample.received_at_ms.div_euclid(MINUTE_MS) * MINUTE_MS;
        let entry = self.pending.entry((sample.node_id, ts)).or_default();
        entry.0 += delta(current.rx_total, previous.rx_total) as u128;
        entry.1 += delta(current.tx_total, previous.tx_total) as u128;
        Ok(())
    }

    pub fn remove_node(&mut self, node_id: i64) {
        self.nodes.remove(&node_id);
        self.pending.retain(|&(id, _), _| id != node_id);
    }

    /// 复制待写增量，不改变内存状态。每次仅允许一个批次等待确认。
    pub fn snapshot(&self) -> TrafficBatch {
        TrafficBatch {
            records: self.pending.clone(),
            baselines: self
                .nodes
                .iter()
                .filter(|(_, state)| state.persisted != Some(state.current))
                .map(|(&id, state)| (id, state.current))
                .collect(),
        }
    }

    /// 仅在整个写事务提交后调用，节点删除须与批次写入及确认串行。
    pub fn commit(&mut self, batch: TrafficBatch) {
        for (key, (rx, tx)) in batch.records {
            let entry = self.pending.get_mut(&key).unwrap();
            entry.0 -= rx;
            entry.1 -= tx;
            if *entry == (0, 0) {
                self.pending.remove(&key);
            }
        }
        for (id, baseline) in batch.baselines {
            self.nodes.get_mut(&id).unwrap().persisted = Some(baseline);
        }
    }
}

fn sqlite_integer(value: impl TryInto<i64, Error = std::num::TryFromIntError>) -> Result<i64> {
    value
        .try_into()
        .map_err(|error| Error::ToSqlConversionFailure(Box::new(error)))
}

pub struct TrafficBatch {
    records: Buckets,
    baselines: Vec<(i64, Baseline)>,
}

impl TrafficBatch {
    fn write_records_in_tx(&self, tx: &Transaction<'_>) -> Result<()> {
        if !self.records.is_empty() {
            let mut upsert = tx.prepare_cached(
                "INSERT INTO ext_traffic_records (node_id, ts, in_bytes, out_bytes)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(node_id, ts) DO UPDATE SET
                     in_bytes = in_bytes + excluded.in_bytes,
                     out_bytes = out_bytes + excluded.out_bytes
                 RETURNING in_bytes, out_bytes",
            )?;
            for (&(id, ts), &(rx, tx_bytes)) in &self.records {
                // SQLite 加法溢出会转为 REAL，按 INTEGER 读取可令整个事务回滚。
                upsert.query_row(
                    params![id, ts, sqlite_integer(rx)?, sqlite_integer(tx_bytes)?],
                    |row| {
                        row.get::<_, i64>(0)?;
                        row.get::<_, i64>(1)?;
                        Ok(())
                    },
                )?;
            }
        }
        Ok(())
    }

    pub fn write_in_tx(&self, tx: &Transaction<'_>) -> Result<()> {
        self.write_records_in_tx(tx)?;
        if !self.baselines.is_empty() {
            let mut upsert = tx.prepare_cached(
                "INSERT INTO ext_traffic_baselines (node_id, boot_time, rx_total, tx_total)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(node_id) DO UPDATE SET
                     boot_time = excluded.boot_time, rx_total = excluded.rx_total,
                     tx_total = excluded.tx_total",
            )?;
            for (id, baseline) in &self.baselines {
                upsert.execute(params![
                    id,
                    baseline.boot_time,
                    baseline.rx_total,
                    baseline.tx_total
                ])?;
            }
        }
        Ok(())
    }

    /// 停用前写完已累计的增量，并在同一事务清除扩展基线。
    pub fn flush_before_disable(&self, tx: &Transaction<'_>) -> Result<()> {
        self.write_records_in_tx(tx)?;
        tx.execute("DELETE FROM ext_traffic_baselines", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
