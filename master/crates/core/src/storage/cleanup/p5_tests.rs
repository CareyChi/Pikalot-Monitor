use super::*;
use crate::{
    alert::{self, AlertChanges, AlertConfig, Condition},
    api_token::NodeAccess,
    storage::migrations,
};
use std::collections::BTreeMap;

#[tokio::test]
async fn p5_alert_cycle_retention_resumes_in_bounded_batches_and_respects_coverage() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("alert-retention.db")).unwrap();
    db.migrate(vec![migrations::core()]).await.unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2024-06-01T00:00:00Z")
        .unwrap()
        .timestamp_millis();
    let start = chrono::DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
        .unwrap()
        .timestamp_millis();
    db.write(move |tx| {
        tx.execute_batch(
            "INSERT INTO users(id,username,password_hash,role,agent_secret) VALUES(1,'admin','fake','admin','fake');
             INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'one',1,'one'),(2,'two',1,'two');"
        )?;
        tx.execute(
            "WITH RECURSIVE sequence(n) AS (
                VALUES(1) UNION ALL SELECT n+1 FROM sequence WHERE n<5003
             ) INSERT INTO transfer_records(node_id,ts,rx_bytes,tx_bytes)
             SELECT 1,?1-n*3600000,1,1 FROM sequence", [start]
        )?;
        tx.execute("INSERT INTO transfer_records(node_id,ts,rx_bytes,tx_bytes)
            VALUES(1,?1+3600000,10,20),(2,?1+3600000,10,20),
                  (1,?2-86400000,30,40),(2,?2-86400000,30,40)", params![start,now])?;
        Ok(())
    }).await.unwrap();
    let changes = AlertChanges::default();
    let config = AlertConfig {
        name: "yearly".into(),
        rules: vec![Condition {
            kind: "transfer_all_cycle".into(),
            cover: "all".into(),
            servers: BTreeMap::from([(1, true)]),
            ignore: BTreeMap::from([(2, true)]),
            cycle_start: Some("2024-01-01T00:00:00Z".into()),
            cycle_interval: Some(1),
            cycle_unit: "year".into(),
            ..Condition::default()
        }],
        ..AlertConfig::default()
    };
    let rule = alert::save(&db, &changes, 1, None, NodeAccess::All, config.clone(), now)
        .await
        .unwrap();
    let stopped = Arc::new(AtomicBool::new(false));
    let flag = stopped.clone();
    db.call_writer(move |connection| {
        let mut commits = 0;
        connection.commit_hook(Some(move || {
            commits += 1;
            // 会话清理后，首个流量清理批次提交即停止。
            if commits == 2 {
                flag.store(true, Ordering::SeqCst);
            }
            false
        }))?;
        Ok(())
    })
    .await
    .unwrap();
    let stop = stopped.clone();
    db.cleanup_p1_until(|| now, move || stop.load(Ordering::SeqCst))
        .await
        .unwrap();
    let left: i64 = db
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT count(*) FROM transfer_records WHERE node_id=1 AND ts<?1",
                [start],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(left, 3);
    db.call_writer(|connection| {
        connection.commit_hook(None::<fn() -> bool>)?;
        Ok(())
    })
    .await
    .unwrap();
    db.cleanup_p1_until(|| now, || false).await.unwrap();
    let records = db
        .read(|connection| {
            let mut query = connection.prepare(
                "SELECT node_id,rx_bytes,tx_bytes FROM transfer_records ORDER BY node_id,ts",
            )?;
            let rows = query
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
        .unwrap();
    assert_eq!(records, vec![(1, 10, 20), (1, 30, 40), (2, 30, 40)]);

    let mut disabled = config;
    disabled.enabled = false;
    alert::save(
        &db,
        &changes,
        1,
        Some(rule.id),
        NodeAccess::All,
        disabled,
        now + 1,
    )
    .await
    .unwrap();
    db.cleanup_p1_until(|| now, || false).await.unwrap();
    assert_eq!(
        db.read(|connection| Ok(connection.query_row(
            "SELECT count(*) FROM transfer_records",
            [],
            |row| row.get::<_, i64>(0),
        )?))
        .await
        .unwrap(),
        2
    );
}
