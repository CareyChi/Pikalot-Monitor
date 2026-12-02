use super::*;
use crate::{
    node, node_management,
    storage::{initialize, migrations, InitOptions},
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

async fn database() -> (tempfile::TempDir, Database) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("nat.db");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "agents.example:443",
            agent_tls: true,
            site_name: "NAT fixture",
            admin_user: "admin",
            password: Some("fake-password"),
        },
    )
    .unwrap();
    let database = Database::open(path).unwrap();
    database
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO nodes(id, uuid, owner_id, name)
                 VALUES (1, 'nat-one', 1, 'one'), (2, 'nat-two', 1, 'two');
                 UPDATE settings SET value = '[\"reserved.example\"]' WHERE key = 'reserved_hosts';
                 UPDATE settings SET value = '\"login.example:8443\"' WHERE key = 'oauth2_callback_host';",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    (directory, database)
}

fn config(domain: &str, server_id: i64) -> NatConfig {
    NatConfig {
        name: "fixture".into(),
        server_id,
        local_address: "127.0.0.1:8080".into(),
        domain: domain.into(),
        enabled: true,
    }
}

async fn create(db: &Database, config: NatConfig) -> Result<NatRule> {
    save(
        db,
        NatWrite::Create { owner_id: 1 },
        NodeAccess::All,
        config,
        Some("panel.example:8008".into()),
        1000,
        |_| {},
    )
    .await
}

#[test]
fn authority_normalization_rejects_non_authorities() {
    for (value, expected) in [
        ("App.Example.:8443", "app.example"),
        ("localhost", "localhost"),
        ("127.0.0.1:80", "127.0.0.1"),
        ("[::1]:443", "::1"),
        ("[2001:db8::1]", "2001:db8::1"),
    ] {
        assert_eq!(host_from_authority(value).as_deref(), Some(expected));
    }
    for value in [
        "https://app.example",
        "app.example/path",
        "user@app.example",
        "app.example:",
        "app.example:0",
        "app.example:65536",
        "app.example..",
        "app.example:abc",
        "::1",
        "[not-ip]:80",
        " app.example ",
    ] {
        assert_eq!(host_from_authority(value), None, "{value}");
    }
}

#[tokio::test]
async fn validation_and_all_reserved_domain_conflicts_are_atomic() {
    let (_directory, db) = database().await;
    for (field, bad) in [
        ("name", ""),
        ("local_address", "http://127.0.0.1:80"),
        ("local_address", "127.0.0.1:0"),
        ("local_address", "host:65536"),
        ("local_address", "::1:80"),
        ("domain", "https://app.example"),
        ("domain", "app.example:80"),
        ("domain", "app.example/path"),
        ("domain", "127.0.0.1"),
        ("domain", "[::1]"),
        ("domain", "LOCALHOST."),
        ("domain", "app.example.."),
        ("server_id", "999"),
    ] {
        let mut input = config("app.example", 1);
        match field {
            "name" => input.name = bad.into(),
            "local_address" => input.local_address = bad.into(),
            "domain" => input.domain = bad.into(),
            "server_id" => input.server_id = bad.parse().unwrap(),
            _ => unreachable!(),
        }
        let error = create(&db, input).await.unwrap_err();
        assert!(
            matches!(error.downcast_ref::<NatError>(), Some(NatError::Validation(fields)) if fields.contains_key(field)),
            "{field}={bad}: {error}"
        );
    }
    for domain in [
        "Reserved.Example.",
        "AGENTS.EXAMPLE",
        "login.example",
        "panel.example",
    ] {
        let error = create(&db, config(domain, 1)).await.unwrap_err();
        assert!(matches!(
            error.downcast_ref::<NatError>(),
            Some(NatError::Conflict)
        ));
    }
    let mut valid = config("App.Example.", 1);
    valid.local_address = "[::1]:8080".into();
    let created = create(&db, valid).await.unwrap();
    assert_eq!(created.config.domain, "app.example");
    assert_eq!(created.created_at, 1000);
    assert_eq!(created.owner_id, 1);
    let duplicate = create(&db, config("APP.EXAMPLE", 2)).await.unwrap_err();
    assert!(matches!(
        duplicate.downcast_ref::<NatError>(),
        Some(NatError::Conflict)
    ));
    assert_eq!(list(&db, NodeAccess::All).await.unwrap().len(), 1);
}

#[tokio::test]
async fn node_scope_checks_old_and_new_rule_in_the_write_transaction() {
    let (_directory, db) = database().await;
    let allowed = create(&db, config("one.example", 1)).await.unwrap();
    let outside = create(&db, config("two.example", 2)).await.unwrap();
    let access = NodeAccess::from_ids(&[1]);
    let visible = list(&db, access.clone()).await.unwrap();
    assert_eq!(visible, vec![allowed.clone()]);
    for write in [
        NatWrite::Create { owner_id: 1 },
        NatWrite::Replace { id: allowed.id },
    ] {
        let error = save(
            &db,
            write,
            access.clone(),
            config("new.example", 2),
            None,
            2000,
            |_| panic!("未提交不得回收"),
        )
        .await
        .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<NatError>(),
            Some(NatError::Forbidden)
        ));
    }
    let error = save(
        &db,
        NatWrite::Replace { id: outside.id },
        access.clone(),
        config("new.example", 1),
        None,
        2000,
        |_| panic!("未提交不得回收"),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<NatError>(),
        Some(NatError::NotFound)
    ));
    let error = delete(&db, vec![allowed.id, outside.id], access, |_| {
        panic!("回滚不得回收")
    })
    .await
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<NatError>(),
        Some(NatError::NotFound)
    ));
    assert_eq!(
        list(&db, NodeAccess::All).await.unwrap(),
        vec![allowed, outside]
    );
}

