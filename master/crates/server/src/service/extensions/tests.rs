use super::*;
use crate::service::{
    agent::AgentHub,
    http::{self, ClientIps, IpSource},
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{Request, StatusCode},
    response::IntoResponse,
};
use pikalot_core::{
    account::{login, CreatedSession},
    monitoring,
    storage::{initialize, InitOptions},
};
use serde_json::json;
use std::{net::SocketAddr, time::Duration};
use tower::ServiceExt;

#[test]
fn exposure_requires_enabled_and_declared_and_required_cannot_be_disabled() {
    let traffic = ["traffic".to_owned()];
    for declared in [false, true] {
        let optional = if declared { traffic.as_slice() } else { &[] };
        let dependency = Module::Traffic.matches(&[], optional);
        assert_eq!(dependency.used(), declared);
        for enabled in [false, true] {
            assert_eq!(dependency.open(enabled), declared && enabled);
            assert!(dependency.validate(enabled).is_ok());
        }
    }
    let required = Module::Traffic.matches(&traffic, &[]);
    assert!(required.open(true));
    assert!(required.validate(true).is_ok());
    assert_eq!(
        required
            .validate(false)
            .unwrap_err()
            .into_response()
            .status(),
        StatusCode::CONFLICT
    );
}

fn fixture() -> (tempfile::TempDir, Arc<Database>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    initialize(
        &path,
        &migration_groups(),
        InitOptions {
            panel_port: 8008,
            agent_address: "example.com:8008",
            agent_tls: false,
            site_name: "测试",
            admin_user: "admin",
            password: Some("test-password"),
        },
    )
    .unwrap();
    (dir, Arc::new(Database::open(path).unwrap()))
}

async fn request(
    router: &Router,
    method: &str,
    path: &str,
    body: Value,
    session: Option<&CreatedSession>,
    csrf: bool,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
        .header("content-type", "application/json");
    if let Some(session) = session {
        request = request.header("cookie", format!("pikalot_session={}", session.token));
        if csrf {
            request = request.header("x-csrf-token", &session.session.csrf_token);
        }
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 32768).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn module_api_enforces_access_and_updates_both_meta_responses() {
    let (_dir, db) = fixture();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO users (username, password_hash, role, agent_secret)
                 SELECT 'member', password_hash, 'member', 'test-member-secret' FROM users WHERE id = 1;
             INSERT INTO ext_traffic_records (node_id, ts) VALUES (1, 0);",
        )?;
        Ok(())
    }).await.unwrap();
    let admin = login(&db, "admin", "test-password", "127.0.0.1", 1000)
        .await
        .unwrap();
    assert!(login(&db, "member", "test-password", "127.0.0.1", 1000)
        .await
        .is_err());
    let context = AuthContext::with_clock(db.clone(), Arc::new(|| 1000));
    let hub = AgentHub::new(db.clone());
    let snapshot = SnapshotStore::new(db.clone(), hub, 3);
    snapshot.refresh_once().await.unwrap();
    let ips = ClientIps::new(
        vec![],
        IpSource::new(true, String::new()).unwrap(),
        IpSource::new(true, String::new()).unwrap(),
    );
    let router = http::finish(mount(super::super::realtime::mount(http::routes())), ips)
        .layer(Extension(context))
        .layer(Extension(snapshot.clone()))
        .layer(Extension(Arc::new(
            ext_traffic::TrafficRecorder::load_from_db(&db)
                .await
                .unwrap(),
        )));

    const TRAFFIC: &str = "/api/v1/ext/traffic/module";
    const NETCARD: &str = "/api/v1/ext/netcard/module";
    let off = json!({"enabled": false});
    for (method, path, body, session, csrf, expected, code) in [
        (
            "GET",
            TRAFFIC,
            Value::Null,
            None,
            false,
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
        ),
        (
            "PUT",
            TRAFFIC,
            off.clone(),
            Some(&admin),
            false,
            StatusCode::FORBIDDEN,
            "CSRF_INVALID",
        ),
        (
            "GET",
            "/api/v1/ext/unknown/module",
            Value::Null,
            Some(&admin),
            false,
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
        ),
        (
            "PUT",
            TRAFFIC,
            Value::Null,
            Some(&admin),
            true,
            StatusCode::BAD_REQUEST,
            "BAD_REQUEST",
        ),
        (
            "PUT",
            TRAFFIC,
            json!({}),
            Some(&admin),
            true,
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_FAILED",
        ),
        (
            "PUT",
            TRAFFIC,
            json!({"enabled": "false"}),
            Some(&admin),
            true,
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_FAILED",
        ),
    ] {
        let (status, response) = request(&router, method, path, body, session, csrf).await;
        assert_eq!(status, expected, "{response}");
        assert_eq!(response["error"]["code"], code);
    }
    for path in [TRAFFIC, NETCARD] {
        let (status, response) =
            request(&router, "GET", path, Value::Null, Some(&admin), false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            response["data"],
            json!({"enabled": true, "used_by_theme": true})
        );
    }
    for _ in 0..2 {
        let (status, response) =
            request(&router, "PUT", TRAFFIC, off.clone(), Some(&admin), true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            response["data"],
            json!({"enabled": false, "used_by_theme": true})
        );
    }
    let (_, auth_meta) = request(
        &router,
        "GET",
        "/api/v1/meta",
        Value::Null,
        Some(&admin),
        false,
    )
    .await;
    assert_eq!(auth_meta["data"]["extensions"], json!(["netcard"]));
    let public = snapshot.public_snapshot();
    let live: Value = serde_json::from_slice(&public.live.plain).unwrap();
    let meta = public.find_meta(live["meta"].as_str().unwrap()).unwrap();
    let meta: Value = serde_json::from_slice(&meta.plain).unwrap();
    assert_eq!(meta["extensions"], json!(["netcard"]));
    assert_eq!(traffic_rows(&db).await, [0, 1, 0, 0]);
}

