use super::*;
use crate::storage::migrations;
use serde_json::json;

struct Fixture {
    _dir: tempfile::TempDir,
    db: Database,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("notifications.db")).unwrap();
        db.migrate(vec![migrations::core()]).await.unwrap();
        db.write(|tx| {
            tx.execute_batch("INSERT INTO users(id,username,password_hash,role,agent_secret)
                VALUES (1,'admin','fake','admin','fake-secret-one'),
                       (2,'legacy-owner','fake','admin','fake-secret-two');
                INSERT INTO settings(key,value) VALUES ('language','\"en\"'),
                    ('ip_change_notify','{\"enabled\":false,\"cover\":\"exclude\",\"server_ids\":[],\"notification_group_id\":null,\"show_full_ip\":false}');")?;
            Ok(())
        }).await.unwrap();
        Self { _dir: dir, db }
    }

    async fn notification(&self, owner: i64) -> Notification {
        save_notification(
            &self.db,
            None,
            owner,
            NotificationConfig {
                name: "fixture".into(),
                url: "http://127.0.0.1/callback".into(),
                ..NotificationConfig::default()
            },
            1000,
        )
        .await
        .unwrap()
    }

    async fn group(&self, name: &str, ids: Vec<i64>) -> NotificationGroup {
        save_group(
            &self.db,
            None,
            1,
            GroupConfig {
                name: name.into(),
                notification_ids: ids,
            },
            1000,
        )
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn group_members_are_transactional_and_owner_is_not_an_acl() {
    let f = Fixture::new().await;
    let first = f.notification(1).await;
    let second = f.notification(2).await;
    let group = f.group("group", vec![second.id, first.id, second.id]).await;
    assert_eq!(group.config.notification_ids, vec![first.id, second.id]);
    let list = list_notifications(&f.db).await.unwrap();
    assert_eq!(list[0].group_ids, vec![group.id]);
    assert_eq!(list[1].owner_id, 2);
    let error = save_group(
        &f.db,
        Some(group.id),
        1,
        GroupConfig {
            name: "must rollback".into(),
            notification_ids: vec![first.id, 999],
        },
        2000,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<NotificationError>(),
        Some(NotificationError::Validation(_))
    ));
    let groups = list_groups(&f.db).await.unwrap();
    assert_eq!(groups[0].config.name, "group");
    assert_eq!(groups[0].config.notification_ids, vec![first.id, second.id]);
    delete_notifications(&f.db, vec![first.id]).await.unwrap();
    let groups = list_groups(&f.db).await.unwrap();
    assert_eq!(groups[0].config.notification_ids, vec![second.id]);
    let (language, ids) = delivery(&f.db, group.id).await.unwrap().unwrap();
    assert_eq!(language, "en");
    assert_eq!(ids, vec![second.id]);
    assert!(delivery_notification(&f.db, group.id, second.id)
        .await
        .unwrap()
        .is_some());
    delete_groups(&f.db, vec![group.id]).await.unwrap();
    assert!(delivery_notification(&f.db, group.id, second.id)
        .await
        .unwrap()
        .is_none());
    assert!(get_notification(&f.db, second.id)
        .await
        .unwrap()
        .unwrap()
        .group_ids
        .is_empty());
}

#[tokio::test]
async fn every_group_reference_blocks_delete_and_batch_failure_rolls_back() {
    let f = Fixture::new().await;
    let free = f.group("free", vec![]).await;
    let referenced = f.group("referenced", vec![]).await;
    for kind in ["service", "task", "rule", "ip"] {
        let id = referenced.id;
        f.db.write(move |tx| {
            match kind {
                "service" => { tx.execute("INSERT INTO services(owner_id,name,target,notification_group_id,created_at,updated_at) VALUES (1,'s','https://example.invalid',?1,0,0)", [id])?; }
                "task" => { tx.execute("INSERT INTO tasks(owner_id,name,type,command,notification_group_id,created_at,updated_at) VALUES (1,'t','trigger','echo fixture',?1,0,0)", [id])?; }
                "rule" => { tx.execute("INSERT INTO alert_rules(owner_id,name,rules,notification_group_id,created_at,updated_at) VALUES (1,'r','[]',?1,0,0)", [id])?; }
                "ip" => { tx.execute("UPDATE settings SET value = json_set(value,'$.notification_group_id',?1) WHERE key='ip_change_notify'", [id])?; }
                _ => unreachable!(),
            }
            Ok(())
        }).await.unwrap();
        let error = delete_groups(&f.db, vec![free.id, referenced.id])
            .await
            .unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<NotificationError>(),
                Some(NotificationError::Referenced)
            ),
            "{kind}"
        );
        assert_eq!(list_groups(&f.db).await.unwrap().len(), 2);
        f.db.write(|tx| {
            tx.execute_batch("DELETE FROM services; DELETE FROM tasks; DELETE FROM alert_rules;
                UPDATE settings SET value=json_set(value,'$.notification_group_id',null) WHERE key='ip_change_notify';")?;
            Ok(())
        }).await.unwrap();
    }
    delete_groups(&f.db, vec![free.id, referenced.id])
        .await
        .unwrap();
    assert!(list_groups(&f.db).await.unwrap().is_empty());
}

#[tokio::test]
async fn notification_update_preserves_attribution_and_atomic_delete() {
    let f = Fixture::new().await;
    let notification = f.notification(2).await;
    let config = NotificationConfig {
        name: "updated".into(),
        url: "http://127.0.0.1/next".into(),
        method: "POST".into(),
        headers: json!({"X-Fixture":"value"}).to_string(),
        body: json!({"text":"#PIKALOT#"}).to_string(),
        verify_tls: false,
        format_units: true,
        ..NotificationConfig::default()
    };
    let saved = save_notification(&f.db, Some(notification.id), 1, config.clone(), 2000)
        .await
        .unwrap();
    assert_eq!(saved.owner_id, 2);
    assert_eq!(saved.created_at, 1000);
    assert_eq!(saved.updated_at, 2000);
    assert_eq!(saved.config, config);
    assert!(delete_notifications(&f.db, vec![notification.id, 999])
        .await
        .is_err());
    assert!(get_notification(&f.db, notification.id)
        .await
        .unwrap()
        .is_some());
}

#[test]
fn notification_fields_reject_invalid_types_and_keep_defined_defaults() {
    let mut config: NotificationConfig =
        serde_json::from_value(json!({"name":"n","url":"http://127.0.0.1"})).unwrap();
    assert_eq!(config.method, "GET");
    assert_eq!(config.content_type, "json");
    assert!(config.verify_tls);
    assert!(!config.format_units);
    config.validate().unwrap();
    config.method = "HEAD".into();
    config.headers = "{\"X\":1}".into();
    config.body = "[]".into();
    let error = config.validate().unwrap_err();
    let Some(NotificationError::Validation(fields)) = error.downcast_ref::<NotificationError>()
    else {
        panic!("expected validation")
    };
    assert_eq!(
        fields.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["body", "headers", "method"]
    );
}
