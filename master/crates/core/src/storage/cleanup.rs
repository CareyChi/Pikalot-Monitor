use super::{Database, Result};
use rusqlite::{params, ErrorCode, OptionalExtension, Transaction};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const DAY_MS: i64 = 86_400_000;
const BATCH_SIZE: u16 = 5_000;

const PROBE_BEFORE: &str = "DELETE FROM probe_records WHERE (node_id, ts, service_id) IN (
    SELECT node_id, ts, service_id FROM probe_records WHERE node_id = ?1 AND ts < ?2
    ORDER BY ts, service_id LIMIT ?3
)";
const PROBE_NODE: &str = "DELETE FROM probe_records WHERE (node_id, ts, service_id) IN (
    SELECT node_id, ts, service_id FROM probe_records WHERE node_id = ?1
    ORDER BY ts, service_id LIMIT ?2
)";
const PROBE_SERVICE: &str = "DELETE FROM probe_records WHERE (node_id, ts, service_id) IN (
    SELECT node_id, ts, service_id FROM probe_records INDEXED BY idx_probe_service
    WHERE service_id = ?1 ORDER BY node_id, ts LIMIT ?2
)";
const NEXT_PROBE_NODE: &str =
    "SELECT node_id FROM probe_records WHERE node_id > ?1 ORDER BY node_id LIMIT 1";
const NEXT_PROBE_SERVICE: &str = "SELECT service_id FROM probe_records INDEXED BY idx_probe_service
    WHERE service_id > ?1 ORDER BY service_id LIMIT 1";

#[derive(Clone, Copy)]
enum Expired {
    Sessions(i64),
    WafRecords(i64),
    TransferRecords { node_id: i64, before: i64, now: i64 },
    ProbeBefore { node_id: i64, before: i64 },
    ProbeNode(i64),
    ProbeService(i64),
}

impl Expired {
    fn delete_batch(self, transaction: &Transaction<'_>) -> Result<usize> {
        let removed = match self {
            Self::Sessions(now) => transaction.execute(
                "DELETE FROM sessions WHERE rowid IN (
                    SELECT rowid FROM sessions WHERE expires_at <= ?1 ORDER BY expires_at LIMIT ?2
                )",
                params![now, BATCH_SIZE],
            ),
            Self::WafRecords(before) => transaction.execute(
                "DELETE FROM waf_records WHERE rowid IN (
                    SELECT rowid FROM waf_records WHERE last_blocked_at < ?1
                    ORDER BY last_blocked_at LIMIT ?2
                )",
                params![before, BATCH_SIZE],
            ),
            Self::TransferRecords {
                node_id,
                before,
                now,
            } => {
                let before = crate::alert::retention_start(transaction, node_id, now, before)?;
                transaction.execute(
                    "DELETE FROM transfer_records WHERE node_id = ?1 AND ts IN (
                        SELECT ts FROM transfer_records WHERE node_id = ?1 AND ts < ?2
                        ORDER BY ts LIMIT ?3
                    )",
                    params![node_id, before, BATCH_SIZE],
                )
            }
            Self::ProbeBefore { node_id, before } => {
                transaction.execute(PROBE_BEFORE, params![node_id, before, BATCH_SIZE])
            }
            Self::ProbeNode(node_id) => {
                transaction.execute(PROBE_NODE, params![node_id, BATCH_SIZE])
            }
            Self::ProbeService(service_id) => {
                transaction.execute(PROBE_SERVICE, params![service_id, BATCH_SIZE])
            }
        };
        Ok(removed?)
    }
}

impl Database {
    /// 供主控启动时与本机时间 03:30 的后台任务调用。时钟返回 UTC 毫秒。
    pub async fn cleanup_p1(&self, now_ms: impl FnOnce() -> i64) -> Result<()> {
        let now = now_ms();
        self.cleanup_p1_until(|| now, || false).await?;
        self.cleanup_probes_until(now, || false).await
    }

