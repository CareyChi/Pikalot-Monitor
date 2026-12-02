use super::*;
use crate::storage::migrations;
use serde_json::json;

struct Fixture {
    _dir: tempfile::TempDir,
    db: Database,
    changes: AlertChanges,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("alerts.db")).unwrap();
        db.migrate(vec![migrations::core()]).await.unwrap();
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO users(id,username,password_hash,role,agent_secret)
                 VALUES(1,'admin','fake','admin','fake-one'),(2,'legacy','fake','member','fake-two');
                 INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'one',2,'one'),(2,'two',1,'two');
                 INSERT INTO notification_groups(id,owner_id,name,created_at,updated_at) VALUES(1,2,'group',0,0);
                 INSERT INTO tasks(id,owner_id,name,type,command,server_ids,created_at,updated_at)
                 VALUES(1,2,'one','trigger','fake','[1]',0,0),(2,1,'two','trigger','fake','[2]',0,0);",
            )?;
            Ok(())
        }).await.unwrap();
        Self {
            _dir: dir,
            db,
            changes: AlertChanges::default(),
        }
    }

    async fn save(&self, config: AlertConfig, access: NodeAccess) -> Result<AlertRule> {
        save(&self.db, &self.changes, 1, None, access, config, 100).await
    }
}

fn condition() -> Condition {
    Condition {
        kind: "cpu".into(),
        cover: "only".into(),
        servers: BTreeMap::from([(1, true)]),
        ..Condition::default()
    }
}

fn config() -> AlertConfig {
    AlertConfig {
        name: "cpu".into(),
        rules: vec![condition()],
        ..AlertConfig::default()
    }
}

fn at(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}

#[tokio::test]
async fn p5_alert_validation_covers_types_cycles_and_references() {
    let f = Fixture::new().await;
    let cases = [
        json!({"name":"bad","rules":[]}),
        json!({"name":"bad","rules":[{"type":"gpu_max"}]}),
        json!({"name":"bad","rules":[{"type":"cpu","duration":0}]}),
        json!({"name":"bad","rules":[{"type":"cpu","cycle_unit":"fortnight"}]}),
        json!({"name":"bad","rules":[{"type":"transfer_in_cycle"}]}),
        json!({"name":"bad","rules":[{"type":"transfer_in_cycle","cycle_start":"invalid","cycle_interval":1}]}),
        json!({"name":"bad","rules":[{"type":"transfer_in_cycle","cycle_start":"2024-01-01T00:00:00Z","cycle_interval":0}]}),
        json!({"name":"bad","rules":[{"type":"cpu","cover":"exclude"}]}),
        json!({"name":"bad","rules":[{"type":"cpu","servers":{"999":true}}]}),
        json!({"name":"bad","rules":[{"type":"cpu"}],"notification_group_id":999}),
        json!({"name":"bad","rules":[{"type":"cpu"}],"failure_task_ids":[999]}),
        json!({"name":"bad","rules":[{"type":"cpu"}],"recover_task_ids":[999]}),
        json!({"name":"bad","rules":[{"type":"cpu"}],"trigger_mode":"unknown"}),
    ];
    for value in cases {
        let config = serde_json::from_value(value.clone()).unwrap();
        let error = f.save(config, NodeAccess::All).await.unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<AlertError>(),
                Some(AlertError::Validation(_))
            ),
            "{value}: {error}"
        );
    }
    for value in [
        json!({"type":"cpu","duration":-1}),
        json!({"type":"cpu","duration":4294967296_u64}),
    ] {
        assert!(serde_json::from_value::<Condition>(value).is_err());
    }
    let mut config = config();
    config.rules[0].duration = u32::MAX;
    config.rules[0]
        .extra
        .insert("custom".into(), json!({"value":true}));
    config.notification_group_id = Some(1);
    config.failure_task_ids = vec![1, 1];
    let rule = f.save(config, NodeAccess::from_ids(&[1])).await.unwrap();
    assert_eq!(rule.config.failure_task_ids, vec![1]);
    assert_eq!(rule.config.rules[0].duration, u32::MAX);
    assert_eq!(rule.config.rules[0].extra["custom"], json!({"value":true}));
}

