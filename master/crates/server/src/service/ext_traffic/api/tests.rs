use super::*;
use crate::service::agent::{FlushReason, MetricsSample, MetricsSink};
use crate::service::http::{self, ClientIps, IpSource};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request},
};
use pikalot_core::{
    account::{login, CreatedSession},
    node::NodeMetrics,
    storage::{initialize, Database, InitOptions},
};
use serde_json::json;
use std::{
    net::SocketAddr,
    sync::atomic::{AtomicI64, Ordering},
};
use tower::ServiceExt;

const NODES: &str = "/api/v1/ext/traffic/nodes";
const NODE: &str = "/api/v1/ext/traffic/nodes/1";
const CALIBRATION: &str = "/api/v1/ext/traffic/nodes/1/calibration";
const AUTH: &str = "/api/v1/ext/traffic/summary";
const PUBLIC: &str = "/data/v1/ext/traffic.json";
const NOW: i64 = 1_767_225_600_000;
const NEXT_MONTH: i64 = NOW + 31 * 86_400_000;

struct Fixture {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    clock: Arc<AtomicI64>,
    recorder: Arc<TrafficRecorder>,
    router: Router,
    admin: CreatedSession,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        initialize(
            &path,
            &extensions::migration_groups(),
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
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                     SELECT 2, 'member', password_hash, 'member', 'test-member-secret' FROM users WHERE id = 1;
                 INSERT INTO nodes (id, uuid, owner_id, name, hidden_for_guest) VALUES
                     (1, '00000000-0000-4000-8000-000000000001', 1, 'public', 0),
                     (2, '00000000-0000-4000-8000-000000000002', 2, 'member-hidden', 1),
                     (3, '00000000-0000-4000-8000-000000000003', 1, 'admin-hidden', 1),
                     (4, '00000000-0000-4000-8000-000000000004', 1, 'public-to-delete', 0),
                     (5, '00000000-0000-4000-8000-000000000005', 1, 'public-to-unconfigure', 0);",
            )?;
            Ok(())
        }).await.unwrap();
        let admin = login(&db, "admin", "test-password", "127.0.0.1", NOW)
            .await
            .unwrap();
        assert!(login(&db, "member", "test-password", "127.0.0.1", NOW)
            .await
            .is_err());
        let clock = Arc::new(AtomicI64::new(NOW));
        let api_clock = clock.clone();
        let ips = ClientIps::new(
            vec![],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        let recorder = Arc::new(TrafficRecorder::load_from_db(&db).await.unwrap());
        let router = http::finish(mount(http::routes()), ips)
            .layer(Extension(AuthContext::with_clock(
                db.clone(),
                Arc::new(move || api_clock.load(Ordering::Relaxed)),
            )))
            .layer(Extension(recorder.clone()));
        Self {
            _dir: dir,
            db,
            clock,
            recorder,
            router,
            admin,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        session: Option<&CreatedSession>,
        body: Value,
    ) -> Response {
        let mut request = Request::builder()
            .uri(path)
            .method(method)
            .header(header::CONTENT_TYPE, "application/json")
            .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()));
        if let Some(session) = session {
            request = request
                .header(header::COOKIE, format!("pikalot_session={}", session.token))
                .header("x-csrf-token", &session.session.csrf_token);
        }
        self.router
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap()
    }

    async fn admin(&self, method: &str, path: &str, body: Value) -> Response {
        self.send(method, path, Some(&self.admin), body).await
    }

    async fn sql(&self, sql: &'static str) {
        self.db
            .write(move |tx| {
                tx.execute_batch(sql)?;
                Ok(())
            })
            .await
            .unwrap();
    }

    async fn record(&self, id: i64, ts: i64, incoming: i64, outgoing: i64) {
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO ext_traffic_records VALUES (?1, ?2, ?3, ?4)",
                    (id, ts, incoming, outgoing),
                )?;
                Ok(())
            })
            .await
            .unwrap();
    }

    fn sample(&self, incoming: u64) {
        self.recorder.on_metrics(&MetricsSample {
            node_id: 1,
            received_at: NOW,
            metrics: NodeMetrics {
                cpu: 0.0,
                mem_used: 0,
                swap_used: 0,
                disk_used: 0,
                net_up_speed: 0.0,
                net_down_speed: 0.0,
                net_up_total: 0,
                net_down_total: incoming,
                uptime: 0,
                boot_time: 1,
                load1: None,
                load5: None,
                load15: None,
                tcp_count: None,
                udp_count: None,
                process_count: None,
                temperature: None,
            },
        });
    }

    async fn flush(&self) {
        let recorder = self.recorder.clone();
        self.db
            .write_with_completion(move |tx| {
                let result = recorder.flush_in_tx(tx, NOW, FlushReason::Periodic);
                (result, move |committed| {
                    if committed {
                        recorder.on_flush_committed(NOW, FlushReason::Periodic);
                    }
                })
            })
            .await
            .unwrap();
    }
}

