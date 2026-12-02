use super::*;
use crate::{
    account::{self, SessionLookup},
    storage::{initialize, migrations, InitOptions},
};

const NOW: i64 = 1_700_000_000_000;
const IP: &str = "192.0.2.1";

pub(super) async fn setup() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oauth.db");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "panel.example:8008",
            agent_tls: false,
            site_name: "fixture",
            admin_user: "admin",
            password: Some("fixture-password"),
        },
    )
    .unwrap();
    let database = Database::open(path).unwrap();
    database.write(|tx| {
        tx.execute_batch(
            "INSERT INTO users (username, password_hash, role, agent_secret)
             SELECT 'other', password_hash, 'admin', 'fixture-other-secret' FROM users WHERE id = 1;
             INSERT INTO users (username, password_hash, role, agent_secret)
             SELECT 'legacy-member', password_hash, 'member', 'fixture-member-secret' FROM users WHERE id = 1;"
        )?;
        Ok(())
    }).await.unwrap();
    (dir, database)
}

#[tokio::test]
async fn oauth_bindings_enforce_both_unique_boundaries_in_the_write_transaction() {
    let (_dir, database) = setup().await;
    bind(&database, 1, "alpha".into(), "account-1".into())
        .await
        .unwrap();
    for (user, external) in [(1, "account-1"), (1, "account-2"), (2, "account-1")] {
        assert!(matches!(
            bind(&database, user, "alpha".into(), external.into()).await,
            Err(BindingError::AlreadyBound)
        ));
    }
    for user in [3, 999] {
        assert!(matches!(
            bind(&database, user, "alpha".into(), "unclaimed".into()).await,
            Err(BindingError::NotFound)
        ));
    }
    let (one, two) = tokio::join!(
        bind(&database, 1, "beta".into(), "shared".into()),
        bind(&database, 2, "beta".into(), "shared".into()),
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    assert!(matches!(
        one.err().or(two.err()),
        Some(BindingError::AlreadyBound)
    ));
    database
        .read(|connection| {
            assert!(has_binding(connection, 1)?);
            assert!(!has_binding(connection, 3)?);
            let names = bindings(connection, 1)?;
            assert!(names.contains(&"alpha".to_owned()));
            assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
            assert_eq!(
                connection.query_row("SELECT count(*) FROM oauth_bindings", [], |row| row
                    .get::<_, i64>(0))?,
                2
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn oauth_login_uses_bound_admin_even_with_password_disabled_and_never_creates_users() {
    let (_dir, database) = setup().await;
    bind(&database, 1, "alpha".into(), "account-1".into())
        .await
        .unwrap();
    database
        .write(|tx| {
            tx.execute("UPDATE users SET reject_password = 1 WHERE id = 1", [])?;
            tx.execute(
                "INSERT INTO oauth_bindings VALUES ('legacy', 'member', 3)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    for (provider, external) in [
        ("alpha", "unknown"),
        ("unknown", "account-1"),
        ("legacy", "member"),
    ] {
        assert!(
            login(&database, provider.into(), external.into(), IP.into(), NOW)
                .await
                .unwrap()
                .is_none()
        );
    }
    let created = login(
        &database,
        "alpha".into(),
        "account-1".into(),
        IP.into(),
        NOW,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(created.session.user.id, 1);
    assert_eq!(created.session.user.role, Role::Admin);
    assert_eq!(created.session.expires_at, NOW + SESSION_TTL_MS);
    assert_eq!(created.session.token_hash, hash_token(&created.token));
    assert_ne!(created.session.token_hash, created.token);
    assert!(matches!(
        account::authenticate_session(&database, &created.token, IP, NOW)
            .await
            .unwrap(),
        SessionLookup::Valid(_)
    ));
    assert!(matches!(
        account::authenticate_session(&database, &created.token, "192.0.2.2", NOW)
            .await
            .unwrap(),
        SessionLookup::IpMismatch
    ));
    database
        .read(|connection| {
            assert_eq!(
                connection
                    .query_row("SELECT count(*) FROM users", [], |row| row.get::<_, i64>(0))?,
                3
            );
            assert_eq!(
                connection.query_row("SELECT count(*) FROM sessions", [], |row| row
                    .get::<_, i64>(0))?,
                1
            );
            assert_eq!(
                connection.query_row(
                    "SELECT last_login_at FROM users WHERE id = 1",
                    [],
                    |row| row.get::<_, i64>(0)
                )?,
                NOW
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn oauth_unbind_guards_last_binding_only_when_password_is_disabled() {
    let (_dir, database) = setup().await;
    bind(&database, 1, "alpha".into(), "one".into())
        .await
        .unwrap();
    database
        .write(|tx| {
            tx.execute("UPDATE users SET reject_password = 1 WHERE id = 1", [])?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(matches!(
        unbind(&database, 1, "alpha".into()).await,
        Err(BindingError::LastBinding)
    ));
    bind(&database, 1, "beta".into(), "two".into())
        .await
        .unwrap();
    unbind(&database, 1, "alpha".into()).await.unwrap();
    assert!(matches!(
        unbind(&database, 1, "alpha".into()).await,
        Err(BindingError::NotFound)
    ));
    assert!(matches!(
        unbind(&database, 2, "beta".into()).await,
        Err(BindingError::NotFound)
    ));
    assert!(matches!(
        unbind(&database, 1, "beta".into()).await,
        Err(BindingError::LastBinding)
    ));
    database
        .write(|tx| {
            tx.execute("UPDATE users SET reject_password = 0 WHERE id = 1", [])?;
            Ok(())
        })
        .await
        .unwrap();
    unbind(&database, 1, "beta".into()).await.unwrap();
    assert!(!database
        .read(|connection| has_binding(connection, 1))
        .await
        .unwrap());
}
