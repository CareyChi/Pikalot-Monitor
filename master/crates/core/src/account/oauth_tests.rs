use super::*;
use crate::{
    oauth,
    storage::{initialize, migrations, InitOptions},
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

const NOW: i64 = 1_700_000_000_000;
const PASSWORD: &str = "fixture-password";

async fn setup() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.db");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "panel.example:8008",
            agent_tls: false,
            site_name: "fixture",
            admin_user: "admin",
            password: Some(PASSWORD),
        },
    )
    .unwrap();
    let database = Database::open(path).unwrap();
    (dir, database)
}

async fn prepare(database: &Database, reject: bool) -> PreparedProfileUpdate {
    prepare_profile_update(
        database,
        1,
        ProfileUpdate {
            old_password: PASSWORD.into(),
            reject_password: Some(reject),
            ..ProfileUpdate::default()
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn oauth_profile_guard_uses_bindings_at_commit_and_revokes_sessions_after_commit() {
    let (_dir, database) = setup().await;
    oauth::bind(&database, 1, "alpha".into(), "one".into())
        .await
        .unwrap();
    let session = login(&database, "admin", PASSWORD, "192.0.2.1", NOW)
        .await
        .unwrap();
    let prepared = prepare(&database, true).await;
    oauth::unbind(&database, 1, "alpha".into()).await.unwrap();
    let completed = Arc::new(AtomicUsize::new(0));
    let record = completed.clone();
    assert!(matches!(
        commit_profile_update_with_completion(&database, prepared, move || {
            record.fetch_add(1, Ordering::SeqCst);
        })
        .await,
        Err(ProfileUpdateError::RejectPasswordWithoutOAuth)
    ));
    assert_eq!(completed.load(Ordering::SeqCst), 0);
    assert!(
        !get_profile(&database, 1)
            .await
            .unwrap()
            .unwrap()
            .reject_password
    );
    assert!(matches!(
        authenticate_session(&database, &session.token, "192.0.2.1", NOW)
            .await
            .unwrap(),
        SessionLookup::Valid(_)
    ));

    oauth::bind(&database, 1, "beta".into(), "two".into())
        .await
        .unwrap();
    oauth::bind(&database, 1, "alpha".into(), "one".into())
        .await
        .unwrap();
    let prepared = prepare(&database, true).await;
    let record = completed.clone();
    commit_profile_update_with_completion(&database, prepared, move || {
        record.fetch_add(1, Ordering::SeqCst);
    })
    .await
    .unwrap();
    assert_eq!(completed.load(Ordering::SeqCst), 1);
    let profile = get_profile(&database, 1).await.unwrap().unwrap();
    assert!(profile.reject_password);
    assert_eq!(profile.oauth_bindings, ["alpha", "beta"]);
    assert!(matches!(
        authenticate_session(&database, &session.token, "192.0.2.1", NOW)
            .await
            .unwrap(),
        SessionLookup::InvalidOrExpired
    ));
    assert!(matches!(
        login(&database, "admin", PASSWORD, "192.0.2.1", NOW).await,
        Err(LoginError::Failed { user_id: Some(1) })
    ));
    assert!(oauth::login(
        &database,
        "alpha".into(),
        "one".into(),
        "192.0.2.1".into(),
        NOW
    )
    .await
    .unwrap()
    .is_some());
}

#[tokio::test]
async fn oauth_profile_and_unbind_orders_preserve_at_least_one_login_method() {
    let (_dir, database) = setup().await;
    oauth::bind(&database, 1, "alpha".into(), "one".into())
        .await
        .unwrap();
    oauth::bind(&database, 1, "beta".into(), "two".into())
        .await
        .unwrap();
    let disable = prepare(&database, true).await;
    oauth::unbind(&database, 1, "alpha".into()).await.unwrap();
    commit_profile_update(&database, disable).await.unwrap();
    assert!(matches!(
        oauth::unbind(&database, 1, "beta".into()).await,
        Err(oauth::BindingError::LastBinding)
    ));
    let enable = prepare(&database, false).await;
    assert!(matches!(
        oauth::unbind(&database, 1, "beta".into()).await,
        Err(oauth::BindingError::LastBinding)
    ));
    commit_profile_update(&database, enable).await.unwrap();
    oauth::unbind(&database, 1, "beta".into()).await.unwrap();
    let profile = get_profile(&database, 1).await.unwrap().unwrap();
    assert!(!profile.reject_password);
    assert!(profile.oauth_bindings.is_empty());
}
