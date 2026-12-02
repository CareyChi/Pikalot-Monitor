use crate::storage::{Database, Result};
use rusqlite::params;
use serde::Serialize;
use std::net::IpAddr;

const RECORDS_BY_IP: &str =
    "SELECT block_identifier, count, last_blocked_at FROM waf_records WHERE ip = ?1";
const LIST_RECORDS: &str =
    "SELECT ip, count, last_reason, block_identifier, last_blocked_at FROM waf_records
     WHERE last_blocked_at >= ?1 ORDER BY last_blocked_at DESC LIMIT ?2 OFFSET ?3";
const COUNT_RECORDS: &str = "SELECT count(*) FROM waf_records WHERE last_blocked_at >= ?1";
const DELETE_BY_IP: &str = "DELETE FROM waf_records WHERE ip = ?1";

#[derive(Serialize)]
pub struct Record {
    pub ip: String,
    pub count: i64,
    pub last_reason: String,
    pub block_identifier: String,
    pub last_blocked_at: i64,
}

#[derive(Serialize)]
pub struct RecordPage {
    pub total: i64,
    pub items: Vec<Record>,
}

pub async fn list_records(database: &Database, limit: i64, offset: i64) -> Result<RecordPage> {
    database
        .read(move |connection| {
            let transaction = connection.unchecked_transaction()?;
            // 时间下界覆盖全部记录，分页与总数均使用时间索引。
            let total = transaction.query_row(COUNT_RECORDS, [i64::MIN], |row| row.get(0))?;
            let items = {
                let mut statement = transaction.prepare(LIST_RECORDS)?;
                let rows = statement.query_map(params![i64::MIN, limit, offset], |row| {
                    Ok(Record {
                        ip: row.get(0)?,
                        count: row.get(1)?,
                        last_reason: row.get(2)?,
                        block_identifier: row.get(3)?,
                        last_blocked_at: row.get(4)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            transaction.commit()?;
            Ok(RecordPage { total, items })
        })
        .await
}

pub async fn block_ips(database: &Database, ips: Vec<IpAddr>, now_ms: i64) -> Result<()> {
    database
        .write(move |transaction| {
            let mut statement = transaction.prepare(
                "INSERT INTO waf_records (ip, block_identifier, last_reason, last_blocked_at)
                 VALUES (?1, 'manual', 'manual', ?2)
                 ON CONFLICT (ip, block_identifier) DO UPDATE SET
                    last_blocked_at = max(last_blocked_at, excluded.last_blocked_at)",
            )?;
            for ip in ips {
                statement.execute(params![ip.to_string(), now_ms])?;
            }
            Ok(())
        })
        .await
}

pub async fn unblock_ips(database: &Database, ips: Vec<IpAddr>) -> Result<()> {
    database
        .write(move |transaction| {
            let mut statement = transaction.prepare(DELETE_BY_IP)?;
            for ip in ips {
                statement.execute([ip.to_string()])?;
            }
            Ok(())
        })
        .await
}

pub enum Failure {
    Login(Option<i64>),
    OAuth(Option<i64>),
    Token,
    Agent,
}

pub async fn record_failure(
    database: &Database,
    ip: &str,
    failure: Failure,
    now_ms: i64,
) -> Result<()> {
    let (identifier, reason) = match failure {
        Failure::Login(Some(id)) => (format!("user:{id}"), "login_failed"),
        Failure::Login(None) => ("unknown_user".into(), "login_failed"),
        Failure::OAuth(Some(id)) => (format!("user:{id}"), "oauth2_failed"),
        Failure::OAuth(None) => ("unknown_user".into(), "oauth2_failed"),
        Failure::Token => ("token".into(), "token_invalid"),
        Failure::Agent => ("agent".into(), "agent_auth_failed"),
    };
    let ip = ip.to_owned();
    database
        .write(move |transaction| {
            transaction.execute(
                "INSERT INTO waf_records (ip, block_identifier, count, last_reason, last_blocked_at)
                 VALUES (?1, ?2, 1, ?3, ?4)
                 ON CONFLICT (ip, block_identifier) DO UPDATE SET
                    count = count + (count < 9223372036854775807),
                    last_reason = excluded.last_reason,
                    last_blocked_at = max(last_blocked_at, excluded.last_blocked_at)",
                params![ip, identifier, reason, now_ms],
            )?;
            Ok(())
        })
        .await
}

pub async fn is_blocked(database: &Database, ip: &str, now_ms: i64) -> Result<bool> {
    let ip = ip.to_owned();
    database
        .read(move |connection| {
            let mut statement = connection.prepare(RECORDS_BY_IP)?;
            let mut rows = statement.query([ip])?;
            let mut total = 0u128;
            let mut latest = None::<i64>;
            while let Some(row) = rows.next()? {
                if row.get::<_, String>(0)? == "manual" {
                    return Ok(true);
                }
                let count = u128::try_from(row.get::<_, i64>(1)?)?;
                total = total.saturating_add(count);
                let recorded_at = row.get::<_, i64>(2)?;
                latest = Some(latest.map_or(recorded_at, |time| time.max(recorded_at)));
            }

            Ok(latest.is_some_and(|time| {
                // 比较经过时间，避免截止时间超出 i64 时间戳范围。
                let elapsed_ms = i128::from(now_ms) - i128::from(time);
                let duration_ms = total.saturating_pow(4).max(3).saturating_mul(1_000);
                elapsed_ms < 0 || (elapsed_ms as u128) < duration_ms
            }))
        })
        .await
}

pub async fn clear_login(database: &Database, ip: &str, user_id: i64) -> Result<()> {
    let ip = ip.to_owned();
    let identifier = format!("user:{user_id}");
    database
        .write(move |transaction| {
            transaction.execute(
                "DELETE FROM waf_records WHERE ip = ?1 AND block_identifier IN (?2, 'unknown_user')",
                params![ip, identifier],
            )?;
            Ok(())
        })
        .await
}

pub async fn clear_token(database: &Database, ip: &str) -> Result<()> {
    let lookup_ip = ip.to_owned();
    let exists = database
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM waf_records WHERE ip = ?1 AND block_identifier = 'token')",
                [lookup_ip],
                |row| row.get::<_, bool>(0),
            )?)
        })
        .await?;
    if exists {
        let ip = ip.to_owned();
        database
            .write(move |transaction| {
                transaction.execute(
                    "DELETE FROM waf_records WHERE ip = ?1 AND block_identifier = 'token'",
                    [ip],
                )?;
                Ok(())
            })
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

    async fn setup() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let database = Database::open(dir.path().join("test.db")).unwrap();
        database.migrate(vec![migrations::core()]).await.unwrap();
        (dir, database)
    }

    #[tokio::test]
    async fn block_uses_total_count_and_latest_timestamp() {
        let (_dir, db) = setup().await;
        let ip = "192.0.2.1";
        assert!(!is_blocked(&db, ip, 1_000).await.unwrap());
        record_failure(&db, ip, Failure::Token, 1_000)
            .await
            .unwrap();
        assert!(is_blocked(&db, ip, 3_999).await.unwrap());
        assert!(!is_blocked(&db, ip, 4_000).await.unwrap());

        record_failure(&db, ip, Failure::Agent, 4_000)
            .await
            .unwrap();
        record_failure(&db, ip, Failure::Token, 5_000)
            .await
            .unwrap();
        assert!(is_blocked(&db, ip, 85_999).await.unwrap());
        assert!(!is_blocked(&db, ip, 86_000).await.unwrap());
        assert!(!is_blocked(&db, "192.0.2.2", 5_000).await.unwrap());
    }

    #[tokio::test]
    async fn huge_counts_and_timestamps_do_not_wrap_and_manual_records_always_block() {
        let (_dir, db) = setup().await;
        db.write(|tx| {
            tx.execute(
                "INSERT INTO waf_records VALUES
                 ('192.0.2.1', 'token', ?1, 'token_invalid', ?2),
                 ('192.0.2.1', 'agent', ?1, 'agent_auth_failed', ?2),
                 ('192.0.2.2', 'manual', 0, 'manual', ?2),
                 ('192.0.2.3', 'token', 1, 'token_invalid', ?1)",
                params![i64::MAX, i64::MIN],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        record_failure(&db, "192.0.2.1", Failure::Token, i64::MIN + 1)
            .await
            .unwrap();
        assert!(is_blocked(&db, "192.0.2.1", i64::MAX).await.unwrap());
        assert!(is_blocked(&db, "192.0.2.2", i64::MAX).await.unwrap());
        assert!(is_blocked(&db, "192.0.2.3", i64::MAX).await.unwrap());
    }

    #[tokio::test]
    async fn block_query_uses_primary_key_prefix_without_scan() {
        let (_dir, db) = setup().await;
        let plan = db
            .read(|conn| {
                let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {RECORDS_BY_IP}"))?;
                let details = statement.query_map(["192.0.2.1"], |row| row.get::<_, String>(3))?;
                Ok(details.collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await
            .unwrap();
        assert!(
            plan.iter()
                .any(|line| line.contains("SEARCH waf_records") && line.contains("(ip=?)")),
            "{plan:?}"
        );
        assert!(plan.iter().all(|line| !line.contains("SCAN")), "{plan:?}");
    }

    #[tokio::test]
    async fn page_and_total_use_timestamp_index_without_scan() {
        let (_dir, db) = setup().await;
        db.read(|connection| {
            for (sql, bindings) in [
                (LIST_RECORDS, vec![i64::MIN, 25, 0]),
                (COUNT_RECORDS, vec![i64::MIN]),
            ] {
                let mut statement = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let details = statement.query_map(rusqlite::params_from_iter(bindings), |row| {
                    row.get::<_, String>(3)
                })?;
                let plan = details.collect::<rusqlite::Result<Vec<_>>>()?;
                assert!(
                    plan.iter().any(|line| {
                        line.contains("SEARCH waf_records")
                            && line.contains("idx_waf_records_last_blocked_at")
                    }),
                    "{plan:?}"
                );
                assert!(plan.iter().all(|line| !line.contains("SCAN")), "{plan:?}");
            }
            Ok(())
        })
        .await
        .unwrap();
    }
}