async fn traffic_rows(db: &Database) -> [i64; 4] {
    db.read(|conn| {
        Ok(conn.query_row(
            "SELECT (SELECT count(*) FROM ext_traffic_config),
                    (SELECT count(*) FROM ext_traffic_records),
                    (SELECT count(*) FROM ext_traffic_baselines),
                    (SELECT count(*) FROM ext_traffic_calibrations)",
            [],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
        )?)
    })
    .await
    .unwrap()
}

async fn netcard_references(db: &Database) -> (Option<i64>, Value) {
    let (reference, groups): (_, String) = db
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT reference_service_id, groups FROM ext_netcard_settings",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .await
        .unwrap();
    (reference, serde_json::from_str(&groups).unwrap())
}

#[tokio::test]
async fn startup_and_committed_deletions_clean_disabled_modules() {
    let (_dir, db) = fixture();
    assert_eq!(
        netcard_references(&db).await,
        (
            None,
            json!([
                {"key": "ct", "name": "电信", "service_ids": []},
                {"key": "cu", "name": "联通", "service_ids": []},
                {"key": "cm", "name": "移动", "service_ids": []}
            ])
        )
    );
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO nodes (id, uuid, owner_id, name) VALUES (1, 'test-node', 1, '节点');
             INSERT INTO services (id, owner_id, name, target, created_at, updated_at) VALUES
                 (1, 1, '删除目标', 'example.com', 0, 0),
                 (3, 1, '保留目标', 'example.com', 0, 0);
             INSERT INTO ext_traffic_config (node_id, direction, reset_day, count_from)
                 VALUES (1, 'both', 1, 0), (2, 'both', 1, 0);
             INSERT INTO ext_traffic_records (node_id, ts) VALUES (1, 0), (2, 0);
             INSERT INTO ext_traffic_baselines VALUES (1, 0, 0, 0), (2, 0, 0, 0);
             INSERT INTO ext_traffic_calibrations VALUES
                 (1, 0, 0, '2026-12-01'), (2, 0, 0, '2026-12-01');
             UPDATE ext_netcard_settings SET
                 groups = json_set(groups, '$[0].service_ids', json('[3,2,1,2]'),
                                           '$[1].service_ids', json('[1,3]')),
                 reference_service_id = 2;",
        )?;
        pikalot_ext_traffic::set_enabled(tx, false)?;
        pikalot_ext_netcard::set_enabled(tx, false)?;
        Ok(())
    })
    .await
    .unwrap();

    clean_orphans(&db).await.unwrap();
    assert_eq!(traffic_rows(&db).await, [1; 4]);
    let (reference, groups) = netcard_references(&db).await;
    assert_eq!(reference, None);
    assert_eq!(groups[0]["service_ids"], json!([3, 1]));
    assert_eq!(groups[1]["service_ids"], json!([1, 3]));
    assert_eq!(groups[2]["key"], "cm");

    db.write(|tx| {
        tx.execute(
            "UPDATE ext_netcard_settings SET reference_service_id = 1",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let events = MonitoringEvents::default();
    let hub = AgentHub::new(db.clone());
    let (results, _receiver) = tokio::sync::mpsc::channel(1);
    hub.register_probe_results(results, events.clone());
    let stop = CancellationToken::new();
    let worker = start_cleanup(db.clone(), &events, stop.clone());

    assert!(hub
        .delete_node_with(1, |tx| -> StorageResult<()> {
            tx.execute("DELETE FROM nodes WHERE id = 1", [])?;
            Err("测试回滚".into())
        })
        .await
        .is_err());
    assert!(monitoring::delete(&db, &events, None, vec![1, 2])
        .await
        .is_err());
    assert_eq!(traffic_rows(&db).await, [1; 4]);
    assert_eq!(netcard_references(&db).await.0, Some(1));

    assert!(hub.delete_nodes(vec![1], None).await.unwrap());
    monitoring::delete(&db, &events, None, vec![1])
        .await
        .unwrap();
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(traffic_rows(&db).await, [0; 4]);
    let (reference, groups) = netcard_references(&db).await;
    assert_eq!(reference, None);
    assert_eq!(groups[0]["service_ids"], json!([3]));
    assert_eq!(groups[1]["service_ids"], json!([3]));
}