#[tokio::test]
async fn matching_respects_live_protected_hosts_and_disabled_rules() {
    let (_directory, db) = database().await;
    let rule = create(&db, config("app.example", 1)).await.unwrap();
    assert_eq!(
        matching_rule(&db, "APP.EXAMPLE.:9123".into())
            .await
            .unwrap(),
        Some(rule.clone())
    );
    for (key, value) in [
        ("reserved_hosts", "[\"app.example\"]"),
        ("agent_address", "\"app.example:443\""),
        ("oauth2_callback_host", "\"app.example:8443\""),
    ] {
        db.write(move |tx| {
            tx.execute(
                "UPDATE settings SET value = ?2 WHERE key = ?1",
                [key, value],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            matching_rule(&db, "app.example".into()).await.unwrap(),
            None
        );
        db.write(move |tx| {
            let reset = match key {
                "reserved_hosts" => "[]",
                "agent_address" => "\"agents.example:443\"",
                _ => "\"\"",
            };
            tx.execute(
                "UPDATE settings SET value = ?2 WHERE key = ?1",
                [key, reset],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(matching_rule(&db, "app.example".into())
            .await
            .unwrap()
            .is_some());
    }
    let mut disabled = rule.config;
    disabled.enabled = false;
    save(
        &db,
        NatWrite::Replace { id: rule.id },
        NodeAccess::All,
        disabled,
        None,
        2000,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        matching_rule(&db, "app.example".into()).await.unwrap(),
        None
    );
    assert_eq!(
        matching_rule(&db, "unknown.example".into()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn committed_routing_changes_invalidate_but_names_and_rollbacks_do_not() {
    let (_directory, db) = database().await;
    let rule = create(&db, config("app.example", 1)).await.unwrap();
    let notifications = Arc::new(AtomicUsize::new(0));
    let mut input = rule.config.clone();
    for step in 0..5 {
        match step {
            0 => input.name = "renamed".into(),
            1 => input.server_id = 2,
            2 => input.local_address = "local.example:80".into(),
            3 => input.domain = "new.example".into(),
            4 => input.enabled = false,
            _ => unreachable!(),
        }
        let observed = notifications.clone();
        let expected_id = rule.id;
        save(
            &db,
            NatWrite::Replace { id: rule.id },
            NodeAccess::All,
            input.clone(),
            None,
            2000 + step,
            move |id| {
                assert_eq!(id, expected_id);
                observed.fetch_add(1, Ordering::SeqCst);
            },
        )
        .await
        .unwrap();
        assert_eq!(notifications.load(Ordering::SeqCst), step as usize);
    }
    db.write(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER reject_nat_delete BEFORE DELETE ON nat_rules
             BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(delete(&db, vec![rule.id], NodeAccess::All, |_| panic!(
        "回滚不得回收"
    ))
    .await
    .is_err());
    assert_eq!(list(&db, NodeAccess::All).await.unwrap().len(), 1);
    db.write(|tx| {
        tx.execute_batch("DROP TRIGGER reject_nat_delete")?;
        Ok(())
    })
    .await
    .unwrap();
    let observed = notifications.clone();
    delete(&db, vec![rule.id], NodeAccess::All, move |ids| {
        assert_eq!(ids, vec![rule.id]);
        observed.fetch_add(1, Ordering::SeqCst);
    })
    .await
    .unwrap();
    assert_eq!(notifications.load(Ordering::SeqCst), 5);
    assert!(list(&db, NodeAccess::All).await.unwrap().is_empty());
}

#[tokio::test]
async fn both_node_deletion_paths_disable_rules_in_the_same_transaction() {
    let (_directory, db) = database().await;
    let first = create(&db, config("one.example", 1)).await.unwrap();
    let second = create(&db, config("two.example", 2)).await.unwrap();
    db.write(|tx| {
        tx.execute(
            "UPDATE nodes SET uninstall_request_id = 43 WHERE id = 1",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(!db
        .write(|tx| node::delete_if_uninstall_request_matches_in_tx(tx, 1, 42))
        .await
        .unwrap());
    assert!(list(&db, NodeAccess::All).await.unwrap()[0].config.enabled);
    assert!(db
        .write(|tx| node::delete_if_uninstall_request_matches_in_tx(tx, 1, 43))
        .await
        .unwrap());
    let mut disabled_first = first;
    disabled_first.config.enabled = false;
    assert_eq!(
        list(&db, NodeAccess::All).await.unwrap(),
        vec![disabled_first.clone(), second.clone()]
    );
    db.write(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER reject_nat_disable BEFORE UPDATE OF enabled ON nat_rules
             BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(db
        .write(|tx| node_management::delete_in_tx(tx, &[2], None))
        .await
        .is_err());
    assert!(node_management::is_accessible(&db, 2, None).await.unwrap());
    assert!(list(&db, NodeAccess::All).await.unwrap()[1].config.enabled);
    db.write(|tx| {
        tx.execute_batch("DROP TRIGGER reject_nat_disable")?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(!db
        .write(|tx| node_management::delete_in_tx(tx, &[2, 999], None))
        .await
        .unwrap());
    assert!(list(&db, NodeAccess::All).await.unwrap()[1].config.enabled);
    assert!(db
        .write(|tx| node_management::delete_in_tx(tx, &[2], None))
        .await
        .unwrap());
    let mut disabled_second = second;
    disabled_second.config.enabled = false;
    assert_eq!(
        list(&db, NodeAccess::All).await.unwrap(),
        vec![disabled_first, disabled_second]
    );
}
