use super::*;
use crate::service::http::{self, ClientIps, IpSource};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use pikalot_core::{
    account,
    api_token::{self, TokenCreate},
    node::NodeMetrics,
    storage::{migrations, open_read_only},
};
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

const NOW: i64 = 1_800_000_000_000;

struct Fixture {
    dir: tempfile::TempDir,
    db: Arc<Database>,
    history: ResourceHistory,
    router: Router,
}

impl Fixture {
    async fn new(enabled: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(dir.path().join("main.db")).unwrap());
        db.migrate(vec![migrations::core()]).await.unwrap();
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO users (id,username,password_hash,role,agent_secret)
                VALUES (1,'admin','fixture','admin','fixture');
                INSERT INTO nodes (id,uuid,owner_id,name) VALUES
                (1,'00000000-0000-4000-8000-000000000001',1,'one'),
                (2,'00000000-0000-4000-8000-000000000002',1,'two'),
                (3,'00000000-0000-4000-8000-000000000003',1,'offline');",
            )?;
            tx.execute(
                "INSERT INTO sessions (token_hash,user_id,csrf_token,ip,expires_at)
                VALUES (?1,1,'csrf','127.0.0.1',?2)",
                (account::hash_token("fixture-session"), NOW + 86_400_000),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let history =
            ResourceHistory::open(enabled.then(|| dir.path().join("history.db"))).unwrap();
        let context = AuthContext::with_clock(db.clone(), Arc::new(|| NOW));
        let router = http::finish(
            mount(http::routes()),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(context))
        .layer(Extension(history.clone()));
        Self {
            dir,
            db,
            history,
            router,
        }
    }

    async fn request(&self, path: &str, credential: Option<&str>) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .uri(path)
            .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()));
        if let Some(credential) = credential {
            request = if credential == "session" {
                request.header("cookie", "pikalot_session=fixture-session")
            } else {
                request.header("authorization", format!("Bearer {credential}"))
            };
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    async fn token(&self, scope: &str, ids: Vec<i64>) -> String {
        api_token::create(
            &self.db,
            1,
            TokenCreate {
                name: "history".into(),
                scopes: vec![scope.into()],
                server_ids: ids,
                expires_in_days: 1,
            },
            NOW,
        )
        .await
        .unwrap()
        .token
    }

    async fn close(self) {
        let Self {
            dir,
            db,
            history,
            router,
        } = self;
        drop(router);
        history.close().await.unwrap();
        Arc::try_unwrap(db).ok().unwrap().close().await.unwrap();
        drop(dir);
    }
}

fn metrics(cpu: f64) -> NodeMetrics {
    serde_json::from_value(
        json!({"cpu":cpu,"mem_used":100,"swap_used":0,"disk_used":200,
        "net_up_speed":10,"net_down_speed":20,"net_up_total":1000,"net_down_total":2000,
        "uptime":100,"boot_time":1}),
    )
    .unwrap()
}

