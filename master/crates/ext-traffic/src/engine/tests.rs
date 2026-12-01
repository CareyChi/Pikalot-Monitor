use super::*;

fn fixture() -> Connection {
    let mut connection = Connection::open_in_memory().unwrap();
    crate::runner().run(&mut connection).unwrap();
    connection
}

fn time(connection: &Connection, value: &str) -> i64 {
    connection
        .query_row("SELECT unixepoch(?1) * 1000", [value], |row| row.get(0))
        .unwrap()
}

fn flush(connection: &mut Connection, state: &mut TrafficAccumulator) {
    let batch = state.snapshot();
    let tx = connection.transaction().unwrap();
    batch.write_in_tx(&tx).unwrap();
    tx.commit().unwrap();
    state.commit(batch);
}

fn sample(id: i64, ts: i64, boot: u64, rx: u64, tx: u64) -> TrafficSample {
    TrafficSample {
        node_id: id,
        received_at_ms: ts,
        boot_time: boot,
        net_down_total: rx,
        net_up_total: tx,
    }
}

#[test]
fn reset_day_clamps_to_each_month_and_starts_at_beijing_midnight() {
    let conn = fixture();
    for (date, day, expected) in [
        ("2024-02-29 00:00:00+08:00", 31, "2024-02-29 00:00:00+08:00"),
        ("2024-02-28 23:59:59+08:00", 31, "2024-01-31 00:00:00+08:00"),
        ("2025-02-28 00:00:00+08:00", 31, "2025-02-28 00:00:00+08:00"),
        ("2025-04-30 00:00:00+08:00", 31, "2025-04-30 00:00:00+08:00"),
        ("2025-04-29 23:59:59+08:00", 31, "2025-03-31 00:00:00+08:00"),
        ("2025-01-01 00:00:00+08:00", 1, "2025-01-01 00:00:00+08:00"),
        ("2024-12-31 23:59:59+08:00", 1, "2024-12-01 00:00:00+08:00"),
    ] {
        assert_eq!(
            current_period_start(&conn, time(&conn, date), day).unwrap(),
            time(&conn, expected),
            "{date}"
        );
    }
    let midnight = time(&conn, "2024-02-29 00:00:00+08:00");
    assert_eq!(
        current_period_start(&conn, midnight - 1, 31).unwrap(),
        time(&conn, "2024-01-31 00:00:00+08:00")
    );
}

