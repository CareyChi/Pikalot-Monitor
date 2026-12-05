use super::*;
use crate::service::{
    account::{Clock, SESSION_COOKIE_NAME},
    agent::{AgentConfig, AgentHub},
    connection_settings::{self, ConnectionMigrationService},
    data, ext_netcard, ext_traffic, extensions,
    geo::GeoService,
    http::{self, ClientIps, IpSource},
    listeners::{Listeners, LocalPort, PortClosing},
    monitoring, node_config,
    node_removal::{self, NodeRemovalService},
    node_upgrade::{self, NodeUpgradeService},
    presence,
    probe_scheduler::ProbeCleanup,
    realtime, relay, server_management,
    snapshot::SnapshotStore,
    system_settings, theme, waf_management,
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request},
};
use pikalot_core::{
    account,
    api_token::NodeAccess,
    monitoring::{MonitoringEvents, ServiceConfig, ServiceWrite},
    storage::{initialize, Database, InitOptions},
};
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;

struct App {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    router: Router,
    snapshot: SnapshotStore,
    hub: AgentHub,
    removal: NodeRemovalService,
    migration: ConnectionMigrationService,
    stop: CancellationToken,
    geo: tokio::task::JoinHandle<()>,
}

impl App {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("permissions.db");
        initialize(
            &path,
            &extensions::migration_groups(),
            InitOptions {
                panel_port: 8008,
                agent_address: "localhost:8008",
                agent_tls: false,
                site_name: "P5 permissions",
                admin_user: "admin",
                password: Some("fake-password"),
            },
        )
        .unwrap();
        let db = Arc::new(Database::open(path).unwrap());
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO nodes(id, uuid, owner_id, name, hidden_for_guest)
                VALUES (1, 'scope-one', 1, 'one', 1), (2, 'scope-two', 1, 'two', 0);",
            )?;
            tx.execute(
                "INSERT INTO sessions(token_hash, user_id, csrf_token, ip, expires_at)
                VALUES (?1, 1, 'fake-csrf', '127.0.0.1', ?2)",
                (account::hash_token("fake-session"), NOW + 3_600_000),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let hub = AgentHub::with_config(db.clone(), AgentConfig::default(), clock.clone());
        hub.load_from_db().await.unwrap();
        let auth =
            AuthContext::with_clock(db.clone(), clock.clone()).with_relays(hub.relays().clone());
        let snapshot = SnapshotStore::with_clock(db.clone(), hub.clone(), 3, clock);
        snapshot.refresh_once().await.unwrap();
        let listeners = Listeners::new();
        let upgrade = NodeUpgradeService::new(db.clone(), hub.clone());
        let removal = NodeRemovalService::new(db.clone(), hub.clone());
        let migration = ConnectionMigrationService::new(db.clone(), hub.clone(), listeners);
        let stop = CancellationToken::new();
        let (geo_service, geo) =
            GeoService::spawn_for_test(db.clone(), stop.clone(), |_| async { Ok("US".to_owned()) });
        let mut router = http::routes();
        for mount in [
            super::mount,
            crate::service::account::mount,
            relay::mount,
            realtime::mount,
            server_management::mount,
            node_config::mount,
            node_upgrade::mount,
            node_removal::mount,
            connection_settings::mount,
            system_settings::mount,
            theme::mount,
            monitoring::mount,
            extensions::mount,
            ext_traffic::mount,
            ext_netcard::mount,
            data::mount,
            presence::mount,
            waf_management::mount,
        ] {
            router = mount(router);
        }
        let router = http::finish(
            router,
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(auth))
        .layer(Extension(hub.clone()))
        .layer(Extension(snapshot.clone()))
        .layer(Extension(snapshot.presence().clone()))
        .layer(Extension(upgrade))
        .layer(Extension(removal.clone()))
        .layer(Extension(migration.clone()))
        .layer(Extension(geo_service))
        .layer(Extension(MonitoringEvents::default()))
        .layer(Extension(ProbeCleanup::default()))
        .layer(Extension(LocalPort(8008)))
        .layer(Extension(PortClosing(CancellationToken::new())));
        Self {
            _dir: dir,
            db,
            router,
            snapshot,
            hub,
            removal,
            migration,
            stop,
            geo,
        }
    }

    async fn token(&self, scopes: &[&str], nodes: &[i64]) -> String {
        api_token::create(
            &self.db,
            1,
            TokenCreate {
                name: "permissions".into(),
                scopes: scopes.iter().map(|scope| (*scope).into()).collect(),
                server_ids: nodes.to_vec(),
                expires_in_days: 1,
            },
            NOW,
        )
        .await
        .unwrap()
        .token
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::HOST, "localhost:8008")
            .header(header::ORIGIN, "http://localhost:8008");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        } else {
            request = request
                .header(
                    header::COOKIE,
                    format!("{SESSION_COOKIE_NAME}=fake-session"),
                )
                .header("x-csrf-token", "fake-csrf");
        }
        let mut request = request.body(Body::from(body.to_string())).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo("127.0.0.1:9000".parse::<SocketAddr>().unwrap()));
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()))
        };
        (status, body)
    }

    async fn shutdown(self) {
        self.stop.cancel();
        self.geo.await.unwrap();
        self.migration.shutdown().await;
        self.removal.shutdown().await;
        self.hub.shutdown().await;
    }
}