#[tokio::test]
async fn p5_alert_scopes_validate_old_new_coverage_and_rollback_batches() {
    let f = Fixture::new().await;
    let access = NodeAccess::from_ids(&[1]);
    let allowed = f.save(config(), access.clone()).await.unwrap();
    let mut global = config();
    global.rules[0].cover = "all".into();
    global.rules[0].servers.clear();
    let outside = f.save(global.clone(), NodeAccess::All).await.unwrap();
    assert_eq!(
        list(&f.db, access.clone()).await.unwrap(),
        vec![allowed.clone()]
    );
    let error = f.save(global.clone(), access.clone()).await.unwrap_err();
    assert!(matches!(
        error.downcast_ref::<AlertError>(),
        Some(AlertError::Forbidden)
    ));
    let error = save(
        &f.db,
        &f.changes,
        1,
        Some(outside.id),
        access.clone(),
        config(),
        200,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<AlertError>(),
        Some(AlertError::NotFound)
    ));
    let error = save(
        &f.db,
        &f.changes,
        1,
        Some(allowed.id),
        access.clone(),
        global,
        200,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<AlertError>(),
        Some(AlertError::Forbidden)
    ));
    for name in ["failure", "recover"] {
        let mut changed = config();
        if name == "failure" {
            changed.failure_task_ids = vec![2];
        } else {
            changed.recover_task_ids = vec![2];
        }
        let error = save(
            &f.db,
            &f.changes,
            1,
            Some(allowed.id),
            access.clone(),
            changed,
            200,
        )
        .await
        .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<AlertError>(),
            Some(AlertError::Validation(_))
        ));
    }
    let error = delete(
        &f.db,
        &f.changes,
        access.clone(),
        vec![allowed.id, outside.id],
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<AlertError>(),
        Some(AlertError::NotFound)
    ));
    assert_eq!(
        list(&f.db, access.clone()).await.unwrap(),
        vec![allowed.clone()]
    );
    let mut marked = config();
    marked.rules[0].servers.insert(2, false);
    let rule = f.save(marked, access).await.unwrap();
    assert!(rule.config.covers(1));
    assert!(!rule.config.covers(2));
}

#[tokio::test]
async fn p5_alert_update_clears_persisted_state_and_preserves_attribution() {
    let f = Fixture::new().await;
    let first = save(&f.db, &f.changes, 2, None, NodeAccess::All, config(), 100)
        .await
        .unwrap();
    assert_eq!(f.changes.take(), BTreeSet::from([first.id]));
    let id = first.id;
    f.db.write(move |tx| {
        save_state(
            tx,
            id,
            1,
            AlertState {
                abnormal: true,
                silence: Silence {
                    last_notified_at: Some(1000),
                    seconds: 900,
                },
            },
        )
    })
    .await
    .unwrap();
    let mut invalid = config();
    invalid.notification_group_id = Some(999);
    assert!(save(
        &f.db,
        &f.changes,
        1,
        Some(id),
        NodeAccess::All,
        invalid,
        200
    )
    .await
    .is_err());
    assert!(f.changes.take().is_empty());
    assert!(
        f.db.read(move |connection| read_state(connection, id, 1))
            .await
            .unwrap()
            .abnormal
    );
    let updated = save(
        &f.db,
        &f.changes,
        1,
        Some(id),
        NodeAccess::All,
        config(),
        100,
    )
    .await
    .unwrap();
    assert_eq!(updated.owner_id, 2);
    assert_eq!(updated.created_at, 100);
    assert_eq!(f.changes.take(), BTreeSet::from([id]));
    assert_eq!(
        f.db.read(move |connection| read_state(connection, id, 1))
            .await
            .unwrap(),
        AlertState::default()
    );
    f.db.write(move |tx| {
        save_state(
            tx,
            id,
            1,
            AlertState {
                abnormal: true,
                ..AlertState::default()
            },
        )
    })
    .await
    .unwrap();
    delete(&f.db, &f.changes, NodeAccess::All, vec![id])
        .await
        .unwrap();
    assert_eq!(f.changes.take(), BTreeSet::from([id]));
    assert_eq!(
        f.db.read(|connection| Ok(connection.query_row(
            "SELECT count(*) FROM alert_state",
            [],
            |row| row.get::<_, i64>(0)
        )?))
        .await
        .unwrap(),
        0
    );
}