#[tokio::test]
async fn disabled_history_has_no_storage_and_returns_404_only_after_authentication() {
    let env = Fixture::new(false).await;
    assert!(env.history.storage().is_none());
    assert!(env.history.sink().is_none());
    assert!(!env.dir.path().join("history.db").exists());
    assert_eq!(
        env.request("/api/v1/nodes/1/metrics", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        env.request("/api/v1/nodes/1/metrics", Some("session"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    env.close().await;
}

#[tokio::test]
async fn public_realtime_is_limited_to_visible_nodes() {
    let env = Fixture::new(true).await;
    env.db
        .write(|tx| {
            tx.execute("UPDATE nodes SET hidden_for_guest = 1 WHERE id = 2", [])?;
            Ok(())
        })
        .await
        .unwrap();
    env.history
        .storage()
        .unwrap()
        .write(vec![
            Record {
                node_id: 1,
                ts: NOW - 30_000,
                cpu: Some(10.0),
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: NOW - 86_430_000,
                cpu: Some(99.0),
                ..Record::default()
            },
        ])
        .await
        .unwrap();
    let (status, body) = env.request("/data/v1/node/1/metrics-1d.json", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["series"]["cpu"]["d"], json!([10.0]));
    for id in [2, 999] {
        assert_eq!(
            env.request(&format!("/data/v1/node/{id}/metrics-1d.json"), None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        env.request("/api/v1/nodes/1/metrics?range=7d", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    env.close().await;
}

#[tokio::test]
async fn resource_history_cache_headers_distinguish_public_success_and_errors() {
    let env = Fixture::new(true).await;
    env.db
        .write(|tx| {
            tx.execute("UPDATE nodes SET hidden_for_guest = 1 WHERE id = 2", [])?;
            Ok(())
        })
        .await
        .unwrap();
    for (path, session, expected_status, expected_cache) in [
        (
            "/data/v1/node/1/metrics-1d.json",
            false,
            StatusCode::OK,
            "public, max-age=0, s-maxage=300",
        ),
        (
            "/data/v1/node/2/metrics-1d.json",
            false,
            StatusCode::NOT_FOUND,
            "no-store",
        ),
        (
            "/data/v1/node/999/metrics-1d.json",
            false,
            StatusCode::NOT_FOUND,
            "no-store",
        ),
        (
            "/api/v1/nodes/1/metrics",
            true,
            StatusCode::OK,
            "private, no-store",
        ),
    ] {
        let mut request = Request::builder()
            .uri(path)
            .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()));
        if session {
            request = request.header("cookie", "pikalot_session=fixture-session");
        }
        let response = env
            .router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected_status);
        assert_eq!(
            response.headers()[axum::http::header::CACHE_CONTROL],
            expected_cache
        );
    }
    env.close().await;

    let disabled = Fixture::new(false).await;
    let response = disabled
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/data/v1/node/1/metrics-1d.json")
                .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        response.headers()[axum::http::header::CACHE_CONTROL],
        "no-store"
    );
    disabled.close().await;
}

#[tokio::test]
async fn api22_enforces_scope_nodes_ranges_and_returns_nine_nullable_series() {
    let env = Fixture::new(true).await;
    env.history
        .storage()
        .unwrap()
        .write(vec![
            Record {
                node_id: 1,
                ts: NOW - 60_000,
                cpu: Some(10.0),
                mem_used: Some(20),
                ..Record::default()
            },
            Record {
                node_id: 1,
                ts: NOW - 30_000,
                cpu: Some(30.0),
                ..Record::default()
            },
            Record {
                node_id: 2,
                ts: NOW - 30_000,
                cpu: Some(99.0),
                ..Record::default()
            },
        ])
        .await
        .unwrap();
    let wrong = env.token("pikalot:inventory:read", vec![]).await;
    let right = env.token("pikalot:server:read", vec![1]).await;
    assert_eq!(
        env.request("/api/v1/nodes/1/metrics", Some(&wrong)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        env.request("/api/v1/nodes/2/metrics", Some(&right)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        env.request("/api/v1/nodes/999/metrics", Some("session"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    for suffix in ["?range=2d", "?range=1d&range=7d", "?unexpected=1"] {
        let (status, body) = env
            .request(&format!("/api/v1/nodes/1/metrics{suffix}"), Some(&right))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["fields"]["range"], "invalid");
    }
    for range in ["1d", "7d", "30d"] {
        let (status, body) = env
            .request(
                &format!("/api/v1/nodes/1/metrics?range={range}"),
                Some(&right),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let series = body["data"]["series"].as_object().unwrap();
        assert_eq!(series.len(), 9);
        let times = series["cpu"]["t"].as_array().unwrap();
        assert!(!times.is_empty());
        assert!(times
            .iter()
            .all(|t| t.as_i64().unwrap() % history::Range::parse(range).unwrap().bucket_ms() == 0));
        for name in history::SERIES_NAMES {
            assert_eq!(series[name]["t"], series["cpu"]["t"]);
            assert_eq!(series[name]["d"].as_array().unwrap().len(), times.len());
        }
        assert!(series["tcp_count"]["d"]
            .as_array()
            .unwrap()
            .iter()
            .all(Value::is_null));
        assert!(!body.to_string().contains("net_up_total"));
    }
    let default = env.request("/api/v1/nodes/1/metrics", Some(&right)).await.1;
    assert_eq!(default["data"]["series"]["cpu"]["d"], json!([10.0, 30.0]));
    let (status, public) = env.request("/data/v1/node/1/metrics-1d.json", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(public["data"]["series"]["cpu"]["t"], json!([NOW - 300_000]));
    assert_eq!(public["data"]["series"]["cpu"]["d"], json!([20.0]));
    env.close().await;
}

#[tokio::test]
async fn sampler_uses_latest_online_values_and_deletes_removed_nodes_off_callback() {
    let env = Fixture::new(true).await;
    let hub = AgentHub::new(env.db.clone());
    let version = hub.master_protocol_version();
    env.db
        .write(move |tx| {
            tx.execute(
                "UPDATE nodes SET protocol_version=?1,last_seen_at=?2 WHERE id=1",
                (version, NOW),
            )?;
            tx.execute(
                "UPDATE nodes SET protocol_version=?1,last_seen_at=?2 WHERE id=2",
                (version + 1, NOW),
            )?;
            tx.execute(
                "UPDATE nodes SET protocol_version=?1,last_seen_at=?2 WHERE id=3",
                (version, NOW - 30_001),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    hub.load_from_db().await.unwrap();
    let sink = env.history.sink().unwrap();
    for id in [1, 2, 3, 999] {
        sink.on_metrics(&MetricsSample {
            node_id: id,
            received_at: NOW - 10,
            metrics: metrics(1.0),
        });
    }
    sink.on_metrics(&MetricsSample {
        node_id: 1,
        received_at: NOW,
        metrics: metrics(9.0),
    });
    env.history.flush(&hub, NOW).await.unwrap();
    let store = env.history.storage().unwrap();
    let data = store.query(1, history::Range::Day1, NOW + 1).await.unwrap();
    assert_eq!(data.series["cpu"].d, vec![Some(9.0)]);
    assert_eq!(data.series["process_count"].d, vec![None]);
    let data = store.query(2, history::Range::Day1, NOW + 1).await.unwrap();
    assert_eq!(data.series["cpu"].d, vec![Some(1.0)]);
    for id in [3, 999] {
        assert!(store
            .query(id, history::Range::Day1, NOW + 1)
            .await
            .unwrap()
            .series["cpu"]
            .t
            .is_empty());
    }
    env.history.flush(&hub, NOW + 30_000).await.unwrap();
    assert_eq!(
        store
            .query(1, history::Range::Day1, NOW + 30_001)
            .await
            .unwrap()
            .series["cpu"]
            .t
            .len(),
        1
    );
    sink.on_node_removed(1);
    assert_eq!(
        store
            .query(1, history::Range::Day1, NOW + 1)
            .await
            .unwrap()
            .series["cpu"]
            .t
            .len(),
        1
    );
    env.history.cleanup_removed(&CancellationToken::new()).await;
    assert!(store
        .query(1, history::Range::Day1, NOW + 1)
        .await
        .unwrap()
        .series["cpu"]
        .t
        .is_empty());
    let stop = CancellationToken::new();
    stop.cancel();
    env.history.clone().run(hub.clone(), stop).await;
    let connection = open_read_only(&env.dir.path().join("main.db")).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='node_metrics'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    drop(connection);
    drop(store);
    drop(sink);
    drop(hub);
    env.close().await;
}
