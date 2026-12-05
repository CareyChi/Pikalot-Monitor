use super::*;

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
use crate::{
    settings::{load_system_settings, update_system_settings},
    storage::{initialize, migrations, InitOptions},
};
use serde_json::json;

fn fixture() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p5-settings.db");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "localhost:8008",
            agent_tls: false,
            site_name: "P5 test",
            admin_user: "admin",
            password: Some("test-password"),
        },
    )
    .unwrap();
    (dir, Database::open(path).unwrap())
}

#[test]
fn p5_host_formats() {
    for (input, expected) in [
        ("Panel.Example.", "panel.example"),
        ("localhost", "localhost"),
        ("xn--bcher-kva.example", "xn--bcher-kva.example"),
    ] {
        assert_eq!(normalize_hostname(input).as_deref(), Some(expected));
    }
    for value in [
        "",
        ".example",
        "a..example",
        "-a.example",
        "a-.example",
        "https://example.com",
        "example.com:443",
        "127.0.0.1",
        "::1",
        " example.com",
        "example.com/path",
        "a_b.example",
    ] {
        assert!(normalize_hostname(value).is_none(), "{value}");
    }
    assert_eq!(
        normalize_callback_host("Panel.Example.:443").as_deref(),
        Some("panel.example:443")
    );
    assert_eq!(normalize_callback_host("").as_deref(), Some(""));
    for value in [
        "a.example:0",
        "a.example:65536",
        "a.example:-1",
        "a.example:",
        "a.example:abc",
        "a.example:443/path",
    ] {
        assert!(normalize_callback_host(value).is_none(), "{value}");
    }
}

#[tokio::test]
async fn p5_settings_normalize_persist_and_load_committed_values() {
    let (_dir, db) = fixture();
    db.write(|tx| {
        tx.execute("INSERT INTO nodes (id, uuid, owner_id, name) VALUES (1, 'p5-node', 1, 'node')", [])?;
        tx.execute("INSERT INTO notification_groups (id, owner_id, name, created_at, updated_at) VALUES (1, 1, 'group', 0, 0)", [])?;
        Ok(())
    }).await.unwrap();
    let updates = json!({
        "reserved_hosts": ["Panel.Example.", "LOCALHOST"],
        "oauth2_callback_host": "Login.Example.:443",
        "mcp_enabled": true,
        "ip_change_notify": {
            "enabled": true, "cover": "include", "server_ids": [1],
            "notification_group_id": 1, "show_full_ip": true
        }
    });
    let saved = update_system_settings(&db, updates.as_object().unwrap().clone())
        .await
        .unwrap();
    assert_eq!(
        saved["reserved_hosts"],
        json!(["panel.example", "localhost"])
    );
    assert_eq!(saved["oauth2_callback_host"], "login.example:443");
    let runtime = load(&db).await.unwrap();
    assert_eq!(runtime.reserved_hosts, ["panel.example", "localhost"]);
    assert_eq!(runtime.oauth2_callback_host, "login.example:443");
    assert!(runtime.mcp_enabled);
    assert_eq!(runtime.ip_change_notify.server_ids, [1]);
    assert_eq!(runtime.ip_change_notify.notification_group_id, Some(1));

    let disabled_group = json!({"ip_change_notify": {
        "enabled": true, "cover": "exclude", "server_ids": [],
        "notification_group_id": null, "show_full_ip": false
    }, "mcp_enabled": false});
    update_system_settings(&db, disabled_group.as_object().unwrap().clone())
        .await
        .unwrap();
    let runtime = load(&db).await.unwrap();
    assert!(!runtime.mcp_enabled);
    assert_eq!(runtime.ip_change_notify.notification_group_id, None);
    db.close().await.unwrap();
}

#[tokio::test]
async fn p5_settings_reject_invalid_fields_and_references_atomically() {
    let (_dir, db) = fixture();
    let original = load_system_settings(&db).await.unwrap();
    for (key, value, error_key) in [
        ("reserved_hosts", json!([4]), "reserved_hosts.0"),
        ("reserved_hosts", json!("panel.example"), "reserved_hosts"),
        (
            "oauth2_callback_host",
            json!("https://panel.example"),
            "oauth2_callback_host",
        ),
        ("mcp_enabled", json!(1), "mcp_enabled"),
        (
            "ip_change_notify",
            json!({"enabled":true,"cover":"include","server_ids":[],"show_full_ip":false}),
            "ip_change_notify.notification_group_id",
        ),
        (
            "ip_change_notify",
            json!({"enabled": true}),
            "ip_change_notify",
        ),
        (
            "ip_change_notify",
            json!({"enabled":true,"cover":"bad","server_ids":[],"notification_group_id":null,"show_full_ip":false}),
            "ip_change_notify.cover",
        ),
        (
            "ip_change_notify",
            json!({"enabled":true,"cover":"include","server_ids":[999],"notification_group_id":null,"show_full_ip":false}),
            "ip_change_notify.server_ids.0",
        ),
        (
            "ip_change_notify",
            json!({"enabled":true,"cover":"include","server_ids":[],"notification_group_id":999,"show_full_ip":false}),
            "ip_change_notify.notification_group_id",
        ),
    ] {
        let update = json!({"site_name": "must roll back", (key): value});
        let error = update_system_settings(&db, update.as_object().unwrap().clone())
            .await
            .unwrap_err();
        let fields = &error.downcast_ref::<ValidationError>().unwrap().0;
        assert!(fields.contains_key(error_key), "{fields:?}");
        assert_eq!(load_system_settings(&db).await.unwrap(), original);
    }
    db.close().await.unwrap();
}