#[test]
fn p5_alert_cycles_keep_anchor_offset_month_end_and_leap_day() {
    let mut condition = Condition {
        kind: "transfer_all_cycle".into(),
        cycle_start: Some("2024-01-31T10:15:00+05:30".into()),
        cycle_interval: Some(1),
        cycle_unit: "month".into(),
        ..Condition::default()
    };
    for (now, expected) in [
        ("2024-02-29T10:14:59+05:30", "2024-01-31T10:15:00+05:30"),
        ("2024-02-29T10:15:00+05:30", "2024-02-29T10:15:00+05:30"),
        ("2024-03-30T12:00:00+05:30", "2024-02-29T10:15:00+05:30"),
        ("2024-03-31T10:15:00+05:30", "2024-03-31T10:15:00+05:30"),
    ] {
        assert_eq!(condition.period_start(at(now)), Some(at(expected)), "{now}");
    }
    condition.cycle_start = Some("2024-02-29T12:00:00Z".into());
    condition.cycle_unit = "year".into();
    assert_eq!(
        condition.period_start(at("2025-03-01T00:00:00Z")),
        Some(at("2025-02-28T12:00:00Z"))
    );
    assert_eq!(
        condition.period_start(at("2028-03-01T00:00:00Z")),
        Some(at("2028-02-29T12:00:00Z"))
    );
    condition.cycle_start = Some("2024-01-01T01:30:00+08:00".into());
    for (unit, interval, now, expected) in [
        (
            "hour",
            2,
            "2024-01-01T04:00:00+08:00",
            "2024-01-01T03:30:00+08:00",
        ),
        (
            "day",
            2,
            "2024-01-04T00:00:00+08:00",
            "2024-01-03T01:30:00+08:00",
        ),
        (
            "week",
            2,
            "2024-01-29T01:30:00+08:00",
            "2024-01-29T01:30:00+08:00",
        ),
    ] {
        condition.cycle_unit = unit.into();
        condition.cycle_interval = Some(interval);
        assert_eq!(condition.period_start(at(now)), Some(at(expected)));
    }
    assert_eq!(condition.period_start(at("2023-12-31T00:00:00Z")), None);
    condition.cycle_interval = Some(u32::MAX);
    assert_eq!(
        condition.period_start(at("2025-01-01T00:00:00Z")),
        Some(at("2024-01-01T01:30:00+08:00"))
    );
}

#[test]
fn p5_alert_silence_modes_transitions_backoff_cap_and_clock_rollback() {
    let mut state = AlertState::default();
    assert_eq!(state.observe(false, "always", 1000), None);
    assert_eq!(state.observe(true, "always", 1000), Some(AlertEvent::Enter));
    assert_eq!(state.silence.seconds, 900);
    assert_eq!(state.observe(true, "always", 900_999), None);
    assert_eq!(
        state.observe(true, "always", 901_000),
        Some(AlertEvent::Repeat)
    );
    assert_eq!(state.silence.seconds, 1800);
    assert_eq!(state.observe(true, "always", 0), None);
    for _ in 0..10 {
        let next = state.silence.last_notified_at.unwrap() + state.silence.seconds * 1000;
        assert_eq!(
            state.observe(true, "always", next),
            Some(AlertEvent::Repeat)
        );
    }
    assert_eq!(state.silence.seconds, 86_400);
    let now = state.silence.last_notified_at.unwrap() + 1;
    assert_eq!(
        state.observe(false, "always", now),
        Some(AlertEvent::Recover)
    );
    assert_eq!(state.silence.seconds, 900);
    assert_eq!(state.observe(false, "always", now + 1_000_000), None);
    assert_eq!(
        state.observe(true, "once", now + 1),
        Some(AlertEvent::Enter)
    );
    assert_eq!(state.silence.seconds, 900);
    assert_eq!(state.observe(true, "once", now + 1_000_000), None);
    assert_eq!(
        state.observe(false, "once", now + 1_000_001),
        Some(AlertEvent::Recover)
    );
}

