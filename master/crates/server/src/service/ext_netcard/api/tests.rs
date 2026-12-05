use super::super::{compute_summaries, Summaries};
use super::*;
use crate::service::{
    account::AuthContext,
    extensions::migration_groups,
    http::{self, ClientIps, IpSource},
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
};
use pikalot_core::{
    account::{login, CreatedSession},
    monitoring::{self, MonitoringEvents, ServiceWrite},
    storage::{initialize, Database, InitOptions},
};
use pikalot_ext_netcard::{GroupSummary, NodeSummary};
use serde_json::{json, Value};
use std::{io::Read, net::SocketAddr, time::Duration};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const SETTINGS: &str = "/api/v1/ext/netcard/settings";
const AUTH: &str = "/api/v1/ext/netcard/summary";
const PUBLIC: &str = "/data/v1/ext/netcard.json";

struct Fixture {
    _dir: tempfile::TempDir,
    service: NetcardService,
    router: Router,
    admin: CreatedSession,
}

impl Fixture {
    async fn new() -> Self {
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
        let db = Arc::new(Database::open(path).unwrap());
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                     SELECT 2, 'member', password_hash, 'member', 'test-member-secret' FROM users WHERE id = 1;
                 INSERT INTO nodes (id, uuid, owner_id, name, hidden_for_guest) VALUES
                     (1, '00000000-0000-4000-8000-000000000001', 1, 'public', 0),
                     (2, '00000000-0000-4000-8000-000000000002', 2, 'member-hidden', 1),
                     (3, '00000000-0000-4000-8000-000000000003', 1, 'admin-hidden', 1),
                     (4, '00000000-0000-4000-8000-000000000004', 1, 'public-to-delete', 0);
                 INSERT INTO services (id, owner_id, name, target, created_at, updated_at)
                     VALUES (1, 1, 'test-service', 'example.com', 0, 0);",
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
        let service = NetcardService {
            database: db.clone(),
            cache: Arc::default(),
            public_cache: Arc::default(),
            refresh: Arc::default(),
        };
        let ips = ClientIps::new(
            vec![],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        let router = http::finish(mount(http::routes()), ips)
            .layer(Extension(AuthContext::with_clock(db, Arc::new(|| 1000))))
            .layer(Extension(service.clone()));
        Self {
            _dir: dir,
            service,
            router,
            admin,
        }
    }

    async fn send(&self, request: Request<Body>) -> Response {
        self.router.clone().oneshot(request).await.unwrap()
    }
}

fn request(path: &str, session: Option<&CreatedSession>) -> axum::http::request::Builder {
    let builder = Request::builder()
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()));
    match session {
        Some(session) => builder.header("cookie", format!("pikalot_session={}", session.token)),
        None => builder,
    }
}

