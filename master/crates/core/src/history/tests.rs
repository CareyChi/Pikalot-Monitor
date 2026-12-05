use super::*;
use crate::storage::{initialize, migrations, InitOptions};
use rusqlite::Connection;

fn main_database(path: &Path) -> Database {
    initialize(
        path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "localhost:8008",
            agent_tls: false,
            site_name: "P5 history",
            admin_user: "admin",
            password: Some("fake-password"),
        },
    )
    .unwrap();
    let connection = open_writable(path).unwrap();
    connection
        .execute(
            "INSERT INTO nodes(id, uuid, owner_id, name) VALUES(1, 'history-node', 1, 'node')",
            [],
        )
        .unwrap();
    Database::open(path.to_path_buf()).unwrap()
}

#[test]
fn history_migration_is_separate_and_check_is_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    assert!(check(&path).unwrap());
    assert!(!path.exists());
    migrate(&path).unwrap();
    assert!(!check(&path).unwrap());
    let connection = Connection::open(&path).unwrap();
    let columns: Vec<(String, String, i64, i64)> = connection
        .prepare("PRAGMA table_info(node_metrics)")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(1)?, row.get(2)?, row.get(3)?, row.get(5)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(columns.len(), 11);
    assert_eq!(columns[0], ("node_id".into(), "INTEGER".into(), 1, 1));
    assert_eq!(columns[1], ("ts".into(), "INTEGER".into(), 1, 2));
    for (name, kind, required, _) in &columns[2..] {
        assert_eq!(*required, 0);
        assert_eq!(
            kind,
            if ["cpu", "net_up_speed", "net_down_speed"].contains(&name.as_str()) {
                "REAL"
            } else {
                "INTEGER"
            }
        );
    }
    let tables: Vec<String> = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(tables, ["node_metrics", "schema_migrations_history"]);
    let sql: String = connection
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='node_metrics'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(sql.contains("WITHOUT ROWID"));
    assert!(validate_path(&path, &path).is_err());
    assert!(validate_path(&dir.path().join("main.db"), &path).is_ok());
    let main = dir.path().join("main.db");
    migrations::apply(&mut open_writable(&main).unwrap(), &[migrations::core()]).unwrap();
    let connection = Connection::open(main).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name='node_metrics'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn history_buckets_preserve_nulls_and_use_primary_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let store = Store::open(path.clone()).unwrap();
    let end = 2 * RETENTION_MS;
    let base = end - 7_200_000;
    store
        .write(vec![
            Record {
                node_id: 1,
                ts: base,
                cpu: Some(10.0),
                mem_used: Some(10),
                tcp_count: Some(2),
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: base + 299_999,
                cpu: Some(30.0),
                mem_used: Some(30),
                tcp_count: None,
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: base + 300_000,
                cpu: Some(50.0),
                mem_used: Some(50),
                tcp_count: None,
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: end,
                cpu: Some(99.0),
                ..Record::default()
            },
            Record {
                node_id: 2,
                ts: base,
                cpu: Some(99.0),
                ..Record::default()
            },
        ])
        .await
        .unwrap();
    let one = store.query(1, Range::Day1, end).await.unwrap();
    assert_eq!(one.series.len(), 9);
    assert_eq!(one.series["cpu"].t, [base, base + 300_000]);
    assert_eq!(one.series["cpu"].d, [Some(20.0), Some(50.0)]);
    assert_eq!(one.series["tcp_count"].d, [Some(2.0), None]);
    assert_eq!(one.series["process_count"].d, [None, None]);
    for range in [Range::Day7, Range::Day30] {
        let result = store.query(1, range, end).await.unwrap();
        assert_eq!(result.series["cpu"].t, [base]);
        assert_eq!(result.series["cpu"].d, [Some(30.0)]);
    }
    assert!(
        store.query(99, Range::Day30, end).await.unwrap().series["cpu"]
            .t
            .is_empty()
    );
    let connection = Connection::open(&path).unwrap();
    let plan: Vec<String> = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {HISTORY_QUERY}"))
        .unwrap()
        .query_map(params![1, 0, end, 300_000], |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|step| step.contains("SEARCH node_metrics USING PRIMARY KEY")),
        "{plan:?}"
    );
    assert!(!plan.iter().any(|step| step.contains("SCAN")), "{plan:?}");
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM node_metrics", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        5
    );
    drop(connection);
    store.close().await.unwrap();
}