async fn payload(response: Response) -> Value {
    let bytes = to_bytes(response.into_body(), 32_768).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn config(direction: &str, reset_day: u8) -> Value {
    json!({
        "quota_bytes": null, "direction": direction, "reset_day": reset_day,
        "expires_on": "2028-02-29", "count_from": 0
    })
}

#[tokio::test]
async fn calibration_flushes_pending_samples_once_and_rolls_back_on_error() {
    let fixture = Fixture::new().await;
    assert_eq!(
        fixture.admin("PUT", NODE, config("in", 1)).await.status(),
        StatusCode::NO_CONTENT
    );
    let node = || async {
        payload(fixture.admin("GET", NODES, Value::Null).await).await["data"][0].clone()
    };
    let calibrate = || fixture.admin("PUT", CALIBRATION, json!({"used_bytes": 200}));

    fixture.sample(100);
    fixture.sample(130);
    fixture
        .sql(
            "CREATE TEMP TRIGGER reject_calibration BEFORE INSERT ON ext_traffic_calibrations
         BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
        )
        .await;
    assert_eq!(
        calibrate().await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    let rolled_back = node().await;
    assert_eq!(rolled_back["used_bytes"], Value::Null);
    assert_eq!(rolled_back["calibration"], Value::Null);
    let baselines = fixture
        .db
        .read(|conn| {
            Ok(
                conn.query_row("SELECT count(*) FROM ext_traffic_baselines", [], |row| {
                    row.get::<_, i64>(0)
                })?,
            )
        })
        .await
        .unwrap();
    assert_eq!(baselines, 0);
    fixture.sql("DROP TRIGGER reject_calibration").await;
    fixture.flush().await;
    assert_eq!(node().await["used_bytes"], 30);

    fixture.sample(150);
    assert_eq!(node().await["used_bytes"], 30);
    assert_eq!(calibrate().await.status(), StatusCode::NO_CONTENT);
    assert_eq!(node().await["calibration"]["measured_bytes"], 50);
    fixture.flush().await;
    assert_eq!(node().await["used_bytes"], 200);
    fixture.sample(165);
    fixture.flush().await;
    assert_eq!(node().await["used_bytes"], 215);
}

#[tokio::test]
async fn config_and_calibration_follow_current_period_and_retain_records() {
    let fixture = Fixture::new().await;
    let list = payload(fixture.admin("GET", NODES, Value::Null).await).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 5);
    assert_eq!(list["data"][0]["config"], Value::Null);
    assert_eq!(
        fixture
            .admin("DELETE", CALIBRATION, Value::Null)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fixture
            .admin("PUT", "/api/v1/ext/traffic/nodes/999", config("in", 1))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let invalid = fixture.admin("PUT", NODE, json!({
        "direction": "invalid", "reset_day": 0, "expires_on": "2026-02-29", "quota_bytes": -1
    })).await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        payload(invalid).await["error"]["fields"],
        json!({
            "direction": "invalid", "reset_day": "invalid", "expires_on": "invalid",
            "quota_bytes": "invalid", "count_from": "invalid"
        })
    );
    assert_eq!(
        fixture.admin("PUT", NODE, config("in", 1)).await.status(),
        StatusCode::NO_CONTENT
    );
    let node = || async {
        payload(fixture.admin("GET", NODES, Value::Null).await).await["data"][0].clone()
    };
    assert_eq!(node().await["used_bytes"], Value::Null);
    fixture.record(1, NOW - 60_000, 70, 8).await;
    assert_eq!(node().await["used_bytes"], 70);
    assert_eq!(
        fixture.admin("PUT", NODE, config("out", 1)).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(node().await["used_bytes"], 8);
    assert_eq!(
        fixture.admin("PUT", NODE, config("both", 2)).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(node().await["period_start"], "2025-12-02");
    assert_eq!(node().await["used_bytes"], 78);
    assert_eq!(
        fixture.admin("PUT", NODE, config("both", 1)).await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        fixture
            .admin("PUT", CALIBRATION, json!({"used_bytes": -1}))
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        fixture
            .admin("PUT", CALIBRATION, json!({"used_bytes": 100}))
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(node().await["calibration"]["measured_bytes"], 78);
    fixture.record(1, NOW, 20, 2).await;
    assert_eq!(node().await["used_bytes"], 122);
    assert_eq!(
        fixture
            .admin("DELETE", CALIBRATION, Value::Null)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(node().await["used_bytes"], 100);
    assert_eq!(
        fixture
            .admin("PUT", CALIBRATION, json!({"used_bytes": 200}))
            .await
            .status(),
        StatusCode::NO_CONTENT
    );

    fixture.clock.store(NEXT_MONTH, Ordering::Relaxed);
    let admin = login(
        &fixture.db,
        "admin",
        "test-password",
        "127.0.0.1",
        NEXT_MONTH,
    )
    .await
    .unwrap();
    fixture.record(1, NEXT_MONTH, 1, 2).await;
    let response = fixture.send("GET", NODES, Some(&admin), Value::Null).await;
    let next = payload(response).await;
    assert_eq!(next["data"][0]["period_start"], "2026-02-01");
    assert_eq!(next["data"][0]["used_bytes"], 3);
    assert_eq!(next["data"][0]["calibration"], Value::Null);
    assert_eq!(
        fixture
            .send("DELETE", NODE, Some(&admin), Value::Null)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        fixture
            .send("PUT", CALIBRATION, Some(&admin), json!({"used_bytes": 1}))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let counts = fixture
        .db
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT count(*) FROM ext_traffic_calibrations),
                    (SELECT count(*) FROM ext_traffic_records)",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(counts, (0, 3));
}

#[tokio::test]
async fn public_cache_rechecks_visibility_configuration_and_open_state() {
    let fixture = Fixture::new().await;
    for id in 1..=5 {
        let path = format!("{NODES}/{id}");
        assert_eq!(
            fixture
                .admin("PUT", &path, config("both", 1))
                .await
                .status(),
            StatusCode::NO_CONTENT
        );
    }
    fixture.record(2, NOW, 11, 22).await;
    let public = || fixture.send("GET", PUBLIC, None, Value::Null);
    let admin = || fixture.send("GET", AUTH, Some(&fixture.admin), Value::Null);
    let ids = |value: &Value| {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|node| node["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    let response = public().await;
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=60"
    );
    assert_eq!(ids(&payload(response).await["nodes"]), [1, 4, 5]);
    assert_eq!(
        fixture.send("GET", AUTH, None, Value::Null).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let response = admin().await;
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let auth = payload(response).await;
    assert_eq!(ids(&auth["data"]["nodes"]), [1, 2, 3, 4, 5]);
    assert_eq!(auth["data"]["nodes"][1]["used_bytes"], 33);
    assert_eq!(auth["data"]["nodes"][1]["expires_on"], "2028-02-29");
    assert_eq!(ids(&payload(public().await).await["nodes"]), [1, 4, 5]);
    fixture
        .sql("UPDATE nodes SET hidden_for_guest = 1 WHERE id = 1")
        .await;
    assert_eq!(ids(&payload(public().await).await["nodes"]), [4, 5]);
    fixture.sql("DELETE FROM nodes WHERE id = 4").await;
    assert_eq!(ids(&payload(public().await).await["nodes"]), [5]);
    assert_eq!(
        fixture
            .admin("DELETE", "/api/v1/ext/traffic/nodes/5", Value::Null)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert!(ids(&payload(public().await).await["nodes"]).is_empty());
    for sql in [
        "UPDATE ext_traffic_module SET enabled = 0",
        "UPDATE ext_traffic_module SET enabled = 1;
         INSERT INTO themes (id, version, revision, manifest, builtin)
           SELECT 'plain', version, revision, json_set(manifest, '$.id', 'plain', '$.optional', json('[]')), 0
           FROM themes WHERE id = 'default';
         UPDATE settings SET value = json_quote('plain') WHERE key = 'active_theme_id'",
    ] {
        fixture.sql(sql).await;
        assert_eq!(public().await.status(), StatusCode::NOT_FOUND);
        assert_eq!(admin().await.status(), StatusCode::NOT_FOUND);
    }
}