#[test]
fn restart_rollback_interleaving_and_duplicate_flush_keep_exact_deltas() {
    let mut conn = fixture();
    let boundary = time(&conn, "2024-02-29 00:00:00+08:00");
    let mut state = TrafficAccumulator::load(&conn).unwrap();
    state
        .record_sample(&sample(1, boundary - 600_000, 10, 100, 100))
        .unwrap();
    flush(&mut conn, &mut state);
    assert_eq!(
        current_period_measurement(&conn, 1, boundary, 31, 0, Direction::Both).unwrap(),
        None
    );

    // 离线跨重置日；恢复上报的增量归入新周期。
    state
        .record_sample(&sample(1, boundary + 1, 10, 110, 120))
        .unwrap();
    let tx = conn.transaction().unwrap();
    state.snapshot().write_in_tx(&tx).unwrap();
    tx.rollback().unwrap();
    assert_eq!(
        current_period_measurement(&conn, 1, boundary, 31, 0, Direction::Both).unwrap(),
        None
    );
    let rolled_back = TrafficAccumulator::load(&conn).unwrap();
    assert_eq!(rolled_back.nodes[&1].current.rx_total, 100);

    let batch = state.snapshot();
    let tx = conn.transaction().unwrap();
    batch.write_in_tx(&tx).unwrap();
    // 写事务尚未提交时收到同一分钟的新样本。
    state
        .record_sample(&sample(1, boundary + 2, 10, 115, 130))
        .unwrap();
    tx.commit().unwrap();
    state.commit(batch);
    flush(&mut conn, &mut state);
    flush(&mut conn, &mut state);

    let mut state = TrafficAccumulator::load(&conn).unwrap();
    state
        .record_sample(&sample(1, boundary + 3, 10, 115, 130))
        .unwrap();
    state
        .record_sample(&sample(1, boundary + 4, 11, 5, 8))
        .unwrap();
    state
        .record_sample(&sample(1, boundary + 5, 11, 2, 10))
        .unwrap();
    state
        .record_sample(&sample(1, boundary + MINUTE_MS, 11, 12, 13))
        .unwrap();
    flush(&mut conn, &mut state);

    let now = boundary + MINUTE_MS + 1;
    assert_eq!(
        current_period_measurement(&conn, 1, now, 31, boundary + 1, Direction::Both).unwrap(),
        Some(13)
    );
    assert_eq!(
        current_period_measurement(&conn, 1, now, 31, 0, Direction::In).unwrap(),
        Some(32)
    );
    assert_eq!(
        current_period_measurement(&conn, 1, now, 31, 0, Direction::Out).unwrap(),
        Some(43)
    );
    assert_eq!(
        current_period_measurement(&conn, 1, now, 31, boundary + MINUTE_MS, Direction::Both)
            .unwrap(),
        Some(13)
    );
    // 修改重置日后，即时从同一批记录重算。
    assert_eq!(
        current_period_measurement(
            &conn,
            1,
            time(&conn, "2024-03-01 00:00:00+08:00"),
            1,
            0,
            Direction::Both
        )
        .unwrap(),
        None
    );
    assert_eq!(
        current_period_measurement(&conn, 2, now, 31, 0, Direction::Both).unwrap(),
        None
    );
}