#[tokio::test]
async fn administrator_day_uses_five_minute_mean_buckets_aligned_to_epoch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let store = Store::open(path).unwrap();
    let base = 3 * RETENTION_MS - Range::Day1.duration_ms();
    let end = base + Range::Day1.duration_ms() + 120_000;
    store
        .write(vec![
            Record {
                node_id: 1,
                ts: base + 121_000,
                cpu: Some(10.0),
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: base + 299_999,
                cpu: Some(30.0),
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: base + 300_000,
                cpu: Some(50.0),
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: base + 599_999,
                cpu: Some(70.0),
                ..Record::default()
            },
        ])
        .await
        .unwrap();

    let history = store.query(1, Range::Day1, end).await.unwrap();
    assert_eq!(history.series["cpu"].t, [base, base + 300_000]);
    assert_eq!(history.series["cpu"].d, [Some(20.0), Some(60.0)]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn public_day_uses_medians_and_filters_network_only_above_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let store = Store::open(path.clone()).unwrap();
    let end = 2 * RETENTION_MS;
    let base = end - 900_000;
    let mut records = Vec::new();
    for (index, (cpu, up, down)) in [
        (1.0, 0.0, 0.0),
        (4.0, 5_120.0, 100.0),
        (2.0, 6_000.0, 5_120.0),
        (100.0, 8_000.0, 6_000.0),
    ]
    .into_iter()
    .enumerate()
    {
        records.push(Record {
            node_id: 1,
            ts: base + index as i64 * 30_000,
            cpu: Some(cpu),
            net_up_speed: Some(up),
            net_down_speed: Some(down),
            tcp_count: (index == 0).then_some(7),
            ..Record::default()
        });
    }
    for (index, value) in [0.0, 5_120.0, 8_000.0].into_iter().enumerate() {
        records.push(Record {
            node_id: 1,
            ts: base + 600_000 + index as i64 * 30_000,
            net_up_speed: Some(value),
            ..Record::default()
        });
    }
    records.extend([
        Record {
            node_id: 1,
            ts: end,
            cpu: Some(999.0),
            ..Record::default()
        },
        Record {
            node_id: 1,
            ts: end - Range::Day1.duration_ms() - 1,
            cpu: Some(999.0),
            ..Record::default()
        },
        Record {
            node_id: 2,
            ts: base,
            cpu: Some(999.0),
            ..Record::default()
        },
    ]);
    store.write(records).await.unwrap();
    let result = store.query_public_day(1, end).await.unwrap();
    assert_eq!(result.series["cpu"].t, [base, base + 600_000]);
    assert_eq!(result.series["cpu"].d, [Some(3.0), None]);
    assert_eq!(
        result.series["net_up_speed"].d,
        [Some(7_000.0), Some(5_120.0)]
    );
    assert_eq!(result.series["net_down_speed"].d, [Some(2_610.0), None]);
    assert_eq!(result.series["tcp_count"].d, [Some(7.0), None]);
    assert_eq!(result.series["udp_count"].d, [None, None]);
    for series in result.series.values() {
        assert_eq!(series.t, [base, base + 600_000]);
    }
    assert!(store.query_public_day(99, end).await.unwrap().series["cpu"]
        .t
        .is_empty());
    let connection = Connection::open(&path).unwrap();
    let plan: Vec<String> = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {PUBLIC_DAY_QUERY}"))
        .unwrap()
        .query_map(params![1, end - Range::Day1.duration_ms(), end], |row| {
            row.get(3)
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|step| step.contains("SEARCH node_metrics USING PRIMARY KEY")),
        "{plan:?}"
    );
    assert!(!plan.iter().any(|step| step.contains("SCAN")), "{plan:?}");
    drop(connection);
    store.close().await.unwrap();
}