    /// 定时清理收到停机信号后，在当前批次提交后停止。
    pub async fn cleanup_p1_until(
        &self,
        now_ms: impl FnOnce() -> i64,
        stopped: impl Fn() -> bool + Clone + Send + Sync + 'static,
    ) -> Result<()> {
        let now = now_ms();
        self.delete_expired(Expired::Sessions(now), &stopped)
            .await?;
        self.delete_expired(Expired::WafRecords(now - 90 * DAY_MS), &stopped)
            .await?;

        let before = now - 30 * DAY_MS;
        let mut last_id = 0;
        while !stopped() {
            let next_id = self
                .read(move |connection| {
                    Ok(connection
                        .query_row(
                            "SELECT id FROM nodes WHERE id > ?1 ORDER BY id LIMIT 1",
                            [last_id],
                            |row| row.get(0),
                        )
                        .optional()?)
                })
                .await?;
            let Some(node_id) = next_id else { break };
            self.delete_expired(
                Expired::TransferRecords {
                    node_id,
                    before,
                    now,
                },
                &stopped,
            )
            .await?;
            last_id = node_id;
        }
        Ok(())
    }

    /// 启动时和每日维护时，通过索引逐个定位有记录的节点和服务。
    pub async fn cleanup_probes_until(
        &self,
        now_ms: i64,
        stopped: impl Fn() -> bool + Clone + Send + Sync + 'static,
    ) -> Result<()> {
        // 节点与服务 ID 不复用。删除中断时，剩余记录仍可在下次维护时找到。
        for (by_node, next_sql, exists_sql) in [
            (
                true,
                NEXT_PROBE_NODE,
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)",
            ),
            (
                false,
                NEXT_PROBE_SERVICE,
                "SELECT EXISTS(SELECT 1 FROM services WHERE id = ?1)",
            ),
        ] {
            let mut last_id = 0;
            while !stopped() {
                let next = self
                    .read(move |connection| {
                        let id = connection
                            .query_row(next_sql, [last_id], |row| row.get(0))
                            .optional()?;
                        if let Some(id) = id {
                            let exists: bool =
                                connection.query_row(exists_sql, [id], |row| row.get(0))?;
                            return Ok(Some((id, exists)));
                        }
                        Ok(None)
                    })
                    .await?;
                let Some((id, exists)) = next else { break };
                let expired = match (by_node, exists) {
                    (true, true) => Some(Expired::ProbeBefore {
                        node_id: id,
                        before: now_ms - 30 * DAY_MS,
                    }),
                    (true, false) => Some(Expired::ProbeNode(id)),
                    (false, false) => Some(Expired::ProbeService(id)),
                    (false, true) => None,
                };
                if let Some(expired) = expired {
                    self.delete_expired(expired, &stopped).await?;
                }
                last_id = id;
            }
        }
        Ok(())
    }

    async fn delete_expired(
        &self,
        expired: Expired,
        stopped: &(impl Fn() -> bool + Clone + Send + Sync + 'static),
    ) -> Result<()> {
        while !stopped() {
            let stopped = stopped.clone();
            let removed = self
                .write(move |transaction| {
                    if stopped() {
                        return Ok(0);
                    }
                    expired.delete_batch(transaction)
                })
                .await?;
            if removed < usize::from(BATCH_SIZE) {
                break;
            }
        }
        Ok(())
    }

    /// 供主控在每周日 04:00 回收超期记录释放的空间。
    pub async fn vacuum(&self) -> Result<()> {
        self.vacuum_until(|| false).await
    }

    /// 停机时跳过队列中的 VACUUM，或中断正在执行的 VACUUM。
    pub async fn vacuum_until(&self, stopped: impl Fn() -> bool + Send + 'static) -> Result<()> {
        self.call_writer(move |connection| {
            if stopped() {
                return Ok(());
            }
            let interrupted = Arc::new(AtomicBool::new(false));
            let callback_interrupted = interrupted.clone();
            // 只在本次 VACUUM 内安装回调，写队列中的其他事务不受影响。
            connection.progress_handler(
                1000,
                Some(move || stopped() && !callback_interrupted.swap(true, Ordering::Relaxed)),
            )?;
            let result = connection.execute_batch("VACUUM");
            connection.progress_handler(0, None::<fn() -> bool>)?;
            match result {
                Err(error)
                    if error.sqlite_error_code() == Some(ErrorCode::OperationInterrupted)
                        && interrupted.load(Ordering::Relaxed) =>
                {
                    Ok(())
                }
                result => Ok(result?),
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{
        tests::{migrated_database, TEST_NODE, TEST_USER},
        MAIN_DB_FILENAME,
    };
    use std::{future::Future, task::Context, time::Duration};

    fn probe_plan(
        connection: &rusqlite::Connection,
        sql: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Vec<String> {
        connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(args, |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[tokio::test]
    async fn probe_cleanup_resumes_after_reopen_and_preserves_live_history() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let connection = migrated_database(&path);
        connection
            .execute_batch(&format!("{TEST_USER}; {TEST_NODE};"))
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO nodes(uuid, owner_id, name) VALUES ('fixture-2', 1, 'fixture');
             INSERT INTO services(owner_id, name, target, server_ids, created_at, updated_at)
             VALUES (1, 'keep', 'example.com', '[1,2]', 0, 0),
                    (1, 'delete', 'example.com', '[]', 0, 0);",
            )
            .unwrap();
        let cutoff = 70 * DAY_MS;
        connection
            .execute(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n + 1 FROM seq WHERE n < ?1)
             INSERT INTO probe_records
             SELECT 1, ?2-n, 1, 1.0 FROM seq UNION ALL
             SELECT 1, ?2+n, 2, 1.0 FROM seq UNION ALL
             SELECT 2, ?2+n, 1, 1.0 FROM seq UNION ALL
             SELECT 1, ?2, 1, 1.0 UNION ALL SELECT 1, ?2+1, 1, 1.0",
                params![BATCH_SIZE + 2, cutoff],
            )
            .unwrap();
        connection
            .execute_batch("DELETE FROM services WHERE id = 2; DELETE FROM nodes WHERE id = 2;")
            .unwrap();
        drop(connection);

        let database = Database::open(path.clone()).unwrap();
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        database
            .call_writer(move |connection| {
                let mut batches = 0;
                connection.commit_hook(Some(move || {
                    batches += 1;
                    // 超期记录和已删除节点各两批，随后提交服务清空的第一批。
                    if batches == 5 {
                        flag.store(true, Ordering::Relaxed);
                    }
                    false
                }))?;
                Ok(())
            })
            .await
            .unwrap();
        database
            .cleanup_probes_until(cutoff + 30 * DAY_MS, move || {
                stopped.load(Ordering::Relaxed)
            })
            .await
            .unwrap();
        let count = database
            .read(|connection| {
                Ok(connection.query_row(
                    "SELECT count(*) FROM probe_records WHERE service_id = 2",
                    [],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(count, 2);
        database.close().await.unwrap();

        let database = Database::open(path.clone()).unwrap();
        database
            .cleanup_probes_until(cutoff + 30 * DAY_MS, || false)
            .await
            .unwrap();
        database.close().await.unwrap();
        let connection = rusqlite::Connection::open(path).unwrap();
        let mut query = connection
            .prepare("SELECT node_id, ts, service_id FROM probe_records ORDER BY ts")
            .unwrap();
        let rows = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(rows, [(1, cutoff, 1), (1, cutoff + 1, 1)]);
        let coverage: String = connection
            .query_row("SELECT server_ids FROM services WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(coverage, "[1,2]");
    }

    #[test]
    fn probe_cleanup_uses_indexed_searches() {
        let directory = tempfile::tempdir().unwrap();
        let connection = migrated_database(&directory.path().join(MAIN_DB_FILENAME));
        for (sql, args) in [
            (
                PROBE_BEFORE,
                &[&1 as &dyn rusqlite::ToSql, &0, &BATCH_SIZE][..],
            ),
            (PROBE_NODE, &[&1 as &dyn rusqlite::ToSql, &BATCH_SIZE][..]),
            (
                PROBE_SERVICE,
                &[&1 as &dyn rusqlite::ToSql, &BATCH_SIZE][..],
            ),
            (NEXT_PROBE_NODE, &[&0 as &dyn rusqlite::ToSql][..]),
            (NEXT_PROBE_SERVICE, &[&0 as &dyn rusqlite::ToSql][..]),
        ] {
            let plan = probe_plan(&connection, sql, args);
            assert!(
                plan.iter()
                    .any(|step| step.contains("SEARCH probe_records")),
                "{plan:?}"
            );
            assert!(
                !plan.iter().any(|step| step.contains("SCAN probe_records")),
                "{plan:?}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "M03 参考规模取证"]
    async fn measure_probe_reference_scale() {
        use std::time::Instant;

        const REFERENCE_ROWS: i64 = 25 * 20 * 30 * 24 * 60;
        const MINUTE_MS: i64 = 60_000;
        const START_MS: i64 = 1_800_000_000_000;
        let rows = std::env::var("PIKALOT_PROBE_MEASURE_ROWS")
            .map_or(REFERENCE_ROWS, |value| value.parse::<i64>().unwrap());
        assert!((1..=REFERENCE_ROWS).contains(&rows));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let mut connection = migrated_database(&path);
        connection.execute(TEST_USER, []).unwrap();
        connection.execute_batch(
            "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<25)
             INSERT INTO nodes(id, uuid, owner_id, name) SELECT n, printf('fixture-%d', n), 1, 'fixture' FROM seq;
             WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<20)
             INSERT INTO services(id, owner_id, name, target, hidden_for_guest, created_at, updated_at)
             SELECT n, 1, 'fixture', 'example.com', n%2, 0, 0 FROM seq;"
        ).unwrap();
        let started = Instant::now();
        for offset in (0..rows).step_by(50_000) {
            connection.execute(
                "WITH RECURSIVE seq(n) AS (SELECT ?1 UNION ALL SELECT n+1 FROM seq WHERE n+1<?2)
                 INSERT INTO probe_records
                 SELECT n/20%25+1, ?3+n/500*60000, n%20+1, (n%2500)/10.0 FROM seq",
                params![offset, (offset+50_000).min(rows), START_MS],
            ).unwrap();
        }
        connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len();
        println!(
            "write rows={rows} bytes={bytes} elapsed={:?}",
            started.elapsed()
        );

        let end = START_MS + ((rows - 1) / 500 + 1) * MINUTE_MS;
        let history = "SELECT p.ts, p.service_id, p.latency_ms FROM probe_records p
            JOIN services s ON s.id = p.service_id
            WHERE p.node_id = ?1 AND p.ts >= ?2 AND p.ts < ?3
            AND (?4 OR NOT s.hidden_for_guest) ORDER BY p.ts, p.service_id";
        for (api, days, include_hidden) in [
            ("API03", 1, false),
            ("API21", 1, true),
            ("API21", 7, true),
            ("API21", 30, true),
        ] {
            let args: &[&dyn rusqlite::ToSql] =
                &[&1, &(end - days * DAY_MS), &end, &include_hidden];
            let plan = probe_plan(&connection, history, args);
            let started = Instant::now();
            let mut statement = connection.prepare(history).unwrap();
            let mut results = statement.query(args).unwrap();
            let mut count = 0;
            while let Some(row) = results.next().unwrap() {
                std::hint::black_box((
                    row.get::<_, i64>(0).unwrap(),
                    row.get::<_, i64>(1).unwrap(),
                    row.get::<_, f64>(2).unwrap(),
                ));
                count += 1;
            }
            println!(
                "{api} {days}d plan={plan:?} rows={count} elapsed={:?}",
                started.elapsed()
            );
        }

        for (label, sql, args) in [
            (
                "next node",
                NEXT_PROBE_NODE,
                &[&0 as &dyn rusqlite::ToSql][..],
            ),
            (
                "next service",
                NEXT_PROBE_SERVICE,
                &[&0 as &dyn rusqlite::ToSql][..],
            ),
            (
                "retention",
                PROBE_BEFORE,
                &[
                    &1 as &dyn rusqlite::ToSql,
                    &(START_MS + DAY_MS),
                    &BATCH_SIZE,
                ][..],
            ),
            (
                "deleted node",
                PROBE_NODE,
                &[&2 as &dyn rusqlite::ToSql, &BATCH_SIZE][..],
            ),
            (
                "deleted service",
                PROBE_SERVICE,
                &[&1 as &dyn rusqlite::ToSql, &BATCH_SIZE][..],
            ),
        ] {
            let plan = probe_plan(&connection, sql, args);
            let started = Instant::now();
            let count = if sql.starts_with("DELETE") {
                let transaction = connection.transaction().unwrap();
                let count = transaction.execute(sql, args).unwrap();
                transaction.commit().unwrap();
                count
            } else {
                usize::from(
                    connection
                        .query_row(sql, args, |row| row.get::<_, i64>(0))
                        .optional()
                        .unwrap()
                        .is_some(),
                )
            };
            println!(
                "{label} plan={plan:?} rows={count} elapsed={:?}",
                started.elapsed()
            );
        }
        connection
            .execute_batch("DELETE FROM nodes WHERE id = 2; DELETE FROM services WHERE id = 1;")
            .unwrap();
        drop(connection);
        let started = Instant::now();
        let database = Database::open(path.clone()).unwrap();
        database
            .cleanup_probes_until(end + DAY_MS, || false)
            .await
            .unwrap();
        database.close().await.unwrap();
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        let bytes = std::fs::metadata(path).unwrap().len();
        println!(
            "after cleanup bytes={bytes} elapsed={:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn cleanup_commits_current_batch_and_stops_after_cancellation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let connection = migrated_database(&path);
        connection.execute_batch(TEST_USER).unwrap();
        connection
            .execute(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n + 1 FROM seq WHERE n < ?1)
                 INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
                 SELECT printf('%064x', n), 1, 'fixture', '192.0.2.1', 0 FROM seq",
                [BATCH_SIZE + 2],
            )
            .unwrap();
        drop(connection);
        let database = Database::open(path).unwrap();
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        database
            .call_writer(move |connection| {
                connection.update_hook(Some(move |_, _: &str, table: &str, _| {
                    if table == "sessions" {
                        flag.store(true, Ordering::Relaxed);
                    }
                }))?;
                Ok(())
            })
            .await
            .unwrap();
        database
            .cleanup_p1_until(|| 0, move || stopped.load(Ordering::Relaxed))
            .await
            .unwrap();
        let remaining: i64 = database
            .read(|connection| {
                Ok(connection.query_row("SELECT count(*) FROM sessions", [], |row| row.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(remaining, 2);
        database.close().await.unwrap();
    }

    async fn vacuum_fixture() -> (tempfile::TempDir, Database) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(directory.path().join(MAIN_DB_FILENAME)).unwrap();
        database
            .write(|tx| {
                tx.execute_batch(
                    "CREATE TABLE fixture (id INTEGER PRIMARY KEY, data BLOB);
                     WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n + 1 FROM seq WHERE n < 2000)
                     INSERT INTO fixture SELECT n, zeroblob(4000) FROM seq;
                     DELETE FROM fixture WHERE id <= 1000;",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        (directory, database)
    }

    async fn free_pages(database: &Database) -> i64 {
        database
            .read(|connection| {
                Ok(connection.query_row("PRAGMA freelist_count", [], |row| row.get(0))?)
            })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn queued_vacuum_is_skipped_without_interrupting_adjacent_writes() {
        let (_directory, database) = vacuum_fixture().await;
        let before = free_pages(&database).await;
        assert!(before > 0);
        let (release, blocked) = std::sync::mpsc::channel();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let mut preceding = std::pin::pin!(database.write(move |tx| {
            entered.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(5))?;
            tx.execute("INSERT INTO fixture VALUES (1, NULL)", [])?;
            Ok(())
        }));
        let mut context = Context::from_waker(std::task::Waker::noop());
        assert!(preceding.as_mut().poll(&mut context).is_pending());
        ready.await.unwrap();
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        {
            let mut vacuum =
                std::pin::pin!(database.vacuum_until(move || flag.load(Ordering::Relaxed)));
            assert!(vacuum.as_mut().poll(&mut context).is_pending());
            stopped.store(true, Ordering::Relaxed);
            release.send(()).unwrap();
            vacuum.await.unwrap();
        }
        preceding.await.unwrap();
        database
            .write(|tx| {
                tx.execute("INSERT INTO fixture VALUES (2, NULL)", [])?;
                let count: i64 = tx.query_row(
                    "SELECT count(*) FROM fixture WHERE id IN (1, 2)",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(count, 2);
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(free_pages(&database).await, before);
    }

    #[tokio::test]
    async fn running_vacuum_rolls_back_and_removes_its_progress_handler() {
        use std::sync::atomic::AtomicUsize;

        let (_directory, database) = vacuum_fixture().await;
        let before = free_pages(&database).await;
        assert!(before > 0);
        let checks = Arc::new(AtomicUsize::new(0));
        let vacuum_checks = checks.clone();
        database
            .vacuum_until(move || vacuum_checks.fetch_add(1, Ordering::Relaxed) > 0)
            .await
            .unwrap();
        let vacuum_check_count = checks.load(Ordering::Relaxed);
        assert!(vacuum_check_count >= 2);
        assert_eq!(free_pages(&database).await, before);

        database
            .write(|tx| {
                let integrity: String =
                    tx.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
                assert_eq!(integrity, "ok");
                tx.execute("UPDATE fixture SET data = NULL", [])?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(checks.load(Ordering::Relaxed), vacuum_check_count);
        database.vacuum().await.unwrap();
        assert_eq!(free_pages(&database).await, 0);
        database.close().await.unwrap();
    }

    #[test]
    fn cleanup_limits_each_committed_batch_and_preserves_retention_boundaries() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let connection = migrated_database(&path);
        connection
            .execute_batch(&format!("{TEST_USER}; {TEST_NODE};"))
            .unwrap();
        let now = 100 * DAY_MS;
        let waf_cutoff = now - 90 * DAY_MS;
        let transfer_cutoff = now - 30 * DAY_MS;
        connection.execute(
            "WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n + 1 FROM seq WHERE n < 5001)
             INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
             SELECT printf('%064x', n), 1, 'fixture', '192.0.2.1', ?1 + n - 5000 FROM seq",
            [now],
        ).unwrap();
        connection.execute(
            "WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n + 1 FROM seq WHERE n < 5001)
             INSERT INTO waf_records (ip, block_identifier, last_reason, last_blocked_at)
             SELECT '192.0.2.1', 'user:' || (n + 1), 'login_failed', ?1 + n - 5001 FROM seq",
            [waf_cutoff],
        ).unwrap();
        connection.execute(
            "WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n + 1 FROM seq WHERE n < 5001)
             INSERT INTO transfer_records (node_id, ts) SELECT 1, ?1 + n - 5001 FROM seq",
            [transfer_cutoff],
        ).unwrap();
        connection.execute_batch(
            "INSERT INTO nodes (uuid, owner_id, name) VALUES ('00000000-0000-4000-8000-000000000002', 1, 'fixture');
             INSERT INTO transfer_records (node_id, ts) VALUES (2, 0);"
        ).unwrap();
        drop(connection);

        let database = Database::open(path).unwrap();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                for (expired, table, key) in [
                    (Expired::Sessions(now), "sessions", ""),
                    (Expired::WafRecords(waf_cutoff), "waf_records", ""),
                    (
                        Expired::TransferRecords {
                            node_id: 1,
                            before: transfer_cutoff,
                            now,
                        },
                        "transfer_records",
                        " WHERE node_id = 1",
                    ),
                ] {
                    let removed = database
                        .write(move |transaction| expired.delete_batch(transaction))
                        .await
                        .unwrap();
                    assert_eq!(removed, 5_000);
                    let left: i64 = database
                        .read(move |connection| {
                            Ok(connection.query_row(
                                &format!("SELECT count(*) FROM {table}{key}"),
                                [],
                                |row| row.get(0),
                            )?)
                        })
                        .await
                        .unwrap();
                    assert_eq!(left, 2, "{table}");
                }
                database.cleanup_p1(|| now).await.unwrap();
                database
                    .read(move |connection| {
                        for (table, field, retained) in [
                            ("sessions", "expires_at", now + 1),
                            ("waf_records", "last_blocked_at", waf_cutoff),
                            ("transfer_records", "ts", transfer_cutoff),
                        ] {
                            let values = connection
                                .prepare(&format!("SELECT {field} FROM {table}"))?
                                .query_map([], |row| row.get::<_, i64>(0))?
                                .collect::<rusqlite::Result<Vec<_>>>()?;
                            assert_eq!(values, [retained], "{table}");
                        }
                        Ok(())
                    })
                    .await
                    .unwrap();
                database.close().await.unwrap();
            });
    }
}

#[cfg(test)]
mod p5_tests;