#[test]
fn cleanup_keeps_previous_boundary_and_unconfigured_nodes_and_uses_primary_key() {
    let mut conn = fixture();
    let now = time(&conn, "2024-04-01 03:30:00+08:00");
    let previous = time(&conn, "2024-02-29 00:00:00+08:00");
    conn.execute(
        "INSERT INTO ext_traffic_config (node_id, direction, reset_day, count_from)
         VALUES (1, 'in', 31, 0)",
        [],
    )
    .unwrap();
    for id in [1, 2] {
        for ts in [previous - MINUTE_MS, previous] {
            conn.execute(
                "INSERT INTO ext_traffic_records (node_id, ts) VALUES (?1, ?2)",
                params![id, ts],
            )
            .unwrap();
        }
    }
    let tx = conn.transaction().unwrap();
    assert_eq!(cleanup_node_batch(&tx, 1, now).unwrap(), 1);
    assert_eq!(cleanup_node_batch(&tx, 1, now).unwrap(), 0);
    assert_eq!(cleanup_node_batch(&tx, 2, now).unwrap(), 0);
    tx.commit().unwrap();
    let mut query = conn
        .prepare("SELECT node_id, ts FROM ext_traffic_records ORDER BY node_id, ts")
        .unwrap();
    let remaining = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<(i64, i64)>>>()
        .unwrap();
    assert_eq!(
        remaining,
        [(1, previous), (2, previous - MINUTE_MS), (2, previous)]
    );

    for (sql, args) in [
        (MEASUREMENT, params![1, previous, now, "both"]),
        (DELETE_OLD, params![1, previous, CLEANUP_BATCH]),
    ] {
        let plans = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(args, |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>>>()
            .unwrap();
        assert!(plans.iter().all(|line| !line.contains("SCAN")), "{plans:?}");
        assert!(
            plans.iter().any(|line| {
                line.contains("SEARCH ext_traffic_records USING PRIMARY KEY")
                    && line.contains("node_id=?")
                    && (line.contains("ts>?") || line.contains("ts<?"))
            }),
            "{plans:?}"
        );
    }
}

#[test]
fn cleanup_uses_deleted_config_reset_day_until_reconfigured_or_node_removed() {
    let mut conn = fixture();
    let now = time(&conn, "2024-04-15 03:30:00+08:00");
    let march_1 = time(&conn, "2024-03-01 00:00:00+08:00");
    let mut config = crate::Config {
        quota_bytes: None,
        direction: Direction::In,
        reset_day: 1,
        expires_on: None,
        count_from: 0,
    };

    let tx = conn.transaction().unwrap();
    crate::save_config(&tx, 2, &config).unwrap();
    crate::save_config(&tx, 5, &config).unwrap();
    for ts in [march_1 - MINUTE_MS, march_1] {
        tx.execute(
            "INSERT INTO ext_traffic_records (node_id, ts) VALUES (2, ?1)",
            [ts],
        )
        .unwrap();
    }
    crate::delete_config(&tx, 2).unwrap();
    crate::delete_config(&tx, 2).unwrap();
    tx.commit().unwrap();

    assert_eq!(crate::load_config(&conn, 2).unwrap(), None);
    assert_eq!(next_cleanup_node(&conn, 0).unwrap(), Some(2));
    assert_eq!(next_cleanup_node(&conn, 2).unwrap(), Some(5));
    let tx = conn.transaction().unwrap();
    assert_eq!(cleanup_node_batch(&tx, 2, now).unwrap(), 1);
    assert_eq!(cleanup_node_batch(&tx, 2, now).unwrap(), 0);

    config.reset_day = 15;
    crate::save_config(&tx, 2, &config).unwrap();
    assert_eq!(cleanup_node_batch(&tx, 2, now).unwrap(), 1);
    crate::delete_config(&tx, 2).unwrap();
    assert_eq!(next_cleanup_node(&tx, 0).unwrap(), Some(2));
    crate::delete_node(&tx, pikalot_ext_api::NodeDeleted(2)).unwrap();
    assert_eq!(next_cleanup_node(&tx, 0).unwrap(), Some(5));
    tx.commit().unwrap();
}

#[test]
fn baseline_write_failure_rolls_back_records_and_removal_discards_pending_samples() {
    let mut conn = fixture();
    let now = time(&conn, "2024-03-02 00:00:00+08:00");
    let mut state = TrafficAccumulator::load(&conn).unwrap();
    for id in [1, 2] {
        state.record_sample(&sample(id, now, 10, 100, 200)).unwrap();
        state.record_sample(&sample(id, now, 10, 120, 240)).unwrap();
    }
    conn.execute_batch(
        "CREATE TEMP TRIGGER fail_baseline BEFORE INSERT ON ext_traffic_baselines
         BEGIN SELECT RAISE(ABORT, '模拟基线写入失败'); END",
    )
    .unwrap();
    let tx = conn.transaction().unwrap();
    assert!(state.snapshot().write_in_tx(&tx).is_err());
    tx.rollback().unwrap();
    for id in [1, 2] {
        assert_eq!(
            current_period_measurement(&conn, id, now, 1, 0, Direction::Both).unwrap(),
            None
        );
    }

    conn.execute_batch("DROP TRIGGER fail_baseline").unwrap();
    let tx = conn.transaction().unwrap();
    crate::delete_node(&tx, pikalot_ext_api::NodeDeleted(1)).unwrap();
    tx.commit().unwrap();
    state.remove_node(1);
    flush(&mut conn, &mut state);
    assert_eq!(
        current_period_measurement(&conn, 2, now, 1, 0, Direction::Both).unwrap(),
        Some(60)
    );
    assert_eq!(
        current_period_measurement(&conn, 1, now, 1, 0, Direction::Both).unwrap(),
        None
    );
    let restored = TrafficAccumulator::load(&conn).unwrap();
    assert!(!restored.nodes.contains_key(&1));
    assert_eq!(restored.nodes[&2].current.rx_total, 120);
}