#[tokio::test]
async fn route_matrix_allows_declared_scopes_and_denies_unrelated_tokens() {
    let app = App::new().await;
    let wrong = app.token(&["pikalot:cron:read"], &[]).await;
    let files = [
        "pikalot:server:read",
        "pikalot:server:write",
        "pikalot:server:delete",
    ];
    let cases: &[(&str, &str, &[&str])] = &[
        ("GET", "/api/v1/live", &["pikalot:inventory:read"]),
        ("GET", "/api/v1/meta", &["pikalot:inventory:read"]),
        ("GET", "/api/v1/servers", &["pikalot:inventory:read"]),
        ("GET", "/api/v1/nodes/999/net", &["pikalot:server:read"]),
        (
            "GET",
            "/api/v1/servers/999/config",
            &["pikalot:server:read"],
        ),
        ("PATCH", "/api/v1/servers/999", &["pikalot:server:write"]),
        (
            "POST",
            "/api/v1/servers/999/geo/refresh",
            &["pikalot:server:write"],
        ),
        (
            "PUT",
            "/api/v1/servers/999/config",
            &["pikalot:server:write"],
        ),
        (
            "POST",
            "/api/v1/servers/batch-config",
            &["pikalot:server:write"],
        ),
        (
            "POST",
            "/api/v1/servers/force-update",
            &["pikalot:server:write"],
        ),
        (
            "POST",
            "/api/v1/servers/batch-delete",
            &["pikalot:inventory:delete"],
        ),
        (
            "POST",
            "/api/v1/servers/999/terminal",
            &["pikalot:server:exec"],
        ),
        ("POST", "/api/v1/servers/999/files", &files),
        ("GET", "/api/v1/services", &["pikalot:service:read"]),
        ("POST", "/api/v1/services", &["pikalot:service:write"]),
        ("PUT", "/api/v1/services/999", &["pikalot:service:write"]),
        (
            "POST",
            "/api/v1/services/batch-delete",
            &["pikalot:service:delete"],
        ),
        ("GET", "/api/v1/settings/connection", &["pikalot:admin:*"]),
        ("PUT", "/api/v1/settings/connection", &["pikalot:admin:*"]),
        (
            "POST",
            "/api/v1/settings/connection/retry",
            &["pikalot:admin:*"],
        ),
        (
            "POST",
            "/api/v1/settings/connection/close-ports",
            &["pikalot:admin:*"],
        ),
        ("GET", "/api/v1/settings", &["pikalot:admin:*"]),
        ("PATCH", "/api/v1/settings", &["pikalot:admin:*"]),
        ("GET", "/api/v1/online-users", &["pikalot:admin:*"]),
        (
            "POST",
            "/api/v1/online-users/batch-block",
            &["pikalot:admin:*"],
        ),
        ("GET", "/api/v1/waf", &["pikalot:admin:*"]),
        ("POST", "/api/v1/waf/batch-unblock", &["pikalot:admin:*"]),
        ("GET", "/api/v1/themes", &["pikalot:admin:*"]),
        ("PUT", "/api/v1/themes/fallback", &["pikalot:admin:*"]),
        (
            "POST",
            "/api/v1/themes/missing/activate",
            &["pikalot:admin:*"],
        ),
        (
            "GET",
            "/api/v1/themes/missing/settings",
            &["pikalot:admin:*"],
        ),
        (
            "PUT",
            "/api/v1/themes/missing/settings",
            &["pikalot:admin:*"],
        ),
        (
            "POST",
            "/api/v1/themes/missing/settings/reset",
            &["pikalot:admin:*"],
        ),
        ("POST", "/api/v1/themes/import", &["pikalot:admin:*"]),
        (
            "POST",
            "/api/v1/themes/import/missing/confirm",
            &["pikalot:admin:*"],
        ),
        ("GET", "/api/v1/themes/missing/export", &["pikalot:admin:*"]),
        ("DELETE", "/api/v1/themes/missing", &["pikalot:admin:*"]),
    ];
    for &(method, path, scopes) in cases {
        let (status, body) = app.send(method, path, Some(&wrong), Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {body}");
        let allowed = app.token(scopes, &[]).await;
        let (status, body) = app.send(method, path, Some(&allowed), Value::Null).await;
        assert!(
            ![
                StatusCode::UNAUTHORIZED,
                StatusCode::FORBIDDEN,
                StatusCode::METHOD_NOT_ALLOWED
            ]
            .contains(&status)
                && !status.is_server_error(),
            "{method} {path}: {status} {body}"
        );
    }
    let all = app.token(&["pikalot:*"], &[]).await;
    for (method, path) in [
        ("GET", "/api/v1/profile"),
        ("PATCH", "/api/v1/profile"),
        ("GET", "/api/v1/session"),
        ("DELETE", "/api/v1/session"),
        ("POST", "/api/v1/session/refresh"),
        ("GET", "/api/v1/install-command"),
        ("GET", "/api/v1/api-tokens"),
        ("POST", "/api/v1/api-tokens"),
        ("DELETE", "/api/v1/api-tokens/1"),
        ("GET", "/api/v1/ext/traffic/module"),
        ("PUT", "/api/v1/ext/traffic/module"),
        ("GET", "/api/v1/ext/netcard/module"),
        ("PUT", "/api/v1/ext/netcard/module"),
        ("GET", "/api/v1/ext/traffic/nodes"),
        ("PUT", "/api/v1/ext/traffic/nodes/1"),
        ("DELETE", "/api/v1/ext/traffic/nodes/1"),
        ("PUT", "/api/v1/ext/traffic/nodes/1/calibration"),
        ("DELETE", "/api/v1/ext/traffic/nodes/1/calibration"),
        ("GET", "/api/v1/ext/traffic/summary"),
        ("GET", "/api/v1/ext/netcard/settings"),
        ("PUT", "/api/v1/ext/netcard/settings"),
        ("GET", "/api/v1/ext/netcard/summary"),
    ] {
        let (status, body) = app.send(method, path, Some(&all), Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {body}");
    }
    app.shutdown().await;
}

#[tokio::test]
async fn node_scope_filters_snapshots_before_hashing_and_hides_cached_history() {
    let app = App::new().await;
    let limited = app
        .token(&["pikalot:inventory:read", "pikalot:server:read"], &[1])
        .await;
    let (_, meta) = app
        .send("GET", "/api/v1/meta", Some(&limited), Value::Null)
        .await;
    let (_, live) = app
        .send("GET", "/api/v1/live", Some(&limited), Value::Null)
        .await;
    let (_, nodes) = app
        .send("GET", "/api/v1/servers", Some(&limited), Value::Null)
        .await;
    assert_eq!(meta["data"]["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(meta["data"]["nodes"][0]["id"], 1);
    assert_eq!(nodes["data"].as_array().unwrap().len(), 1);
    assert_eq!(nodes["data"][0]["id"], 1);
    assert_eq!(live["data"]["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(live["data"]["nodes"][0][0], 1);
    assert_eq!(live["data"]["meta"], meta["data"]["hash"]);
    let all_meta = app
        .snapshot
        .build_auth_meta(&NodeAccess::All)
        .await
        .unwrap();
    assert_ne!(
        serde_json::to_value(all_meta).unwrap()["hash"],
        meta["data"]["hash"]
    );
    app.db
        .write(|tx| {
            tx.execute("UPDATE nodes SET name = 'outside changed' WHERE id = 2", [])?;
            Ok(())
        })
        .await
        .unwrap();
    let (_, unchanged) = app
        .send("GET", "/api/v1/meta", Some(&limited), Value::Null)
        .await;
    assert_eq!(meta, unchanged);
    app.snapshot
        .get_auth_net(2, crate::service::snapshot::HistoryRange::Day1, true)
        .await
        .unwrap();
    for path in ["/api/v1/nodes/2/net", "/api/v1/servers/2/config"] {
        assert_eq!(
            app.send("GET", path, Some(&limited), Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        app.send("GET", "/api/v1/nodes/1/net", Some(&limited), Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    app.snapshot.refresh_once().await.unwrap();
    let old_public_hash = app.snapshot.public_snapshot().current_meta_hash.clone();
    assert_eq!(meta["data"]["site"]["resource_history"], false);
    let enabled = app.snapshot.clone().with_resource_history(true);
    enabled.refresh_once().await.unwrap();
    let (_, enabled_meta) = app
        .send("GET", "/api/v1/meta", Some(&limited), Value::Null)
        .await;
    assert_eq!(enabled_meta["data"]["site"]["resource_history"], true);
    assert_ne!(meta["data"]["hash"], enabled_meta["data"]["hash"]);
    assert_ne!(old_public_hash, enabled.public_snapshot().current_meta_hash);
    app.shutdown().await;
}

#[tokio::test]
async fn batch_node_checks_precede_side_effects_and_uninstall_requires_both_scopes() {
    let app = App::new().await;
    let limited = app.token(&["pikalot:*"], &[1]).await;
    for (method, path, body) in [
        (
            "POST",
            "/api/v1/servers/batch-delete",
            json!({"ids":[1,2],"uninstall":false}),
        ),
        (
            "POST",
            "/api/v1/servers/batch-config",
            json!({"ids":[1,2],"config":{}}),
        ),
        ("POST", "/api/v1/servers/force-update", json!({"ids":[1,2]})),
        ("PATCH", "/api/v1/servers/2", json!({"name":"changed"})),
        ("PUT", "/api/v1/servers/2/config", json!({})),
        ("POST", "/api/v1/servers/2/geo/refresh", Value::Null),
        (
            "POST",
            "/api/v1/servers/2/terminal",
            json!({"cols":80,"rows":24}),
        ),
        ("POST", "/api/v1/servers/2/files", Value::Null),
    ] {
        let (status, body) = app.send(method, path, Some(&limited), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {body}");
    }
    let inventory = app.token(&["pikalot:inventory:delete"], &[1]).await;
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/servers/batch-delete",
            Some(&inventory),
            json!({"ids":[1],"uninstall":true})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let count = app
        .db
        .read(|db| Ok(db.query_row("SELECT count(*) FROM nodes", [], |row| row.get::<_, i64>(0))?))
        .await
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/servers/batch-delete",
            Some(&inventory),
            json!({"ids":[1],"uninstall":false})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let ids = app
        .db
        .read(|db| {
            Ok(db
                .prepare("SELECT id FROM nodes ORDER BY id")?
                .query_map([], |row| row.get::<_, i64>(0))?
                .collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap();
    assert_eq!(ids, vec![2]);
    app.shutdown().await;
}

#[tokio::test]
async fn service_cover_checks_filter_reads_and_rollback_mixed_deletes() {
    let app = App::new().await;
    let mut ids = Vec::new();
    for (cover, nodes) in [
        ("include", vec![1]),
        ("include", vec![2]),
        ("exclude", vec![]),
        ("include", vec![1, 2]),
    ] {
        let service = pikalot_core::monitoring::save(
            &app.db,
            &MonitoringEvents::default(),
            ServiceWrite::Create { owner_id: 1 },
            ServiceConfig {
                name: "fixture".into(),
                target: "https://example.invalid".into(),
                cover: cover.into(),
                server_ids: nodes,
                ..ServiceConfig::default()
            },
            NOW,
        )
        .await
        .unwrap();
        ids.push(service.id);
    }
    let limited = app.token(&["pikalot:service:*"], &[1]).await;
    let (status, list) = app
        .send("GET", "/api/v1/services", Some(&limited), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"][0]["id"], ids[0]);
    let config = |cover: &str, nodes: Vec<i64>| json!({"name":"changed","target":"https://example.invalid","cover":cover,"server_ids":nodes});
    for body in [config("exclude", vec![]), config("include", vec![2])] {
        assert_eq!(
            app.send("POST", "/api/v1/services", Some(&limited), body)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        app.send(
            "PUT",
            &format!("/api/v1/services/{}", ids[0]),
            Some(&limited),
            config("include", vec![2])
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for id in &ids[1..] {
        assert_eq!(
            app.send(
                "PUT",
                &format!("/api/v1/services/{id}"),
                Some(&limited),
                config("include", vec![1])
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            app.send(
                "PUT",
                &format!("/api/v1/services/{id}"),
                Some(&limited),
                json!({})
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/services/batch-delete",
            Some(&limited),
            json!({"ids":[ids[0],ids[1]]})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let services = pikalot_core::monitoring::list(&app.db, None, Default::default())
        .await
        .unwrap();
    assert_eq!(services.len(), 4);
    assert!(services
        .iter()
        .all(|service| service.config.name == "fixture"));
    assert_eq!(
        app.send(
            "PUT",
            &format!("/api/v1/services/{}", ids[0]),
            Some(&limited),
            config("include", vec![1])
        )
        .await
        .0,
        StatusCode::OK
    );
    app.shutdown().await;
}

#[tokio::test]
async fn file_relays_require_all_three_scopes() {
    let app = App::new().await;
    let full = [
        "pikalot:server:read",
        "pikalot:server:write",
        "pikalot:server:delete",
    ];
    for missing in 0..3 {
        let scopes: Vec<_> = full
            .iter()
            .enumerate()
            .filter_map(|(index, scope)| (index != missing).then_some(*scope))
            .collect();
        let token = app.token(&scopes, &[1]).await;
        assert_eq!(
            app.send("POST", "/api/v1/servers/1/files", Some(&token), Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    let all = app.token(&full, &[1]).await;
    assert_eq!(
        app.send("POST", "/api/v1/servers/1/files", Some(&all), Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    app.shutdown().await;
}