#[tokio::test]
async fn p5_alert_state_round_trip_continues_silence_and_node_delete_cascades() {
    let f = Fixture::new().await;
    let rule = f.save(config(), NodeAccess::All).await.unwrap();
    let id = rule.id;
    let mut state = AlertState::default();
    state.observe(true, "always", 1000);
    f.db.write(move |tx| save_state(tx, id, 1, state))
        .await
        .unwrap();
    let mut loaded =
        f.db.read(move |connection| read_state(connection, id, 1))
            .await
            .unwrap();
    assert_eq!(loaded, state);
    assert_eq!(loaded.observe(true, "always", 5000), None);
    assert_eq!(
        loaded.observe(true, "always", 901_000),
        Some(AlertEvent::Repeat)
    );
    f.db.write(|tx| {
        tx.execute("DELETE FROM nodes WHERE id=1", [])?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        f.db.read(move |connection| read_state(connection, id, 1))
            .await
            .unwrap(),
        AlertState::default()
    );
}

#[tokio::test]
async fn p5_alert_ignore_and_servers_are_distinct_and_retention_uses_actual_coverage() {
    let f = Fixture::new().await;
    let now = at("2024-06-01T00:00:00Z");
    let start = at("2024-01-01T00:00:00Z");
    let fallback = now - 30 * 86_400_000;
    let mut all: AlertConfig = serde_json::from_value(json!({
        "name":"cycle",
        "rules":[{"type":"transfer_all_cycle","cover":"all","servers":{"1":true},
            "ignore":{"1":false,"2":true},"cycle_start":"2024-01-01T00:00:00Z",
            "cycle_interval":1,"cycle_unit":"year"}]
    }))
    .unwrap();
    let saved = f.save(all.clone(), NodeAccess::All).await.unwrap();
    assert!(saved.config.covers(1));
    assert!(!saved.config.covers(2));
    assert!(!saved.config.rules[0].extra.contains_key("ignore"));
    let serialized = serde_json::to_value(&saved.config.rules[0]).unwrap();
    assert_eq!(serialized["ignore"], json!({"1":false,"2":true}));
    assert_eq!(serialized["servers"], json!({"1":true}));
    let retained =
        f.db.read(move |connection| {
            Ok((
                retention_start(connection, 1, now, fallback)?,
                retention_start(connection, 2, now, fallback)?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(retained, (start, fallback));
    let error = f
        .save(all.clone(), NodeAccess::from_ids(&[1]))
        .await
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<AlertError>(),
        Some(AlertError::Forbidden)
    ));

    all.rules[0].cover = "only".into();
    all.rules[0].ignore.insert(1, true);
    let only = f
        .save(all.clone(), NodeAccess::from_ids(&[1]))
        .await
        .unwrap();
    assert!(only.config.covers(1));
    assert!(!only.config.covers(2));
    for field in ["ignore", "servers"] {
        let mut invalid = all.clone();
        match field {
            "ignore" => {
                invalid.rules[0].ignore.insert(999, true);
            }
            _ => {
                invalid.rules[0].servers.insert(999, true);
            }
        }
        let error = f.save(invalid, NodeAccess::All).await.unwrap_err();
        assert!(
            matches!(error.downcast_ref::<AlertError>(),Some(AlertError::Validation(fields))
            if fields.get(&format!("rules.0.{field}.999")).map(String::as_str)==Some("invalid_reference"))
        );
    }
}
