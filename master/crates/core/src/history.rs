use crate::storage::{migrations::MigrationGroup, open_writable, Database, Result};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

mod embedded {
    refinery::embed_migrations!("history-migrations");
}

pub fn migration_group() -> MigrationGroup {
    MigrationGroup::new("schema_migrations_history", embedded::migrations::runner())
}

pub fn check(path: &Path) -> Result<bool> {
    crate::storage::migrations::check(path, &[migration_group()])
}

pub fn migrate(path: &Path) -> Result<()> {
    crate::storage::migrations::apply(&mut open_writable(path)?, &[migration_group()])
}

pub fn validate_path(main: &Path, history: &Path) -> Result<()> {
    fn identity(path: &Path) -> std::io::Result<Option<same_file::Handle>> {
        match same_file::Handle::from_path(path) {
            Ok(handle) => Ok(Some(handle)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn resolved(path: &Path) -> std::io::Result<PathBuf> {
        let absolute = std::path::absolute(path)?;
        let mut ancestor = absolute.as_path();
        let mut resolved = loop {
            match ancestor.canonicalize() {
                Ok(path) => break path,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    ancestor = ancestor.parent().ok_or(error)?;
                }
                Err(error) => return Err(error),
            }
        };
        for part in absolute.strip_prefix(ancestor).unwrap().components() {
            match part {
                std::path::Component::ParentDir => {
                    resolved.pop();
                }
                std::path::Component::CurDir => {}
                other => resolved.push(other),
            }
        }
        Ok(resolved)
    }

    let same = match (identity(main)?, identity(history)?) {
        (Some(main), Some(history)) => main == history,
        _ => {
            let main = resolved(main)?;
            let history = resolved(history)?;
            #[cfg(windows)]
            {
                main.as_os_str()
                    .as_encoded_bytes()
                    .eq_ignore_ascii_case(history.as_os_str().as_encoded_bytes())
            }
            #[cfg(not(windows))]
            {
                main == history
            }
        }
    };
    if same {
        return Err("资源历史库不能与主库使用同一文件".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub node_id: i64,
    pub ts: i64,
    pub cpu: Option<f64>,
    pub mem_used: Option<i64>,
    pub swap_used: Option<i64>,
    pub disk_used: Option<i64>,
    pub process_count: Option<i64>,
    pub net_up_speed: Option<f64>,
    pub net_down_speed: Option<f64>,
    pub tcp_count: Option<i64>,
    pub udp_count: Option<i64>,
}

pub const SERIES_NAMES: [&str; 9] = [
    "cpu",
    "mem_used",
    "swap_used",
    "disk_used",
    "process_count",
    "net_up_speed",
    "net_down_speed",
    "tcp_count",
    "udp_count",
];
pub const RETENTION_MS: i64 = 30 * 86_400_000;
const BATCH_SIZE: i64 = 5_000;
const INSERT: &str = "INSERT OR REPLACE INTO node_metrics
    (node_id, ts, cpu, mem_used, swap_used, disk_used, process_count,
     net_up_speed, net_down_speed, tcp_count, udp_count)
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";
pub const HISTORY_QUERY: &str = "SELECT (ts / ?4) * ?4,
    AVG(cpu), AVG(mem_used), AVG(swap_used), AVG(disk_used), AVG(process_count),
    AVG(net_up_speed), AVG(net_down_speed), AVG(tcp_count), AVG(udp_count)
    FROM node_metrics WHERE node_id = ?1 AND ts >= ?2 AND ts < ?3
    GROUP BY (ts / ?4) * ?4 ORDER BY (ts / ?4) * ?4";
const PUBLIC_DAY_QUERY: &str = "SELECT ts, cpu, mem_used, swap_used, disk_used, process_count,
    net_up_speed, net_down_speed, tcp_count, udp_count FROM node_metrics
    WHERE node_id = ?1 AND ts >= ?2 AND ts < ?3 ORDER BY ts";
const PUBLIC_BUCKET_MS: i64 = 5 * 60_000;
const NETWORK_THRESHOLD: f64 = 5_120.0;

#[derive(Clone, Copy, Debug)]
pub enum Range {
    Day1,
    Day7,
    Day30,
}

impl Range {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "1d" => Some(Self::Day1),
            "7d" => Some(Self::Day7),
            "30d" => Some(Self::Day30),
            _ => None,
        }
    }
    pub fn duration_ms(self) -> i64 {
        match self {
            Self::Day1 => 86_400_000,
            Self::Day7 => 7 * 86_400_000,
            Self::Day30 => RETENTION_MS,
        }
    }
    pub fn bucket_ms(self) -> i64 {
        match self {
            Self::Day1 => 300_000,
            Self::Day7 => 30 * 60_000,
            Self::Day30 => 2 * 60 * 60_000,
        }
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Series {
    pub t: Vec<i64>,
    pub d: Vec<Option<f64>>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct History {
    pub series: BTreeMap<&'static str, Series>,
}

pub struct Store {
    database: Database,
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        Some((values[middle - 1] + values[middle]) / 2.0)
    } else {
        Some(values[middle])
    }
}

fn append_public_bucket(
    series: &mut BTreeMap<&'static str, Series>,
    time: i64,
    values: &mut [Vec<f64>; 9],
) {
    for (index, name) in SERIES_NAMES.iter().enumerate() {
        let bucket = &mut values[index];
        let mut value = median(bucket);
        if (index == 5 || index == 6) && value.is_some_and(|v| v > NETWORK_THRESHOLD) {
            bucket.retain(|v| *v > NETWORK_THRESHOLD);
            value = median(bucket);
        }
        let item = series.get_mut(name).unwrap();
        item.t.push(time);
        item.d.push(value);
        bucket.clear();
    }
}

impl Store {
    pub fn open(path: PathBuf) -> Result<Self> {
        migrate(&path)?;
        Ok(Self {
            database: Database::open(path)?,
        })
    }

    pub async fn write(&self, records: Vec<Record>) -> Result<()> {
        self.database
            .write(move |tx| {
                let mut statement = tx.prepare(INSERT)?;
                for record in records {
                    statement.execute(params![
                        record.node_id,
                        record.ts,
                        record.cpu,
                        record.mem_used,
                        record.swap_used,
                        record.disk_used,
                        record.process_count,
                        record.net_up_speed,
                        record.net_down_speed,
                        record.tcp_count,
                        record.udp_count
                    ])?;
                }
                Ok(())
            })
            .await
    }

    pub async fn query(&self, node_id: i64, range: Range, now_ms: i64) -> Result<History> {
        self.database
            .read(move |connection| {
                let mut series: BTreeMap<_, _> = SERIES_NAMES
                    .into_iter()
                    .map(|name| {
                        (
                            name,
                            Series {
                                t: Vec::new(),
                                d: Vec::new(),
                            },
                        )
                    })
                    .collect();
                let mut query = connection.prepare(HISTORY_QUERY)?;
                let mut rows = query.query(params![
                    node_id,
                    now_ms - range.duration_ms(),
                    now_ms,
                    range.bucket_ms()
                ])?;
                while let Some(row) = rows.next()? {
                    let time: i64 = row.get(0)?;
                    for (index, name) in SERIES_NAMES.iter().enumerate() {
                        let item = series.get_mut(name).unwrap();
                        item.t.push(time);
                        item.d.push(row.get(index + 1)?);
                    }
                }
                Ok(History { series })
            })
            .await
    }

    pub async fn query_public_day(&self, node_id: i64, now_ms: i64) -> Result<History> {
        self.database
            .read(move |connection| {
                let mut series: BTreeMap<_, _> = SERIES_NAMES
                    .into_iter()
                    .map(|name| {
                        (
                            name,
                            Series {
                                t: Vec::new(),
                                d: Vec::new(),
                            },
                        )
                    })
                    .collect();
                let mut query = connection.prepare(PUBLIC_DAY_QUERY)?;
                let mut rows =
                    query.query(params![node_id, now_ms - Range::Day1.duration_ms(), now_ms])?;
                let mut time = None;
                let mut values: [Vec<f64>; 9] = std::array::from_fn(|_| Vec::new());
                while let Some(row) = rows.next()? {
                    let ts: i64 = row.get(0)?;
                    let bucket = ts / PUBLIC_BUCKET_MS * PUBLIC_BUCKET_MS;
                    if let Some(previous) = time {
                        if previous != bucket {
                            append_public_bucket(&mut series, previous, &mut values);
                        }
                    }
                    time = Some(bucket);
                    for (index, column) in values.iter_mut().enumerate() {
                        if let Some(value) = row.get::<_, Option<f64>>(index + 1)? {
                            column.push(value);
                        }
                    }
                }
                if let Some(time) = time {
                    append_public_bucket(&mut series, time, &mut values);
                }
                Ok(History { series })
            })
            .await
    }

    pub async fn delete_node(&self, id: i64, stopped: impl Fn() -> bool) -> Result<()> {
        self.delete_before(id, i64::MAX, stopped).await
    }

    async fn delete_before(&self, id: i64, before: i64, stopped: impl Fn() -> bool) -> Result<()> {
        while !stopped() {
            let removed = self.database.write(move |tx| {
                Ok(tx.execute("DELETE FROM node_metrics WHERE node_id = ?1 AND ts IN (
                    SELECT ts FROM node_metrics WHERE node_id = ?1 AND ts < ?2 ORDER BY ts LIMIT ?3)",
                    params![id, before, BATCH_SIZE])?)
            }).await?;
            if removed < BATCH_SIZE as usize {
                break;
            }
        }
        Ok(())
    }

    pub async fn cleanup(
        &self,
        main: &Database,
        now_ms: i64,
        stopped: impl Fn() -> bool,
    ) -> Result<()> {
        let mut previous = 0;
        while !stopped() {
            let next: Option<i64> = self.database.read(move |connection| {
                Ok(connection.query_row("SELECT node_id FROM node_metrics WHERE node_id > ?1 ORDER BY node_id LIMIT 1", [previous], |row| row.get(0)).optional()?)
            }).await?;
            let Some(id) = next else {
                break;
            };
            let exists: bool = main
                .read(move |connection| {
                    Ok(connection.query_row(
                        "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)",
                        [id],
                        |row| row.get(0),
                    )?)
                })
                .await?;
            self.delete_before(
                id,
                if exists {
                    now_ms - RETENTION_MS
                } else {
                    i64::MAX
                },
                &stopped,
            )
            .await?;
            previous = id;
        }
        Ok(())
    }

    pub async fn vacuum(&self, stopped: impl Fn() -> bool + Send + 'static) -> Result<()> {
        self.database.vacuum_until(stopped).await
    }

    pub async fn close(self) -> Result<()> {
        self.database.close().await
    }
}

#[cfg(test)]
mod tests;
