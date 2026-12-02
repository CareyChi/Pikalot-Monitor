use super::*;
use crate::storage::migrations;
use serde_json::json;

async fn database() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("task.db")).unwrap();
    db.migrate(vec![migrations::core()]).await.unwrap();
    db.write(|tx|{
        tx.execute_batch("INSERT INTO users(id,username,password_hash,role,agent_secret) VALUES
            (1,'admin','fake','admin','fake-admin'),(2,'legacy','fake','member','fake-legacy');
            INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'one',1,'one'),(2,'two',2,'two');
            INSERT INTO notification_groups(id,owner_id,name,created_at,updated_at) VALUES(1,1,'group',0,0);")?;
        Ok(())
    }).await.unwrap();
    (dir, db)
}
fn config() -> TaskConfig {
    TaskConfig {
        name: "task".into(),
        kind: "trigger".into(),
        command: "echo fixture".into(),
        server_ids: vec![1],
        ..TaskConfig::default()
    }
}
#[test]
fn cron_requires_seconds_disallows_year_and_uses_local_time() {
    for value in ["* * * * *", "* * * * * * 2027", "61 * * * * *", "not cron"] {
        assert!(parse_cron(value).is_err(), "{value}");
    }
    use chrono::{FixedOffset, TimeZone};
    let zone = FixedOffset::east_opt(8 * 3600).unwrap();
    let now = zone.with_ymd_and_hms(2026, 12, 2, 10, 0, 0).unwrap();
    let next = parse_cron("30 0 10 * * *")
        .unwrap()
        .find_next_occurrence(&now, false)
        .unwrap();
    assert_eq!(next.to_rfc3339(), "2026-12-02T10:00:30+08:00");
}
#[tokio::test]
async fn task_crud_preserves_history_and_limits_old_and_new_node_scope() {
    let (_dir, db) = database().await;
    let changes = TaskChanges::default();
    let saved = save(&db, &changes, 1, None, NodeAccess::All, config(), 10)
        .await
        .unwrap();
    assert_eq!(saved.last_run_at, None);
    assert_eq!(saved.owner_id, 1);
    changes.notified().await;
    let access = NodeAccess::from_ids(&[1]);
    assert_eq!(list(&db, access.clone()).await.unwrap().len(), 1);
    record_result(&db, saved.id, 11, true).await.unwrap();
    let mut edit = config();
    edit.name = "updated".into();
    let replaced = save(&db, &changes, 1, Some(saved.id), access.clone(), edit, 12)
        .await
        .unwrap();
    assert_eq!(replaced.created_at, 10);
    assert_eq!(replaced.updated_at, 12);
    assert_eq!(replaced.last_run_at, Some(11));
    let mut outside = config();
    outside.server_ids = vec![2];
    assert!(matches!(
        save(
            &db,
            &changes,
            1,
            Some(saved.id),
            access.clone(),
            outside.clone(),
            13
        )
        .await
        .unwrap_err()
        .downcast_ref::<TaskError>(),
        Some(TaskError::Forbidden)
    ));
    assert_eq!(get(&db, saved.id, access.clone()).await.unwrap(), replaced);
    let other = save(&db, &changes, 1, None, NodeAccess::All, outside, 14)
        .await
        .unwrap();
    assert!(matches!(
        get(&db, other.id, access.clone())
            .await
            .unwrap_err()
            .downcast_ref::<TaskError>(),
        Some(TaskError::NotFound)
    ));
    assert!(matches!(
        delete(&db, &changes, access, vec![saved.id, other.id])
            .await
            .unwrap_err()
            .downcast_ref::<TaskError>(),
        Some(TaskError::NotFound)
    ));
    assert_eq!(list(&db, NodeAccess::All).await.unwrap().len(), 2);
    delete(&db, &changes, NodeAccess::All, vec![saved.id, other.id])
        .await
        .unwrap();
    assert!(list(&db, NodeAccess::All).await.unwrap().is_empty());
    db.close().await.unwrap();
}
#[tokio::test]
async fn task_validation_rejects_bad_cron_references_and_trigger_shape() {
    let (_dir, db) = database().await;
    let changes = TaskChanges::default();
    let mut cases = Vec::new();
    let mut c = config();
    c.name = " ".into();
    cases.push(c);
    let mut c = config();
    c.command = " ".into();
    cases.push(c);
    let mut c = config();
    c.kind = "cron".into();
    c.schedule = Some("* * * * *".into());
    cases.push(c);
    let mut c = config();
    c.kind = "cron".into();
    c.schedule = Some("* * * * * *".into());
    c.cover = "alert_node".into();
    c.server_ids.clear();
    cases.push(c);
    let mut c = config();
    c.schedule = Some("* * * * * *".into());
    cases.push(c);
    let mut c = config();
    c.server_ids = vec![999];
    cases.push(c);
    let mut c = config();
    c.notification_group_id = Some(999);
    cases.push(c);
    for c in cases {
        assert!(matches!(
            save(&db, &changes, 1, None, NodeAccess::All, c, 10)
                .await
                .unwrap_err()
                .downcast_ref::<TaskError>(),
            Some(TaskError::Validation(_))
        ));
    }
    assert!(list(&db, NodeAccess::All).await.unwrap().is_empty());
    db.close().await.unwrap();
}
#[tokio::test]
async fn task_references_prevent_atomic_batch_deletion() {
    let (_dir, db) = database().await;
    let changes = TaskChanges::default();
    let first = save(&db, &changes, 1, None, NodeAccess::All, config(), 1)
        .await
        .unwrap()
        .id;
    let second = save(&db, &changes, 1, None, NodeAccess::All, config(), 1)
        .await
        .unwrap()
        .id;
    for alert in [false, true] {
        db.write(move|tx|{
            let refs=json!([second]).to_string();
            if alert {tx.execute("INSERT INTO alert_rules(id,owner_id,name,rules,failure_task_ids,created_at,updated_at) VALUES(1,1,'rule','[]',?1,0,0)",[refs])?;}
            else {tx.execute("INSERT INTO services(id,owner_id,name,type,target,recover_task_ids,created_at,updated_at) VALUES(1,1,'service','icmp','example.test',?1,0,0)",[refs])?;}
            Ok(())
        }).await.unwrap();
        assert!(matches!(
            delete(&db, &changes, NodeAccess::All, vec![first, second])
                .await
                .unwrap_err()
                .downcast_ref::<TaskError>(),
            Some(TaskError::Conflict)
        ));
        assert_eq!(list(&db, NodeAccess::All).await.unwrap().len(), 2);
        db.write(|tx| {
            tx.execute("DELETE FROM services", [])?;
            tx.execute("DELETE FROM alert_rules", [])?;
            Ok(())
        })
        .await
        .unwrap();
    }
    delete(&db, &changes, NodeAccess::All, vec![first, second])
        .await
        .unwrap();
    db.close().await.unwrap();
}
#[tokio::test]
async fn task_execution_resolves_current_nodes_and_all_three_coverages() {
    let (_dir, db) = database().await;
    let changes = TaskChanges::default();
    for (cover, ids, alert, expected) in [
        ("include", vec![1], None, vec![1]),
        ("exclude", vec![1], None, vec![2]),
        ("alert_node", vec![], Some(2), vec![2]),
    ] {
        let mut c = config();
        c.cover = cover.into();
        c.server_ids = ids;
        let task = save(&db, &changes, 1, None, NodeAccess::All, c, 1)
            .await
            .unwrap();
        let run = execution(&db, task.id, NodeAccess::All, alert, false)
            .await
            .unwrap();
        assert_eq!(
            run.targets.iter().map(|n| n.id).collect::<Vec<_>>(),
            expected
        );
        if cover == "alert_node" {
            assert!(matches!(
                execution(&db, task.id, NodeAccess::All, alert, true)
                    .await
                    .err()
                    .unwrap()
                    .downcast_ref::<TaskError>(),
                Some(TaskError::Conflict)
            ));
        }
    }
    let task = save(&db, &changes, 1, None, NodeAccess::All, config(), 1)
        .await
        .unwrap();
    db.write(|tx| {
        tx.execute("DELETE FROM nodes WHERE id=1", [])?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(execution(&db, task.id, NodeAccess::All, None, true)
        .await
        .unwrap()
        .targets
        .is_empty());
    db.close().await.unwrap();
}
#[tokio::test]
async fn task_run_ids_survive_restart_and_clock_reversal_and_never_overflow() {
    let (dir, db) = database().await;
    let first = allocate_run_id(&db, 1_000).await.unwrap();
    assert_eq!(first, 1_000);
    let second = allocate_run_id(&db, 1_000).await.unwrap();
    assert_eq!(second, 1_001);
    db.close().await.unwrap();
    let db = Database::open(dir.path().join("task.db")).unwrap();
    assert_eq!(allocate_run_id(&db, 10).await.unwrap(), 1_002);
    db.write(|tx| {
        tx.execute(
            "UPDATE settings SET value=?1 WHERE key='_task_run_id'",
            [i64::MAX.to_string()],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(allocate_run_id(&db, 10).await.is_err());
    db.close().await.unwrap();
}
