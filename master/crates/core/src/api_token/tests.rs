use super::*;
use crate::storage::migrations;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const NOW: i64 = 1_700_000_000_000;

async fn database() -> (tempfile::TempDir, Database) {
    let directory = tempfile::tempdir().unwrap();
    let database = Database::open(directory.path().join("token.db")).unwrap();
    database.migrate(vec![migrations::core()]).await.unwrap();
    database
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO users(id, username, password_hash, role, agent_secret)
            VALUES (1, 'admin', 'fixture-hash', 'admin', 'fixture-admin-secret'),
                   (2, 'legacy', 'fixture-hash', 'member', 'fixture-legacy-secret');
            INSERT INTO nodes(id, uuid, owner_id, name) VALUES
            (1, '00000000-0000-4000-8000-000000000001', 1, 'one'),
            (2, '00000000-0000-4000-8000-000000000002', 1, 'two');",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    (directory, database)
}

fn input(scopes: &[&str], ids: &[i64], days: i64) -> TokenCreate {
    TokenCreate {
        name: "fixture".into(),
        scopes: scopes.iter().map(|scope| (*scope).into()).collect(),
        server_ids: ids.to_vec(),
        expires_in_days: days,
    }
}

#[test]
fn scopes_and_node_access_use_exact_resources_and_explicit_coverage() {
    let scoped = vec!["pikalot:server:*".into(), "pikalot:inventory:read".into()];
    assert!(allows_scope(&scoped, "pikalot:server:exec"));
    assert!(allows_scope(&scoped, "pikalot:inventory:read"));
    assert!(!allows_scope(&scoped, "pikalot:inventory:delete"));
    assert!(!allows_scope(&scoped, "pikalot:admin:*"));
    assert!(!allows_scope(
        &["pikalot:server".into()],
        "pikalot:server:read"
    ));
    assert!(allows_scope(&["pikalot:*".into()], "pikalot:admin:*"));
    for scope in [
        "pikalot:*",
        "pikalot:admin:*",
        "pikalot:notification-group:write",
        "pikalot:cron:exec",
    ] {
        assert!(valid_scope(scope), "{scope}");
    }
    for scope in [
        "pikalot:admin:read",
        "pikalot:inventory:write",
        "pikalot:service:exec",
        "pikalot:server:read:extra",
        "*",
    ] {
        assert!(!valid_scope(scope), "{scope}");
    }
    let access = NodeAccess::from_ids(&[2, 1, 2]);
    assert!(access.allows_all(&[1, 2]));
    assert!(!access.allows(3));
    assert!(access.allows_cover("include", &[2]));
    assert!(!access.allows_cover("include", &[3]));
    assert!(!access.allows_cover("exclude", &[3]));
    assert!(!access.allows_cover("alert_node", &[]));
    assert!(NodeAccess::All.allows_cover("exclude", &[]));
    assert_eq!(NodeAccess::from_ids(&[]), NodeAccess::All);
}

