use super::*;
use crate::service::http::{self, ClientIps, IpSource};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::Request,
};
use pikalot_core::{
    account::{login, CreatedSession},
    monitoring::MonitoringEvent,
    storage::{initialize, migrations, Database, InitOptions},
};
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;

struct App {
    router: Router,
    db: Arc<Database>,
    admin: CreatedSession,
    changes: tokio::sync::broadcast::Receiver<MonitoringEvent>,
    cleanup: crate::service::probe_scheduler::ProbeCleanup,
    snapshot: SnapshotStore,
    _dir: tempfile::TempDir,
}

impl App {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        initialize(
            &path,
            &[migrations::core()],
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
        let db = Arc::new(Database::open(path).unwrap());
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO users (username, password_hash, role, agent_secret)
                    SELECT 'member', password_hash, 'member', 'member-test-secret' FROM users WHERE id = 1;
                 INSERT INTO nodes (id, uuid, owner_id, name, supports_large_packet) VALUES
                    (1, 'test-node-1', 1, '节点一', 0),
                    (2, 'test-node-2', 2, '节点二', 0),
                    (3, 'test-node-3', 2, '节点三', 1);",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let admin = login(&db, "admin", "test-password", "127.0.0.1", 1000)
            .await
            .unwrap();
        assert!(login(&db, "member", "test-password", "127.0.0.1", 1000)
            .await
            .is_err());
        let context = AuthContext::with_clock(db.clone(), Arc::new(|| 1000));
        let ips = ClientIps::new(
            vec![],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        let events = MonitoringEvents::default();
        let changes = events.subscribe();
        let cleanup = crate::service::probe_scheduler::ProbeCleanup::default();
        let hub = crate::service::agent::AgentHub::with_config(
            db.clone(),
            crate::service::agent::AgentConfig::default(),
            Arc::new(|| 1000),
        );
        hub.load_from_db().await.unwrap();
        for (id, supports) in [(1, false), (2, false), (3, true)] {
            hub.seed_node_report(id, |report| report.supports_large_packet = Some(supports));
        }
        let snapshot = SnapshotStore::with_clock(db.clone(), hub.clone(), 3, Arc::new(|| 1000));
        let router = http::finish(
            mount(super::super::system_settings::mount(http::routes())),
            ips,
        )
        .layer(Extension(hub))
        .layer(Extension(context))
        .layer(Extension(cleanup.clone()))
        .layer(Extension(events))
        .layer(Extension(snapshot.clone()));
        Self {
            router,
            db,
            admin,
            changes,
            cleanup,
            snapshot,
            _dir: dir,
        }
    }

    async fn request(
        &self,
        who: &CreatedSession,
        method: &str,
        path: &str,
        body: Value,
        csrf: bool,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
            .header("content-type", "application/json")
            .header("cookie", format!("pikalot_session={}", who.token));
        if csrf {
            request = request.header("x-csrf-token", &who.session.csrf_token);
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    async fn create(&self, who: &CreatedSession, body: Value) -> Value {
        let (status, result) = self.request(who, "POST", SERVICES, body, true).await;
        assert_eq!(status, StatusCode::CREATED, "{result}");
        result["data"].clone()
    }

    async fn list(&self, who: &CreatedSession) -> Vec<Value> {
        let (status, body) = self.request(who, "GET", SERVICES, Value::Null, false).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["data"].as_array().unwrap().to_vec()
    }
}

#[tokio::test]
async fn service_changes_evict_both_history_caches_after_commit() {
    use crate::service::snapshot::HistoryRange;

    let app = App::new().await;
    let config = json!({"name": "可见", "target": "https://example.com"});
    let warm = || async {
        let public = app.snapshot.get_public_net_1d(1).await.unwrap();
        app.snapshot
            .get_auth_net(1, HistoryRange::Day1, true)
            .await
            .unwrap();
        assert_eq!(app.snapshot.public_net_cache_len(), 1);
        assert_eq!(app.snapshot.auth_net_cache_len(), 1);
        serde_json::from_slice::<Value>(&public.plain).unwrap()
    };
    let assert_evicted = || {
        assert_eq!(app.snapshot.public_net_cache_len(), 0);
        assert_eq!(app.snapshot.auth_net_cache_len(), 0);
    };

    warm().await;
    let service = app.create(&app.admin, config.clone()).await;
    assert_evicted();
    let id = service["id"].as_i64().unwrap();
    app.db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO probe_records (node_id, ts, service_id, latency_ms) VALUES (1, 999, ?1, 12.345)",
                [id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        warm().await["services"],
        json!([{"id": id, "name": "可见"}])
    );

    let path = format!("{SERVICES}/{id}");
    let (status, _) = app
        .request(
            &app.admin,
            "PUT",
            &path,
            json!({"name": "隐藏", "target": "https://example.com", "hidden_for_guest": true}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_evicted();
    assert_eq!(warm().await["services"], json!([]));
    let private = app
        .snapshot
        .get_auth_net(1, HistoryRange::Day1, true)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(private.as_ref()).unwrap()["services"],
        json!([{"id": id, "name": "隐藏"}])
    );

    let (status, _) = app
        .request(
            &app.admin,
            "PUT",
            &path,
            json!({"name": "排除", "target": "https://example.com", "cover": "exclude", "server_ids": [1]}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_evicted();
    assert_eq!(warm().await["services"], json!([]));
    let private = app
        .snapshot
        .get_auth_net(1, HistoryRange::Day1, true)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(private.as_ref()).unwrap()["services"],
        json!([])
    );

    let (status, _) = app
        .request(
            &app.admin,
            "PUT",
            &path,
            json!({"name": "包含", "target": "https://example.com", "cover": "include", "server_ids": [1]}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_evicted();
    assert_eq!(
        warm().await["services"],
        json!([{"id": id, "name": "包含"}])
    );

    let delete = format!("{SERVICES}/batch-delete");
    let (status, _) = app
        .request(
            &app.admin,
            "POST",
            &delete,
            json!({"ids": [id, id + 1]}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(app.snapshot.auth_net_cache_len(), 1);
    let (status, _) = app
        .request(&app.admin, "POST", &delete, json!({"ids": [id]}), true)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_evicted();
    let private = app
        .snapshot
        .get_auth_net(1, HistoryRange::Day1, true)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(private.as_ref()).unwrap()["services"],
        json!([])
    );
}

#[tokio::test]
async fn monitor_probe_service_deletion_triggers_background_cleanup() {
    use crate::service::agent::{AgentConfig, AgentHub};
    use tokio::time::{sleep, timeout, Duration};
    use tokio_util::sync::CancellationToken;

    let app = App::new().await;
    let stop = CancellationToken::new();
    let hub = AgentHub::with_config(app.db.clone(), AgentConfig::default(), Arc::new(|| 1000));
    let worker = app.cleanup.start(app.db.clone(), hub, stop.clone());
    app.db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO services (id, owner_id, name, target, created_at, updated_at)
                VALUES (1, 1, '测试', 'https://example.com', 1000, 1000);
             INSERT INTO probe_records (node_id, ts, service_id, latency_ms)
                VALUES (1, 1000, 1, 5);",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let (status, _) = app
        .request(
            &app.admin,
            "POST",
            "/api/v1/services/batch-delete",
            json!({"ids":[1]}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    timeout(Duration::from_secs(2), async {
        while app
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM probe_records WHERE service_id = 1)",
                    [],
                    |row| row.get::<_, bool>(0),
                )?)
            })
            .await
            .unwrap()
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.cancel();
    worker.await.unwrap();
}

const SERVICES: &str = "/api/v1/services";
const DELETE: &str = "/api/v1/services/batch-delete";

#[tokio::test]
async fn monitoring_crud_owner_validation_and_certificate() {
    let mut app = App::new().await;
    let (status, body) = app
        .request(&app.admin, "POST", SERVICES, json!({}), false)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "CSRF_INVALID");

    let base = json!({"name":"测试", "target":"https://example.com/path"});
    for (field, value, reason) in [
        ("operator", json!("unknown"), "invalid"),
        ("ip_family", json!("ipv5"), "invalid"),
        ("operator", json!(123), "invalid"),
        ("ip_family", Value::Null, "invalid"),
        ("target", json!("https:///missing-host"), "invalid"),
        ("target", json!("ftp://example.com"), "invalid"),
        ("interval_secs", json!(0), "invalid"),
        ("packet_size", json!(39), "invalid"),
        ("packet_size", json!(1401), "invalid"),
        ("packet_size", json!(40.5), "invalid"),
        ("probe_mode", json!("unknown"), "invalid"),
        ("probe_mode", json!("small"), "invalid"),
        ("notification_group_id", json!(1), "invalid_reference"),
        ("failure_task_ids", json!([1]), "invalid_reference"),
        ("recover_task_ids", json!([1]), "invalid_reference"),
    ] {
        let mut invalid = base.clone();
        invalid[field] = value;
        let (status, result) = app
            .request(&app.admin, "POST", SERVICES, invalid, true)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
        assert_eq!(result["error"]["fields"][field], reason);
    }
    assert!(app.changes.try_recv().is_err());

    let member = app.create(&app.admin, base.clone()).await;
    let admin = app
        .create(
            &app.admin,
            json!({
                "name":"管理员服务", "target":"example.com", "type":"icmp", "weight":5,
                "cover":"include", "server_ids":[2]
            }),
        )
        .await;
    assert_eq!(member["owner_id"], app.admin.session.user.id);
    assert_eq!(member["interval_secs"], 6);
    assert_eq!(member["use_default_interval"], true);
    assert_eq!(member["effective_interval_secs"], 6);
    assert_eq!(member["probe_mode"], Value::Null);
    assert_eq!(member["unsupported_server_ids"], json!([1, 2]));
    assert!(member.get("certificate").is_none());
    let member_id = member["id"].as_i64().unwrap();
    let admin_id = admin["id"].as_i64().unwrap();
    assert_eq!(app.list(&app.admin).await, vec![admin, member]);
    assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);
    assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);

    app.db
        .write(move |tx| {
            tx.execute(
            "INSERT INTO service_certificates VALUES (?1, 2000, '测试 CA', 'test-sha256', 1000)",
            [member_id],
        )?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        app.list(&app.admin).await[1]["certificate"],
        json!({
            "not_after":2000, "issuer":"测试 CA", "sha256":"test-sha256"
        })
    );
    let admin_path = format!("{SERVICES}/{admin_id}");
    let member_path = format!("{SERVICES}/{member_id}");
    for (path, expected) in [
        (&admin_path, StatusCode::UNPROCESSABLE_ENTITY),
        (&member_path, StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        assert_eq!(
            app.request(&app.admin, "PUT", path, json!({}), true)
                .await
                .0,
            expected,
        );
    }
    let (status, result) = app
        .request(
            &app.admin,
            "PUT",
            &member_path,
            json!({
                "name":"替换", "target":"http://example.com", "notify_failure":true,
                "notify_latency":true, "max_latency_ms":70, "enable_trigger_tasks":true,
                "owner_id":1
            }),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let replaced = &result["data"];
    assert_eq!(replaced["owner_id"], app.admin.session.user.id);
    assert_eq!(replaced["notify_failure"], true);
    assert_eq!(replaced["notify_latency"], true);
    assert_eq!(replaced["max_latency_ms"], 70);
    assert_eq!(replaced["enable_trigger_tasks"], true);
    assert!(replaced.get("certificate").is_none());
    assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);

    let (status, body) = app
        .request(
            &app.admin,
            "POST",
            DELETE,
            json!({"ids":[member_id, member_id]}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(body, Value::Null);
    assert_eq!(app.list(&app.admin).await.len(), 1);
    assert_eq!(
        app.changes.try_recv().unwrap(),
        MonitoringEvent::Deleted(vec![member_id])
    );
}

#[tokio::test]
async fn new_services_inherit_probe_defaults_unless_interval_is_explicit() {
    let app = App::new().await;
    let inherited = app
        .create(
            &app.admin,
            json!({"name":"default", "type":"tcp", "target":"example.com:443"}),
        )
        .await;
    assert_eq!(inherited["probe_mode"], "default");
    assert_eq!(inherited["use_default_interval"], true);
    assert_eq!(inherited["effective_interval_secs"], 6);
    let explicit = app.create(&app.admin, json!({"name":"custom", "type":"tcp", "target":"example.com:443", "interval_secs":12, "probe_mode":"large"})).await;
    assert_eq!(explicit["probe_mode"], "large");
    assert_eq!(explicit["use_default_interval"], false);
    assert_eq!(explicit["effective_interval_secs"], 12);
}

#[tokio::test]
async fn monitoring_probe_defaults_and_node_dispatch_list() {
    let mut app = App::new().await;
    let tcp = json!({"name":"系统默认", "type":"tcp", "target":"[2001:db8::1]:443", "probe_mode":"default"});
    let first = app.create(&app.admin, tcp.clone()).await;
    assert_eq!(first["probe_mode"], "default");
    assert_eq!(first["effective_packet_size"], 1200);
    let mut fixed = tcp.clone();
    fixed["probe_mode"] = json!("large");
    fixed["packet_size"] = json!(40);
    fixed["server_ids"] = json!([2]);
    let fixed = app.create(&app.admin, fixed).await;
    assert_eq!(fixed["probe_mode"], "large");
    assert_eq!(fixed["effective_packet_size"], 40);
    assert_eq!(fixed["unsupported_server_ids"], json!([1]));
    let mut small = tcp.clone();
    small["probe_mode"] = json!("small");
    small["cover"] = json!("include");
    small["server_ids"] = json!([3]);
    let small = app.create(&app.admin, small).await;
    for _ in 0..3 {
        assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);
    }
    let node2 = monitoring::probes_for_node(&app.db, 2, None).await.unwrap();
    assert_eq!(node2.len(), 1);
    assert!(!node2[0].large_packet);
    assert_eq!(node2[0].packet_size, None);

    let (status, result) = app
        .request(
            &app.admin,
            "PATCH",
            "/api/v1/settings",
            json!({"default_probe_mode":"large"}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);
    let node2 = monitoring::probes_for_node(&app.db, 2, None).await.unwrap();
    assert_eq!(node2.len(), 1);
    assert!(node2[0].large_packet);
    assert_eq!(node2[0].packet_size, Some(1200));

    let (status, result) = app
        .request(
            &app.admin,
            "PATCH",
            "/api/v1/settings",
            json!({"default_packet_size":1400}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);
    let services = app.list(&app.admin).await;
    assert_eq!(services[0]["probe_mode"], "default");
    assert_eq!(services[0]["effective_packet_size"], 1400);
    assert_eq!(services[1]["effective_packet_size"], 40);
    assert_eq!(services[2]["probe_mode"], "small");

    let node3 = monitoring::probes_for_node(&app.db, 3, None).await.unwrap();
    assert_eq!(node3.len(), 3);
    assert_eq!(node3[0].packet_size, Some(1400));
    assert_eq!(node3[1].packet_size, Some(40));
    assert!(!node3[2].large_packet);
    assert_eq!(node3[2].packet_size, None);
    assert!(monitoring::probes_for_node(&app.db, 99, None)
        .await
        .unwrap()
        .is_empty());

    let path = format!("{SERVICES}/{}", fixed["id"]);
    let (status, response) = app
        .request(&app.admin, "PUT", &path, tcp.clone(), true)
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["data"]["packet_size"], Value::Null);
    assert_eq!(response["data"]["probe_mode"], "default");
    assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);

    let (status, result) = app
        .request(
            &app.admin,
            "PATCH",
            "/api/v1/settings",
            json!({"default_probe_mode":"small"}),
            true,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(app.changes.try_recv().unwrap(), MonitoringEvent::Changed);
    let node3 = monitoring::probes_for_node(&app.db, 3, None).await.unwrap();
    assert!(node3
        .iter()
        .all(|p| !p.large_packet && p.packet_size.is_none()));
    assert_eq!(app.list(&app.admin).await[2]["id"], small["id"]);
}

#[tokio::test]
async fn service_classification_survives_create_and_full_replacement() {
    let app = App::new().await;
    let mut config = json!({
        "name": "分类服务",
        "weight": 7,
        "type": "tcp",
        "target": "example.com:443",
        "operator": "ct",
        "ip_family": "ipv6",
        "interval_secs": 45,
        "probe_mode": "large",
        "packet_size": 900,
        "cover": "include",
        "server_ids": [1, 2],
        "hidden_for_guest": true,
        "notification_group_id": null,
        "notify_failure": true,
        "max_latency_ms": 80,
        "min_latency_ms": 10,
        "notify_latency": true,
        "enable_trigger_tasks": true,
        "failure_task_ids": [],
        "recover_task_ids": []
    });
    let assert_config = |service: &Value, expected: &Value| {
        for (key, value) in expected.as_object().unwrap() {
            assert_eq!(&service[key.as_str()], value, "字段 {key}");
        }
    };

    let created = app.create(&app.admin, config.clone()).await;
    assert_config(&created, &config);
    assert_eq!(app.list(&app.admin).await, vec![created.clone()]);
    let id = created["id"].as_i64().unwrap();
    let path = format!("{SERVICES}/{id}");

    app.db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO probe_records (node_id, ts, service_id, latency_ms, packet_loss)
                 VALUES (1, 999, ?1, 25, 10)",
                [id],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    for (operator, ip_family, server_ids) in [
        ("cu", "ipv4", json!([1, 2])),
        ("cm", "ipv6", json!([1, 2])),
        ("cm", "ipv6", json!([2, 3])),
    ] {
        config["operator"] = json!(operator);
        config["ip_family"] = json!(ip_family);
        config["server_ids"] = server_ids;
        let (status, result) = app
            .request(&app.admin, "PUT", &path, config.clone(), true)
            .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["data"]["id"], id);
        assert_config(&result["data"], &config);
        assert_eq!(app.list(&app.admin).await, vec![result["data"].clone()]);
    }

    for (field, value) in [
        ("operator", json!("unknown")),
        ("ip_family", json!("ipv5")),
        ("operator", json!(123)),
        ("ip_family", Value::Null),
    ] {
        let mut invalid = config.clone();
        invalid[field] = value;
        let (status, result) = app.request(&app.admin, "PUT", &path, invalid, true).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
        assert_eq!(result["error"]["fields"][field], "invalid");
    }
    let services = app.list(&app.admin).await;
    assert_eq!(services.len(), 1);
    assert_config(&services[0], &config);
    let history = app
        .db
        .read(move |conn| {
            Ok(conn.query_row(
                "SELECT latency_ms, packet_loss FROM probe_records
                 WHERE node_id = 1 AND ts = 999 AND service_id = ?1",
                [id],
                |row| Ok((row.get::<_, f64>(0)?, row.get::<_, f64>(1)?)),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(history, (25.0, 10.0));
}
