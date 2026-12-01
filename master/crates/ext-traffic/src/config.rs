use crate::{current_period_measurement, current_period_start, Direction};
use rusqlite::{params, types::Type, Connection, OptionalExtension, Result, Transaction};

#[derive(Debug, PartialEq, Eq)]
pub struct Config {
    pub quota_bytes: Option<i64>,
    pub direction: Direction,
    pub reset_day: u8,
    pub expires_on: Option<String>,
    pub count_from: i64,
}

pub struct Calibration {
    pub used_bytes: i64,
    pub measured_bytes: i64,
    pub period_start: String,
}

pub struct Usage {
    pub used_bytes: Option<u64>,
    pub period_start: String,
    pub calibration: Option<Calibration>,
}

pub fn load_config(conn: &Connection, id: i64) -> Result<Option<Config>> {
    conn.query_row(
        "SELECT quota_bytes, direction, reset_day, expires_on, count_from
         FROM ext_traffic_config WHERE node_id = ?1",
        [id],
        |row| {
            let direction: String = row.get(1)?;
            let direction = Direction::parse(&direction).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(1, "direction".into(), Type::Text)
            })?;
            Ok(Config {
                quota_bytes: row.get(0)?,
                direction,
                reset_day: row.get(2)?,
                expires_on: row.get(3)?,
                count_from: row.get(4)?,
            })
        },
    )
    .optional()
}

pub fn save_config(tx: &Transaction<'_>, id: i64, config: &Config) -> Result<()> {
    tx.execute(
        "INSERT INTO ext_traffic_config
             (node_id, quota_bytes, direction, reset_day, expires_on, count_from)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(node_id) DO UPDATE SET quota_bytes = excluded.quota_bytes,
             direction = excluded.direction, reset_day = excluded.reset_day,
             expires_on = excluded.expires_on, count_from = excluded.count_from",
        params![
            id,
            config.quota_bytes,
            config.direction.as_str(),
            config.reset_day,
            config.expires_on,
            config.count_from
        ],
    )?;
    tx.execute("DELETE FROM ext_traffic_retention WHERE node_id = ?1", [id])?;
    Ok(())
}

pub fn delete_config(tx: &Transaction<'_>, id: i64) -> Result<()> {
    // 删除展示配置后仍会记录流量，清理需要沿用原重置日。
    tx.execute(
        "INSERT INTO ext_traffic_retention (node_id, reset_day)
         SELECT node_id, reset_day FROM ext_traffic_config WHERE node_id = ?1",
        [id],
    )?;
    tx.execute("DELETE FROM ext_traffic_config WHERE node_id = ?1", [id])?;
    clear_calibration(tx, id)
}

fn measurement(
    conn: &Connection,
    id: i64,
    now: i64,
    config: &Config,
) -> Result<(String, Option<i64>)> {
    let start = current_period_start(conn, now, config.reset_day)?;
    let date = conn.query_row(
        "SELECT date(?1, 'unixepoch', '+8 hours')",
        [start / 1000],
        |row| row.get(0),
    )?;
    // 展示与校准都以已写入的分钟记录为准，待刷盘增量写入后才计入。
    let measured = current_period_measurement(
        conn,
        id,
        now,
        config.reset_day,
        config.count_from,
        config.direction,
    )?;
    Ok((date, measured))
}

pub fn usage(conn: &Connection, id: i64, now: i64, config: &Config) -> Result<Usage> {
    let (period_start, measured) = measurement(conn, id, now, config)?;
    let calibration = conn
        .query_row(
            "SELECT entered_used_bytes, measured_bytes FROM ext_traffic_calibrations
             WHERE node_id = ?1 AND period_start = ?2",
            params![id, period_start],
            |row| {
                Ok(Calibration {
                    used_bytes: row.get(0)?,
                    measured_bytes: row.get(1)?,
                    period_start: period_start.clone(),
                })
            },
        )
        .optional()?;
    let used_bytes = match &calibration {
        Some(value) => Some(
            (i128::from(value.used_bytes) + i128::from(measured.unwrap_or(0))
                - i128::from(value.measured_bytes))
            .max(0) as u64,
        ),
        None => measured.map(|value| value as u64),
    };
    Ok(Usage {
        used_bytes,
        period_start,
        calibration,
    })
}

pub fn save_calibration(
    tx: &Transaction<'_>,
    id: i64,
    now: i64,
    config: &Config,
    used_bytes: i64,
) -> Result<()> {
    let (start, measured) = measurement(tx, id, now, config)?;
    tx.execute(
        "INSERT INTO ext_traffic_calibrations
             (node_id, entered_used_bytes, measured_bytes, period_start)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(node_id) DO UPDATE SET entered_used_bytes = excluded.entered_used_bytes,
             measured_bytes = excluded.measured_bytes, period_start = excluded.period_start",
        params![id, used_bytes, measured.unwrap_or(0), start],
    )?;
    Ok(())
}

pub fn clear_calibration(tx: &Transaction<'_>, id: i64) -> Result<()> {
    tx.execute(
        "DELETE FROM ext_traffic_calibrations WHERE node_id = ?1",
        [id],
    )?;
    Ok(())
}