#[tokio::test]
async fn token_lifecycle_stores_only_hash_and_updates_last_use() {
    let (_directory, db) = database().await;
    let created = create(&db, 1, input(&["pikalot:server:read"], &[2, 2], 1), NOW)
        .await
        .unwrap();
    assert_eq!(created.token.len(), 36);
    assert!(created.token.starts_with("pkl_"));
    assert!(created.token[4..]
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    let expected = account::hash_token(&created.token);
    let stored: String = db
        .read(|connection| {
            Ok(connection.query_row("SELECT token_hash FROM api_tokens", [], |row| row.get(0))?)
        })
        .await
        .unwrap();
    assert_eq!(stored, expected);
    assert_ne!(stored, created.token);
    let initial = list(&db, 1).await.unwrap();
    assert_eq!(initial[0].last_used_at, None);
    assert_eq!(initial[0].expires_at, Some(NOW + DAY_MS));
    assert_eq!(initial[0].server_ids, [2]);
    let json = serde_json::to_string(&initial).unwrap();
    assert!(!json.contains(&created.token));
    assert!(!json.contains("token_hash"));
    let auth = authenticate(&db, &created.token, NOW + 17)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(auth.user.role, Role::Admin);
    assert!(auth.allows("pikalot:server:read"));
    assert!(!auth.allows("pikalot:server:write"));
    assert!(auth.nodes.allows(2));
    assert!(!auth.nodes.allows(1));
    assert_eq!(list(&db, 1).await.unwrap()[0].last_used_at, Some(NOW + 17));
    assert!(authenticate(&db, &created.token, NOW + DAY_MS)
        .await
        .unwrap()
        .is_none());
    assert_eq!(list(&db, 1).await.unwrap()[0].last_used_at, Some(NOW + 17));
    assert!(list(&db, 2).await.unwrap().is_empty());
    db.close().await.unwrap();
}

#[tokio::test]
async fn revocation_and_role_changes_invalidate_tokens() {
    let (_directory, db) = database().await;
    assert!(matches!(
        create(&db, 2, input(&["pikalot:*"], &[], 0), NOW)
            .await
            .err()
            .unwrap()
            .downcast_ref::<TokenError>(),
        Some(TokenError::Forbidden)
    ));
    let created = create(&db, 1, input(&["pikalot:*"], &[], 0), NOW)
        .await
        .unwrap();
    let auth = authenticate(&db, &created.token, NOW)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active_expiry(&db, &auth, NOW).await.unwrap(), Some(None));
    db.write(|tx| {
        tx.execute("UPDATE users SET role = 'member' WHERE id = 1", [])?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(authenticate(&db, &created.token, NOW + 1)
        .await
        .unwrap()
        .is_none());
    assert_eq!(active_expiry(&db, &auth, NOW + 1).await.unwrap(), None);
    db.write(|tx| {
        tx.execute("UPDATE users SET role = 'admin' WHERE id = 1", [])?;
        Ok(())
    })
    .await
    .unwrap();
    let revoked = Arc::new(AtomicBool::new(false));
    let completed = revoked.clone();
    revoke(&db, 1, created.id, move || {
        completed.store(true, Ordering::SeqCst)
    })
    .await
    .unwrap();
    assert!(revoked.load(Ordering::SeqCst));
    assert!(authenticate(&db, &created.token, NOW + 2)
        .await
        .unwrap()
        .is_none());
    assert_eq!(active_expiry(&db, &auth, NOW + 2).await.unwrap(), None);
    assert!(matches!(
        revoke(&db, 1, created.id, || {})
            .await
            .err()
            .unwrap()
            .downcast_ref::<TokenError>(),
        Some(TokenError::NotFound)
    ));
    db.close().await.unwrap();
}

#[tokio::test]
async fn validates_creation_and_rejects_malformed_credentials() {
    let (_directory, db) = database().await;
    let mut cases = vec![
        input(&[], &[], 0),
        input(&["pikalot:server:unknown"], &[], 0),
        input(&["pikalot:server:read"], &[999], 0),
        input(&["pikalot:server:read"], &[0], 0),
        input(&["pikalot:server:read"], &[], -1),
        input(&["pikalot:server:read"], &[], 3651),
        input(&["pikalot:server:read"; 33], &[], 0),
        input(&["pikalot:server:read"], &vec![1; 1001], 0),
    ];
    let mut blank = input(&["pikalot:*"], &[], 0);
    blank.name = " ".into();
    cases.push(blank);
    let mut long = input(&["pikalot:*"], &[], 0);
    long.name = "界".repeat(43);
    cases.push(long);
    for case in cases {
        assert!(matches!(
            create(&db, 1, case, NOW)
                .await
                .err()
                .unwrap()
                .downcast_ref::<TokenError>(),
            Some(TokenError::Validation(_))
        ));
    }
    assert!(list(&db, 1).await.unwrap().is_empty());
    for token in [
        "",
        "pkl_",
        "pkl_0123456789012345678901234567890xyz",
        "pkl_0123456789012345678901234567890123",
    ] {
        assert!(authenticate(&db, token, NOW).await.unwrap().is_none());
    }
    let defaults: TokenCreate =
        serde_json::from_str(r#"{"name":"default","scopes":["pikalot:server:read"]}"#).unwrap();
    assert_eq!(defaults.expires_in_days, 90);
    assert!(defaults.server_ids.is_empty());
    db.close().await.unwrap();
}

#[tokio::test]
async fn authentication_lookup_uses_the_hash_index() {
    let (_directory, db) = database().await;
    db.read(|connection| {
        let mut statement = connection.prepare(&format!("EXPLAIN QUERY PLAN {LOOKUP_TOKEN}"))?;
        let plan = statement
            .query_map(params!["fixture-hash", NOW], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(
            plan.iter()
                .all(|line| !line.to_ascii_uppercase().contains("SCAN")),
            "{plan:?}"
        );
        assert!(
            plan.iter().any(|line| line.contains("token_hash=?")),
            "{plan:?}"
        );
        assert!(plan.iter().all(|line| line.contains("SEARCH")), "{plan:?}");
        Ok(())
    })
    .await
    .unwrap();
    db.close().await.unwrap();
}
