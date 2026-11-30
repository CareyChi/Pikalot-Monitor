use super::{Database, Result};
use rusqlite::{params, ErrorCode, Transaction};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const DAY_MS: i64 = 86_400_000;
const BATCH_SIZE: u16 = 5_000;

#[derive(Clone, Copy)]
enum Expired {
    Sessions(i64),
    WafRecords(i64),
    TransferRecords { node_id: i64, before: i64 },
}

impl Expired {
    fn delete_batch(self, transaction: &Transaction<'_>) -> rusqlite::Result<usize> {
        match self {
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
            Self::TransferRecords { node_id, before } => transaction.execute(
                "DELETE FROM transfer_records WHERE node_id = ?1 AND ts IN (
                    SELECT ts FROM transfer_records WHERE node_id = ?1 AND ts < ?2
                    ORDER BY ts LIMIT ?3
                )",
                params![node_id, before, BATCH_SIZE],
            ),
        }
    }
}

impl Database {
    /// 供主控启动时与本机时间 03:30 的后台任务调用。时钟返回 UTC 毫秒。
    pub async fn cleanup_p1(&self, now_ms: impl FnOnce() -> i64) -> Result<()> {
        self.cleanup_p1_until(now_ms, || false).await
    }

    /// 定时清理收到停机信号后，在当前批次提交后停止。
    pub async fn cleanup_p1_until(
        &self,
        now_ms: impl FnOnce() -> i64,
        stopped: impl Fn() -> bool + Clone + Send + Sync + 'static,
    ) -> Result<()> {
        use rusqlite::OptionalExtension;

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
            self.delete_expired(Expired::TransferRecords { node_id, before }, &stopped)
                .await?;
            last_id = node_id;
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
                    Ok(expired.delete_batch(transaction)?)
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
                        },
                        "transfer_records",
                        " WHERE node_id = 1",
                    ),
                ] {
                    let removed = database
                        .write(move |transaction| Ok(expired.delete_batch(transaction)?))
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