#[tokio::test]
async fn history_cleanup_batches_retains_boundary_and_removes_deleted_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let main = main_database(&dir.path().join("main.db"));
    let store = Store::open(dir.path().join("history.db")).unwrap();
    let now = 2 * RETENTION_MS;
    store
        .database
        .write(move |tx| {
            tx.execute(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<5002)
            INSERT INTO node_metrics(node_id,ts,cpu) SELECT 1, ?1-n, 1 FROM seq",
                [now - RETENTION_MS],
            )?;
            tx.execute(
                "INSERT INTO node_metrics(node_id,ts) VALUES(1,?1),(1,?2),(2,?2)",
                params![now - RETENTION_MS, now - 1],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let checks = std::cell::Cell::new(0);
    store
        .delete_before(1, now - RETENTION_MS, || {
            let old = checks.get();
            checks.set(old + 1);
            old > 0
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .database
            .read(|conn| Ok(conn.query_row(
                "SELECT count(*) FROM node_metrics WHERE node_id=1",
                [],
                |row| row.get::<_, i64>(0)
            )?))
            .await
            .unwrap(),
        4
    );
    store.cleanup(&main, now, || false).await.unwrap();
    assert_eq!(
        store.query(1, Range::Day30, now).await.unwrap().series["cpu"]
            .t
            .len(),
        2
    );
    assert!(
        store.query(2, Range::Day30, now).await.unwrap().series["cpu"]
            .t
            .is_empty()
    );
    store.delete_node(1, || false).await.unwrap();
    assert!(
        store.query(1, Range::Day30, now).await.unwrap().series["cpu"]
            .t
            .is_empty()
    );
    store.vacuum(|| false).await.unwrap();
    store.close().await.unwrap();
    main.close().await.unwrap();
}

#[test]
fn history_paths_reject_existing_hard_links_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.db");
    let history = dir.path().join("linked-history.db");
    let separate = dir.path().join("separate-history.db");
    let data = b"unchanged file identity fixture";
    std::fs::write(&main, data).unwrap();
    std::fs::hard_link(&main, &history).unwrap();
    std::fs::write(&separate, data).unwrap();

    assert!(same_file::is_same_file(&main, &history).unwrap());
    assert!(validate_path(&main, &history).is_err());
    assert!(validate_path(&main, &separate).is_ok());
    assert_eq!(std::fs::read(&main).unwrap(), data);
    assert_eq!(std::fs::read(&history).unwrap(), data);
}

#[test]
fn history_paths_resolve_missing_ancestors_without_creating_files() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("missing").join("nested");
    let main = parent.join("main.db");
    let alias = parent.join(".").join("main.db");
    let separate = parent.join("history.db");

    assert!(validate_path(&main, &alias).is_err());
    assert!(validate_path(&main, &separate).is_ok());
    assert!(!dir.path().join("missing").exists());
}

#[cfg(windows)]
#[test]
fn history_paths_reject_missing_windows_case_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("Missing").join("PIKALOT.db");
    let alias = dir.path().join("missing").join("pikalot.DB");

    assert!(validate_path(&main, &alias).is_err());
    assert!(!dir.path().join("Missing").exists());
    std::fs::create_dir(main.parent().unwrap()).unwrap();
    std::fs::write(&main, b"unchanged").unwrap();
    assert!(validate_path(&main, &alias).is_err());
    assert_eq!(std::fs::read(&main).unwrap(), b"unchanged");
}

#[cfg(unix)]
#[test]
fn history_paths_resolve_directory_symlinks_before_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    let alias = dir.path().join("alias");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let main = real.join("missing").join("nested").join("main.db");
    let history = alias.join("missing").join("nested").join("main.db");

    assert!(validate_path(&main, &history).is_err());
    assert!(!real.join("missing").exists());
}
