use super::*;
use crate::{
    node_management,
    storage::{initialize, migrations, InitOptions},
};

async fn database() -> (tempfile::TempDir, Database) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("ddns.db");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "localhost:8008",
            agent_tls: false,
            site_name: "DDNS fixture",
            admin_user: "admin",
            password: Some("fixture-password"),
        },
    )
    .unwrap();
    let db = Database::open(path).unwrap();
    db.write(|tx| {
        tx.execute(
            "INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'ddns-node',1,'fixture')",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    (directory, db)
}

fn config(provider: &str) -> DdnsConfig {
    DdnsConfig {
        name: "fixture".into(),
        provider: provider.into(),
        domains: vec!["app.example".into()],
        ..Default::default()
    }
}

async fn create(db: &Database, provider: &str) -> DdnsProfile {
    save(
        db,
        None,
        1,
        config(provider),
        Some("fake-secret".into()),
        1000,
    )
    .await
    .unwrap()
}

fn fields(error: Box<dyn std::error::Error + Send + Sync>) -> BTreeMap<String, String> {
    match *error.downcast::<DdnsError>().unwrap() {
        DdnsError::Validation(fields) => fields,
        _ => panic!("expected validation"),
    }
}

#[tokio::test]
async fn defaults_normalization_nullable_fields_and_secret_omission_are_preserved() {
    let (_directory, db) = database().await;
    let mut input = config("cloudflare");
    input.domains = vec!["App.Example.".into()];
    let saved = save(
        &db,
        None,
        1,
        input,
        Some("private-fixture-secret".into()),
        1000,
    )
    .await
    .unwrap();
    assert_eq!(saved.config.domains, ["app.example"]);
    assert_eq!(saved.config.max_retries, 3);
    assert!(saved.config.enable_ipv4);
    assert!(!saved.config.enable_ipv6);
    assert!(saved.has_access_secret);
    let json = serde_json::to_value(&saved).unwrap();
    assert!(json.get("access_secret").is_none());
    assert!(json["access_id"].is_null());
    assert!(json["webhook_method"].is_null());
    assert!(!json.to_string().contains("private-fixture-secret"));
    let mut input = saved.config;
    input.name = "renamed".into();
    let updated = save(&db, Some(saved.id), 999, input.clone(), None, 2000)
        .await
        .unwrap();
    assert_eq!(updated.owner_id, 1);
    assert_eq!(updated.created_at, 1000);
    assert_eq!(updated.updated_at, 2000);
    assert!(updated.has_access_secret);
    let id = saved.id;
    assert_eq!(
        db.read(move |connection| Ok(find(connection, id)?.unwrap().access_secret))
            .await
            .unwrap()
            .as_deref(),
        Some("private-fixture-secret")
    );
    let error = save(&db, Some(id), 1, input, Some(String::new()), 3000)
        .await
        .unwrap_err();
    assert_eq!(fields(error)["access_secret"], "required");
    assert_eq!(get(&db, id).await.unwrap().unwrap(), updated);
    assert_eq!(list(&db).await.unwrap(), [updated]);
}

#[tokio::test]
async fn provider_and_field_validation_returns_specific_errors_without_writes() {
    let (_directory, db) = database().await;
    for provider in ["cloudflare", "tencentcloud", "he"] {
        let error = save(&db, None, 1, config(provider), None, 0)
            .await
            .unwrap_err();
        assert_eq!(fields(error)["access_secret"], "required");
    }
    for domain in [
        "",
        "example..com",
        "https://example.com",
        "example.com:80",
        "192.0.2.1",
        "中文.example",
    ] {
        let mut input = config("dummy");
        input.domains = vec![domain.into()];
        let error = save(&db, None, 1, input, None, 0).await.unwrap_err();
        assert_eq!(fields(error)["domains"], "invalid", "{domain}");
    }
    for (field, input) in [
        (
            "name",
            DdnsConfig {
                name: " ".into(),
                ..config("dummy")
            },
        ),
        ("provider", config("unknown")),
        (
            "domains",
            DdnsConfig {
                domains: vec![],
                ..config("dummy")
            },
        ),
        (
            "max_retries",
            DdnsConfig {
                max_retries: 0,
                ..config("dummy")
            },
        ),
        ("access_id", config("tencentcloud")),
        (
            "webhook_method",
            DdnsConfig {
                webhook_method: Some("TRACE".into()),
                ..config("dummy")
            },
        ),
        (
            "webhook_headers",
            DdnsConfig {
                webhook_headers: Some("{\"x\":1}".into()),
                ..config("dummy")
            },
        ),
        (
            "webhook_body",
            DdnsConfig {
                webhook_body: Some("[]".into()),
                ..config("dummy")
            },
        ),
    ] {
        let error = save(&db, None, 1, input, Some("fake-secret".into()), 0)
            .await
            .unwrap_err();
        assert!(fields(error).contains_key(field), "{field}");
    }
    assert!(list(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn webhook_null_defaults_and_explicit_secret_clear_follow_the_contract() {
    let (_directory, db) = database().await;
    let mut input = config("webhook");
    assert_eq!(
        fields(
            save(&db, None, 1, input.clone(), None, 0)
                .await
                .unwrap_err()
        )["webhook_url"],
        "required"
    );
    input.webhook_url = Some("http://127.0.0.1:8000/?ip=#IP#".into());
    let created = save(&db, None, 1, input.clone(), Some("secret".into()), 1)
        .await
        .unwrap();
    let webhook = created.config.webhook();
    assert_eq!(webhook.method, "GET");
    assert_eq!(webhook.content_type, "json");
    assert_eq!(webhook.headers, "{}");
    assert_eq!(webhook.body, "{}");
    assert!(created.config.webhook_method.is_none());
    let cleared = save(&db, Some(created.id), 1, input, Some(String::new()), 2)
        .await
        .unwrap();
    assert!(!cleared.has_access_secret);
}

#[tokio::test]
async fn node_references_and_override_domains_are_checked_in_the_update_transaction() {
    let (_directory, db) = database().await;
    let first = create(&db, "dummy").await;
    let second = create(&db, "dummy").await;
    let override_key = first.id.to_string();
    let saved = node_management::update(
        &db,
        1,
        None,
        NodePatch {
            enable_ddns: Some(true),
            ddns_profile_ids: Some(vec![first.id, second.id]),
            ddns_domain_override: Some(Some(BTreeMap::from([(
                override_key.clone(),
                vec!["Override.Example.".into()],
            )]))),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .unwrap();
    let saved = serde_json::to_value(saved).unwrap();
    assert_eq!(
        saved["ddns_domain_override"][&override_key][0],
        "override.example"
    );
    let targets = for_node(&db, 1).await.unwrap();
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].profile.config.domains, ["override.example"]);
    assert_eq!(targets[1].profile.config.domains, ["app.example"]);
    for (field, expected, patch) in [
        (
            "ddns_profile_ids",
            "invalid_reference",
            NodePatch {
                ddns_profile_ids: Some(vec![999]),
                ..Default::default()
            },
        ),
        (
            "ddns_domain_override",
            "invalid_reference",
            NodePatch {
                ddns_domain_override: Some(Some(BTreeMap::from([(
                    "999".into(),
                    vec!["bad..example".into()],
                )]))),
                ..Default::default()
            },
        ),
        (
            "ddns_domain_override",
            "invalid",
            NodePatch {
                ddns_domain_override: Some(Some(BTreeMap::from([(
                    format!("0{}", first.id),
                    vec!["app.example".into()],
                )]))),
                ..Default::default()
            },
        ),
        (
            "ddns_domain_override",
            "invalid",
            NodePatch {
                ddns_domain_override: Some(Some(BTreeMap::from([(
                    override_key,
                    vec!["bad..example".into()],
                )]))),
                ..Default::default()
            },
        ),
    ] {
        let error = node_management::update(
            &db,
            1,
            None,
            NodePatch {
                name: Some("must-rollback".into()),
                ..patch
            },
        )
        .await
        .err()
        .unwrap();
        assert_eq!(fields(error)[field], expected);
        assert_eq!(
            serde_json::to_value(node_management::get(&db, 1).await.unwrap().unwrap()).unwrap()
                ["name"],
            "fixture"
        );
    }
    node_management::update(
        &db,
        1,
        None,
        NodePatch {
            enable_ddns: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(for_node(&db, 1).await.unwrap().is_empty());
    assert!(node_management::get(&db, 999).await.unwrap().is_none());
}

#[tokio::test]
async fn deletion_is_atomic_and_removes_profiles_and_overrides_from_nodes() {
    let (_directory, db) = database().await;
    let one = create(&db, "dummy").await;
    let two = create(&db, "dummy").await;
    node_management::update(
        &db,
        1,
        None,
        NodePatch {
            enable_ddns: Some(true),
            ddns_profile_ids: Some(vec![one.id, two.id]),
            ddns_domain_override: Some(Some(BTreeMap::from([
                (one.id.to_string(), vec!["one.example".into()]),
                (two.id.to_string(), vec!["two.example".into()]),
            ]))),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        delete(&db, vec![one.id, 999])
            .await
            .unwrap_err()
            .downcast_ref::<DdnsError>(),
        Some(DdnsError::NotFound)
    ));
    assert_eq!(list(&db).await.unwrap().len(), 2);
    db.write(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER reject_ddns_delete BEFORE DELETE ON ddns_profiles
            BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(delete(&db, vec![one.id]).await.is_err());
    assert_eq!(for_node(&db, 1).await.unwrap().len(), 2);
    db.write(|tx| {
        tx.execute_batch("DROP TRIGGER reject_ddns_delete")?;
        Ok(())
    })
    .await
    .unwrap();
    delete(&db, vec![one.id]).await.unwrap();
    assert_eq!(list(&db).await.unwrap(), std::slice::from_ref(&two));
    let node = serde_json::to_value(node_management::get(&db, 1).await.unwrap().unwrap()).unwrap();
    assert_eq!(node["ddns_profile_ids"], serde_json::json!([two.id]));
    assert!(node["ddns_domain_override"]
        .get(one.id.to_string())
        .is_none());
    assert_eq!(
        node["ddns_domain_override"][two.id.to_string()][0],
        "two.example"
    );
    assert_eq!(node["enable_ddns"], true);
    assert_eq!(
        for_node(&db, 1).await.unwrap()[0].profile.config.domains,
        ["two.example"]
    );
}

#[tokio::test]
async fn empty_override_replaces_profile_domains_and_no_node_does_no_work() {
    let (_directory, db) = database().await;
    let profile = create(&db, "dummy").await;
    node_management::update(
        &db,
        1,
        None,
        NodePatch {
            enable_ddns: Some(true),
            ddns_profile_ids: Some(vec![profile.id, profile.id]),
            ddns_domain_override: Some(Some(BTreeMap::from([(profile.id.to_string(), vec![])]))),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let targets = for_node(&db, 1).await.unwrap();
    assert_eq!(targets.len(), 1);
    assert!(targets[0].profile.config.domains.is_empty());
    assert!(for_node(&db, 999).await.unwrap().is_empty());
    assert!(matches!(
        save(&db, Some(999), 1, config("dummy"), None, 0)
            .await
            .unwrap_err()
            .downcast_ref::<DdnsError>(),
        Some(DdnsError::NotFound)
    ));
}

#[tokio::test]
async fn webhook_validation_uses_merged_secret_and_rolls_back_rejection() {
    let (_directory, db) = database().await;
    let mut input = config("webhook");
    input.webhook_url = Some("http://#ACCESS_SECRET#:9/".into());
    let saved = save(&db, None, 1, input, Some("127.0.0.1".into()), 1000)
        .await
        .unwrap();
    let mut changed = saved.config;
    changed.name = "renamed".into();
    changed.domains = vec!["App.Example.".into()];
    let updated = save_with_validation(
        &db,
        Some(saved.id),
        1,
        changed.clone(),
        None,
        2000,
        |config, secret| {
            assert_eq!(secret, Some("127.0.0.1"));
            assert_eq!(config.domains, ["app.example"]);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.config.name, "renamed");
    assert!(updated.has_access_secret);
    changed.name = "must not save".into();
    changed.domains = vec!["other.example".into()];
    let error = save_with_validation(
        &db,
        Some(saved.id),
        1,
        changed,
        Some(String::new()),
        3000,
        |_, secret| {
            assert_eq!(secret, Some(""));
            Err(
                DdnsError::Validation(BTreeMap::from([("webhook_url".into(), "invalid".into())]))
                    .into(),
            )
        },
    )
    .await
    .unwrap_err();
    assert_eq!(fields(error)["webhook_url"], "invalid");
    assert_eq!(get(&db, saved.id).await.unwrap(), Some(updated));
    let id = saved.id;
    assert_eq!(
        db.read(move |connection| Ok(find(connection, id)?.unwrap().access_secret))
            .await
            .unwrap()
            .as_deref(),
        Some("127.0.0.1")
    );
}