async fn response_json(response: Response) -> Value {
    let gzip =
        response.headers().get(header::CONTENT_ENCODING) == Some(&HeaderValue::from_static("gzip"));
    let bytes = to_bytes(response.into_body(), 32768).await.unwrap();
    if gzip {
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(&bytes[..])
            .read_to_end(&mut decoded)
            .unwrap();
        serde_json::from_slice(&decoded).unwrap()
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

#[tokio::test]
async fn settings_require_admin_validate_paths_and_notify_after_save() {
    let fixture = Fixture::new().await;
    for (session, status) in [(None, StatusCode::UNAUTHORIZED)] {
        assert_eq!(
            fixture
                .send(request(SETTINGS, session).body(Body::empty()).unwrap())
                .await
                .status(),
            status
        );
    }
    let read = request(SETTINGS, Some(&fixture.admin));
    let defaults = response_json(fixture.send(read.body(Body::empty()).unwrap()).await).await;
    assert_eq!(
        defaults["data"],
        json!({
            "auto_by_operator": true,
            "groups": [
                {"key": "ct", "name": "电信", "service_ids": []},
                {"key": "cu", "name": "联通", "service_ids": []},
                {"key": "cm", "name": "移动", "service_ids": []}
            ],
            "window_start": "14:00",
            "window_hours": 12,
            "reference_service_id": null
        })
    );
    let put = |body: &Value, csrf| {
        let mut request = request(SETTINGS, Some(&fixture.admin))
            .method("PUT")
            .header("content-type", "application/json");
        if csrf {
            request = request.header("x-csrf-token", &fixture.admin.session.csrf_token);
        }
        request.body(Body::from(body.to_string())).unwrap()
    };
    let mut valid = defaults["data"].clone();
    valid["groups"][0]["service_ids"] = json!([1]);
    valid["window_start"] = json!("23:59");
    valid["window_hours"] = json!(24);
    valid["reference_service_id"] = json!(1);
    assert_eq!(
        fixture.send(put(&valid, false)).await.status(),
        StatusCode::FORBIDDEN
    );
    for (pointer, value, field) in [
        ("/groups/1/key", json!("ct"), "groups.1.key"),
        ("/groups/0/key", json!("unknown"), "groups.0.key"),
        (
            "/groups/0/service_ids",
            json!([1, 2]),
            "groups.0.service_ids.1",
        ),
        ("/reference_service_id", json!(2), "reference_service_id"),
        ("/window_start", json!("24:00"), "window_start"),
        ("/window_hours", json!(-1), "window_hours"),
        ("/window_hours", json!(256), "window_hours"),
        ("/window_hours", json!(1.5), "window_hours"),
    ] {
        let mut invalid = valid.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        let response = fixture.send(put(&invalid, true)).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(response_json(response).await["error"]["fields"][field].is_string());
    }
    assert_eq!(fixture.service.settings().await.unwrap().window_hours, 12);
    assert!(
        tokio::time::timeout(Duration::ZERO, fixture.service.refresh.notified())
            .await
            .is_err()
    );
    let response = fixture.send(put(&valid, true)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_json(response).await["data"], valid);
    assert_eq!(fixture.service.settings().await.unwrap().window_hours, 24);
    tokio::time::timeout(Duration::ZERO, fixture.service.refresh.notified())
        .await
        .unwrap();

    let mut legacy = valid;
    legacy["groups"] = json!([
        {"key": "telecom", "name": "old", "service_ids": [1]},
        {"key": "unicom", "name": "old", "service_ids": []},
        {"key": "mobile", "name": "old", "service_ids": []}
    ]);
    let response = fixture.send(put(&legacy, true)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response_json(response).await["data"]["groups"],
        json!([
            {"key": "ct", "name": "电信", "service_ids": [1]},
            {"key": "cu", "name": "联通", "service_ids": []},
            {"key": "cm", "name": "移动", "service_ids": []}
        ])
    );
    let saved = fixture.service.settings().await.unwrap();
    assert_eq!(saved.groups[0].service_ids, [1]);

    fixture
        .service
        .database
        .write(|tx| {
            tx.execute(
                "UPDATE ext_netcard_settings SET groups = ?1 WHERE id = 1",
                [json!([
                    {"key": "telecom", "name": "old", "service_ids": [1, 1]},
                    {"key": "custom", "name": "legacy", "service_ids": [1]}
                ])
                .to_string()],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let read = request(SETTINGS, Some(&fixture.admin));
    let result = response_json(fixture.send(read.body(Body::empty()).unwrap()).await).await;
    assert_eq!(
        result["data"]["groups"],
        json!([
            {"key": "ct", "name": "电信", "service_ids": [1]},
            {"key": "cu", "name": "联通", "service_ids": []},
            {"key": "cm", "name": "移动", "service_ids": []},
            {"key": "custom", "name": "legacy", "service_ids": [1]}
        ])
    );
}

#[tokio::test]
async fn service_classification_change_refreshes_automatic_groups() {
    let fixture = Fixture::new().await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let beijing_minutes = (now_ms + 28_800_000).rem_euclid(86_400_000) / 60_000;
    let window_minutes = (beijing_minutes + 1_440 - 10) % 1_440;
    let mut settings = fixture.service.settings().await.unwrap();
    settings.window_start = format!("{:02}:{:02}", window_minutes / 60, window_minutes % 60);
    settings.window_hours = 1;
    fixture.service.save_settings(settings).await.unwrap();
    fixture
        .service
        .database
        .write(move |tx| {
            tx.execute(
                "INSERT INTO probe_records (node_id, ts, service_id, latency_ms, packet_loss)
                 VALUES (1, ?1, 1, 50, 0)",
                [now_ms],
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let events = MonitoringEvents::default();
    let stop = CancellationToken::new();
    let (open, state) = tokio::sync::watch::channel(true);
    let (service, worker) = NetcardService::start(
        fixture.service.database.clone(),
        &events,
        state,
        stop.clone(),
    );
    let initial = wait_for_summary(&service).await;
    assert!(!initial.nodes[&1].groups.contains_key("ct"));

    let mut services = monitoring::list(&fixture.service.database, None, Default::default())
        .await
        .unwrap();
    let mut config = services.remove(0).config;
    config.operator = "ct".into();
    config.target = "https://example.com".into();
    monitoring::save(
        &fixture.service.database,
        &events,
        ServiceWrite::Replace { id: 1, scope: None },
        config,
        now_ms + 1,
    )
    .await
    .unwrap();

    let refreshed = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(summary) = service.latest(false) {
                if summary.nodes[&1]
                    .groups
                    .get("ct")
                    .is_some_and(|group| group.latency_ms == Some(50.0))
                {
                    break summary;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!Arc::ptr_eq(&initial, &refreshed));
    open.send_replace(false);
    tokio::time::timeout(Duration::from_secs(3), async {
        while service.latest(false).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    open.send_replace(true);
    let reopened = wait_for_summary(&service).await;
    assert_eq!(reopened.nodes[&1].groups["ct"].latency_ms, Some(50.0));

    stop.cancel();
    worker.await.unwrap();
}

async fn wait_for_summary(service: &NetcardService) -> Arc<Summary> {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(summary) = service.latest(false) {
                break summary;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn summary_scopes_and_public_cache_follow_current_visibility_and_exposure() {
    let fixture = Fixture::new().await;
    let public = || request(PUBLIC, None);
    assert_eq!(
        fixture
            .send(request(AUTH, None).body(Body::empty()).unwrap())
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let empty = fixture.send(public().body(Body::empty()).unwrap()).await;
    assert_eq!(empty.status(), StatusCode::OK);
    assert_eq!(response_json(empty).await["nodes"], json!({}));

    let mut summary = fixture
        .service
        .settings()
        .await
        .unwrap()
        .empty_summary(1000);
    for id in 1..=4 {
        summary.nodes.insert(
            id,
            NodeSummary {
                blocked: id == 3,
                groups: BTreeMap::from([(
                    "ct".into(),
                    GroupSummary {
                        latency_ms: Some(id as f64 * 11.11),
                        loss: None,
                    },
                )]),
            },
        );
    }
    let summary = Arc::new(summary);
    *fixture.service.cache.write().unwrap() = Some(Summaries {
        public: summary.clone(),
        authenticated: summary,
    });

    let response = fixture
        .send(
            public()
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=60"
    );
    assert_eq!(response.headers()[header::VARY], "Accept-Encoding");
    assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
    let etag = response.headers()[header::ETAG].clone();
    let initial = response_json(response).await;
    let mut keys: Vec<_> = initial
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "generated_at",
            "groups",
            "nodes",
            "window_start",
            "window_start_time"
        ]
    );
    assert_eq!(node_ids(&initial), ["1", "4"]);
    assert_eq!(initial["groups"][0], json!({"key": "ct", "name": "电信"}));
    assert_eq!(
        initial["nodes"]["1"],
        json!({"blocked": false, "groups": {"ct": {"latency_ms": 11.11, "loss": null}}})
    );

    for (session, expected) in [(&fixture.admin, vec!["1", "2", "3", "4"])] {
        let response = fixture
            .send(request(AUTH, Some(session)).body(Body::empty()).unwrap())
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let response = response_json(response).await;
        assert_eq!(node_ids(&response["data"]), expected);
        assert_eq!(
            response["data"]["nodes"]["2"]["groups"]["ct"]["latency_ms"],
            22.22
        );
    }
    let response = fixture
        .send(
            request(PUBLIC, Some(&fixture.admin))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response_json(response).await, initial);
    let conditional = || {
        public()
            .header(header::IF_NONE_MATCH, &etag)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        fixture.send(conditional()).await.status(),
        StatusCode::NOT_MODIFIED
    );

    fixture
        .service
        .database
        .write(|tx| {
            tx.execute("UPDATE nodes SET hidden_for_guest = 1 WHERE id = 1", [])?;
            Ok(())
        })
        .await
        .unwrap();
    let response = fixture.send(conditional()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let after_hide = response.headers()[header::ETAG].clone();
    assert_eq!(node_ids(&response_json(response).await), ["4"]);
    fixture
        .service
        .database
        .write(|tx| {
            tx.execute("DELETE FROM nodes WHERE id = 4", [])?;
            Ok(())
        })
        .await
        .unwrap();
    let response = fixture
        .send(
            public()
                .header(header::IF_NONE_MATCH, after_hide)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_json(response).await["nodes"], json!({}));

    for sql in [
        "UPDATE ext_netcard_module SET enabled = 0",
        "UPDATE ext_netcard_module SET enabled = 1;
         INSERT INTO themes (id, version, revision, manifest, builtin)
           SELECT 'plain', version, revision, json_set(manifest, '$.id', 'plain', '$.optional', json('[]')), 0
           FROM themes WHERE id = 'default';
         UPDATE settings SET value = json_quote('plain') WHERE key = 'active_theme_id'",
    ] {
        fixture.service.database.write(move |tx| {
            tx.execute_batch(sql)?;
            Ok(())
        }).await.unwrap();
        let response = fixture.send(conditional()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let response = fixture.send(request(AUTH, Some(&fixture.admin)).body(Body::empty()).unwrap()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "private, no-store");
    }
}

#[tokio::test]
async fn public_summary_excludes_hidden_services_and_reference() {
    let fixture = Fixture::new().await;
    let (summaries, visible_reference) = fixture
        .service
        .database
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO services
                    (id, owner_id, name, target, hidden_for_guest, created_at, updated_at)
                 VALUES (2, 1, 'hidden group target', 'example.com', 1, 0, 0),
                        (3, 1, 'hidden reference', 'example.com', 1, 0, 0);
                 INSERT INTO probe_records (node_id, ts, service_id, latency_ms, packet_loss)
                 VALUES (1, 1000, 1, 40, 0), (1, 1000, 2, 10000, 0),
                        (2, 1000, 1, 0, 100), (2, 1000, 2, 40, 0), (2, 1000, 3, 20, 0),
                        (4, 1000, 1, 0, 100), (4, 1000, 2, 0, 100), (4, 1000, 3, 20, 0);
                 UPDATE nodes SET hidden_for_guest = 0 WHERE id = 2;",
            )?;
            let mut settings = load_settings(tx)?;
            settings.auto_by_operator = false;
            settings.groups[0].service_ids = vec![1, 2];
            settings.groups[1].service_ids = vec![2];
            settings.reference_service_id = Some(3);
            settings.window_start = "08:00".into();
            let hidden_reference = compute_summaries(tx, settings.clone(), 1000)?;
            tx.execute("UPDATE services SET hidden_for_guest = 0 WHERE id = 3", [])?;
            let visible_reference = compute_summaries(tx, settings, 1000)?;
            Ok((hidden_reference, visible_reference))
        })
        .await
        .unwrap();
    *fixture.service.cache.write().unwrap() = Some(summaries);

    let public = fixture
        .send(request(PUBLIC, None).body(Body::empty()).unwrap())
        .await;
    assert_eq!(public.status(), StatusCode::OK);
    let public = response_json(public).await;
    assert_eq!(
        public["nodes"]["1"]["groups"],
        json!({"ct": {"latency_ms": 40.0, "loss": 0.0}})
    );
    assert_eq!(public["nodes"]["4"]["blocked"], false);

    let auth = fixture
        .send(
            request(AUTH, Some(&fixture.admin))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(auth.status(), StatusCode::OK);
    let auth = response_json(auth).await;
    assert_eq!(
        auth["data"]["nodes"]["1"]["groups"],
        json!({"ct": {"latency_ms": 5020.0, "loss": 0.0},
               "cu": {"latency_ms": 10000.0, "loss": 0.0}})
    );
    assert_eq!(auth["data"]["nodes"]["4"]["blocked"], true);
    assert_eq!(auth["data"]["nodes"]["2"]["blocked"], false);

    *fixture.service.cache.write().unwrap() = Some(visible_reference);
    let public = fixture
        .send(request(PUBLIC, None).body(Body::empty()).unwrap())
        .await;
    assert_eq!(public.status(), StatusCode::OK);
    let public = response_json(public).await;
    assert_eq!(public["nodes"]["4"]["blocked"], true);
    assert_eq!(public["nodes"]["2"]["blocked"], true);
}

#[tokio::test]
async fn automatic_groups_use_covered_visible_ipv4_services_before_manual_fallback() {
    let fixture = Fixture::new().await;
    let summaries = fixture
        .service
        .database
        .write(|tx| {
            tx.execute_batch(
                "UPDATE nodes SET hidden_for_guest = 0 WHERE id = 2;
                 UPDATE services SET cover = 'include', server_ids = '[1]' WHERE id = 1;
                 INSERT INTO services
                    (id, owner_id, name, target, operator, ip_family, cover, server_ids,
                     hidden_for_guest, created_at, updated_at)
                 VALUES
                    (2, 1, '电信', 'example.com', 'ct', 'ipv4', 'include', '[1]', 0, 0, 0),
                    (3, 1, '电信 v6', 'example.com', 'ct', 'ipv6', 'include', '[1,2]', 0, 0, 0),
                    (4, 1, '联通', 'example.com', 'cu', 'ipv4', 'exclude', '[2]', 0, 0, 0),
                    (5, 1, '移动', 'example.com', 'cm', 'ipv4', 'include', '[2]', 0, 0, 0),
                    (6, 1, '隐藏电信', 'example.com', 'ct', 'ipv4', 'include', '[1]', 1, 0, 0),
                    (7, 1, '未分类', 'example.com', 'other', 'ipv4', 'include', '[2]', 0, 0, 0),
                    (8, 1, '未分类 v6', 'example.com', 'other', 'ipv6', 'include', '[2]', 0, 0, 0),
                    (9, 2, '成员联通', 'example.com', 'cu', 'ipv4', 'exclude', '[]', 0, 0, 0);
                 INSERT INTO probe_records (node_id, ts, service_id, latency_ms, packet_loss)
                 VALUES
                    (1, 1000, 1, 900, 90), (2, 1000, 1, 900, 90),
                    (1, 1000, 2, 20, 2), (2, 1000, 2, 900, 90),
                    (1, 1000, 3, 900, 90), (2, 1000, 3, 900, 90),
                    (1, 1000, 4, 30, 3), (2, 1000, 4, 900, 90),
                    (1, 1000, 5, 900, 90), (2, 1000, 5, 40, 4),
                    (1, 1000, 6, 60, 6),
                    (2, 1000, 7, 50, 5), (2, 1000, 8, 900, 90),
                    (1, 1000, 9, 900, 90), (2, 1000, 9, 70, 7);",
            )?;
            let mut settings = load_settings(tx)?;
            settings.window_start = "08:00".into();
            settings.groups[0].service_ids = vec![1, 7, 8, 5];
            settings.groups[1].service_ids = vec![7];
            Ok(compute_summaries(tx, settings, 1000)?)
        })
        .await
        .unwrap();

    let assert_group = |node: &NodeSummary, key: &str, latency: f64, loss: f64| {
        assert_eq!(node.groups[key].latency_ms, Some(latency));
        assert_eq!(node.groups[key].loss, Some(loss));
    };
    let public = &summaries.public.nodes;
    let authenticated = &summaries.authenticated.nodes;
    assert_group(&public[&1], "ct", 20.0, 2.0);
    assert_group(&authenticated[&1], "ct", 40.0, 4.0);
    assert_group(&public[&1], "cu", 30.0, 3.0);
    assert!(!public[&1].groups.contains_key("cm"));
    for nodes in [public, authenticated] {
        assert_group(&nodes[&2], "ct", 50.0, 5.0);
        assert_group(&nodes[&2], "cu", 70.0, 7.0);
        assert_group(&nodes[&2], "cm", 40.0, 4.0);
    }
}

fn node_ids(payload: &Value) -> Vec<&str> {
    payload["nodes"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}
