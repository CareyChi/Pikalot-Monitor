use super::*;
use crate::service::{
    account::{self, Clock},
    agent::{AgentConfig, AgentHub},
    http::{self, ClientIps, IpSource},
    notify::{Message, MessageBody},
    outbound::Outbound,
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{HeaderMap, Request},
    routing::any,
};
use pikalot_core::{
    account::hash_token,
    api_token::{self, TokenCreate},
    storage::{initialize, migrations, Database, InitOptions},
};
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tokio::{
    net::TcpListener,
    sync::mpsc,
    time::{timeout, Duration},
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;

struct App {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    hub: AgentHub,
    router: Router,
    notifier: Notifier,
    stop: CancellationToken,
    worker: tokio::task::JoinHandle<()>,
}

impl App {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notification-api.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "localhost:8008",
                agent_tls: false,
                site_name: "notification test",
                admin_user: "admin",
                password: Some("fake-password"),
            },
        )
        .unwrap();
        let db = Arc::new(Database::open(path).unwrap());
        db.write(|tx| {
            tx.execute(
                "INSERT INTO sessions(token_hash,user_id,csrf_token,ip,expires_at)
                VALUES (?1,1,'fake-csrf','127.0.0.1',?2)",
                (hash_token("fake-session"), NOW + 3_600_000),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let hub = AgentHub::with_config(db.clone(), AgentConfig::default(), clock.clone());
        let auth = account::AuthContext::with_clock(db.clone(), clock);
        let stop = CancellationToken::new();
        let (notifier, worker) = Notifier::start(
            db.clone(),
            hub.clone(),
            Outbound::new().unwrap(),
            stop.clone(),
        );
        let router = http::finish(
            mount(http::routes()),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(auth))
        .layer(Extension(notifier.clone()));
        Self {
            _dir: dir,
            db,
            hub,
            router,
            notifier,
            stop,
            worker,
        }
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
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        } else {
            request = request
                .header("cookie", "pikalot_session=fake-session")
                .header("x-csrf-token", "fake-csrf");
        }
        let mut request = request.body(Body::from(body.to_string())).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo("127.0.0.1:9000".parse::<SocketAddr>().unwrap()));
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (
            status,
            if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            },
        )
    }

    async fn token(&self, scope: &str) -> String {
        api_token::create(
            &self.db,
            1,
            TokenCreate {
                name: "notification".into(),
                scopes: vec![scope.into()],
                server_ids: vec![],
                expires_in_days: 1,
            },
            NOW,
        )
        .await
        .unwrap()
        .token
    }

    async fn shutdown(self) {
        self.stop.cancel();
        self.worker.await.unwrap();
        self.hub.shutdown().await;
    }
}

struct Captured {
    method: String,
    headers: HeaderMap,
    body: Vec<u8>,
}

#[derive(Clone)]
struct Endpoint {
    status: StatusCode,
    sent: mpsc::UnboundedSender<Captured>,
    release: Option<CancellationToken>,
}

async fn capture(
    Extension(endpoint): Extension<Endpoint>,
    request: Request<Body>,
) -> (StatusCode, &'static str) {
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, 1024 * 1024).await.unwrap().to_vec();
    endpoint
        .sent
        .send(Captured {
            method: parts.method.to_string(),
            headers: parts.headers,
            body,
        })
        .unwrap();
    if let Some(release) = endpoint.release {
        release.cancelled().await;
    }
    (endpoint.status, "fake-private-response")
}

struct Mock {
    url: String,
    received: mpsc::UnboundedReceiver<Captured>,
    release: CancellationToken,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl Mock {
    async fn start(status: u16) -> Self {
        Self::with_wait(status, false).await
    }

    async fn with_wait(status: u16, wait: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/notify", listener.local_addr().unwrap());
        let (sent, received) = mpsc::unbounded_channel();
        let status = StatusCode::from_u16(status).unwrap();
        let release = CancellationToken::new();
        let endpoint = Endpoint {
            status,
            sent,
            release: wait.then(|| release.clone()),
        };
        let stop = CancellationToken::new();
        let stopping = stop.clone();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new()
                    .route("/notify", any(capture))
                    .layer(Extension(endpoint)),
            )
            .with_graceful_shutdown(stopping.cancelled_owned())
            .await
            .unwrap();
        });
        Self {
            url,
            received,
            release,
            stop,
            task,
        }
    }

    async fn next(&mut self) -> Captured {
        timeout(Duration::from_secs(5), self.received.recv())
            .await
            .unwrap()
            .unwrap()
    }

    async fn shutdown(self) {
        self.stop.cancel();
        self.release.cancel();
        timeout(Duration::from_secs(5), self.task)
            .await
            .unwrap()
            .unwrap();
    }
}

fn config(url: &str) -> Value {
    json!({"name":"fixture","url":url,"method":"POST","headers":"{\"X-Fixture\":\"fixture\"}",
        "body":"{\"text\":\"#PIKALOT#\",\"node\":\"#SERVER.NAME#\"}","content_type":"json"})
}

#[tokio::test]
async fn failed_test_never_inserts_or_overwrites_and_error_hides_response() {
    let app = App::new().await;
    let mut mock = Mock::start(503).await;
    let input = config(&mock.url);
    let (status, error) = app
        .send("POST", "/api/v1/notifications", None, input.clone())
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(!error.to_string().contains("fake-private-response"));
    assert!(!error.to_string().contains(&mock.url));
    assert!(notification::list_notifications(&app.db)
        .await
        .unwrap()
        .is_empty());
    mock.next().await;
    let mut skipped = input.clone();
    skipped["skip_test"] = json!(true);
    let (status, created) = app
        .send("POST", "/api/v1/notifications", None, skipped)
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(mock.received.try_recv().is_err());
    let id = created["data"]["id"].as_i64().unwrap();
    let mut changed = input;
    changed["name"] = json!("must not persist");
    assert_eq!(
        app.send("PUT", &format!("/api/v1/notifications/{id}"), None, changed)
            .await
            .0,
        StatusCode::BAD_GATEWAY
    );
    mock.next().await;
    assert_eq!(
        notification::get_notification(&app.db, id)
            .await
            .unwrap()
            .unwrap()
            .config
            .name,
        "fixture"
    );
    app.shutdown().await;
    mock.shutdown().await;
}

#[tokio::test]
async fn successful_save_and_queued_delivery_use_current_language_and_fields() {
    let app = App::new().await;
    let mut mock = Mock::start(200).await;
    app.db
        .write(|tx| {
            tx.execute(
                "UPDATE settings SET value='\"en\"' WHERE key='language'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let (status, created) = app
        .send("POST", "/api/v1/notifications", None, config(&mock.url))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sent = mock.next().await;
    assert_eq!(sent.method, "POST");
    assert_eq!(sent.headers["content-type"], "application/json");
    assert_eq!(sent.headers["x-fixture"], "fixture");
    assert_eq!(
        serde_json::from_slice::<Value>(&sent.body).unwrap(),
        json!({"text":"[Pikalot] Test message","node":""})
    );
    let id = created["data"]["id"].as_i64().unwrap();
    let (status, group) = app
        .send(
            "POST",
            "/api/v1/notification-groups",
            None,
            json!({"name":"group","notification_ids":[id]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let group_id = group["data"]["id"].as_i64().unwrap();
    app.db
        .write(|tx| {
            tx.execute(
                "UPDATE settings SET value='\"zh-CN\"' WHERE key='language'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    app.notifier.enqueue(
        Some(group_id),
        Message {
            body: MessageBody::Test,
            node: None,
        },
    );
    let sent = mock.next().await;
    assert_eq!(
        serde_json::from_slice::<Value>(&sent.body).unwrap()["text"],
        "[Pikalot] 测试消息"
    );
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/notifications/batch-delete",
            None,
            json!({"ids":[id,id]})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (_, groups) = app
        .send("GET", "/api/v1/notification-groups", None, Value::Null)
        .await;
    assert_eq!(groups["data"][0]["notification_ids"], json!([]));
    app.shutdown().await;
    mock.shutdown().await;
}

#[tokio::test]
async fn all_notification_routes_enforce_explicit_scopes_and_validation() {
    let app = App::new().await;
    let wrong = app.token("pikalot:server:read").await;
    for (method, path) in [
        ("GET", "/api/v1/notifications"),
        ("POST", "/api/v1/notifications"),
        ("PUT", "/api/v1/notifications/1"),
        ("POST", "/api/v1/notifications/batch-delete"),
        ("GET", "/api/v1/notification-groups"),
        ("POST", "/api/v1/notification-groups"),
        ("PUT", "/api/v1/notification-groups/1"),
        ("POST", "/api/v1/notification-groups/batch-delete"),
    ] {
        assert_eq!(
            app.send(method, path, Some(&wrong), Value::Null).await.0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
    let write = app.token("pikalot:notification:write").await;
    let bad = json!({"name":"bad","url":"file:///tmp/fixture","skip_test":true});
    assert_eq!(
        app.send("POST", "/api/v1/notifications", Some(&write), bad)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let create = json!({"name":"n","url":"http://127.0.0.1:9","skip_test":true});
    assert_eq!(
        app.send("POST", "/api/v1/notifications", Some(&write), create)
            .await
            .0,
        StatusCode::CREATED
    );
    assert_eq!(
        app.send("GET", "/api/v1/notifications", Some(&write), Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let read = app.token("pikalot:notification:read").await;
    assert_eq!(
        app.send("GET", "/api/v1/notifications", Some(&read), Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    let group = app.token("pikalot:notification-group:write").await;
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/notification-groups",
            Some(&group),
            json!({"name":"bad","notification_ids":[999]})
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    app.shutdown().await;
}

#[tokio::test]
async fn stopping_save_tests_cancels_inflight_requests_and_preserves_stored_values() {
    let app = App::new().await;
    let mut mock = Mock::with_wait(200, true).await;
    let mut original = config(&mock.url);
    original["skip_test"] = json!(true);
    let (_, saved) = app
        .send("POST", "/api/v1/notifications", None, original)
        .await;
    let id = saved["data"]["id"].as_i64().unwrap();
    let replace_path = format!("/api/v1/notifications/{id}");
    let url = mock.url.clone();
    let mut changed = config(&mock.url);
    changed["name"] = json!("must remain absent");
    {
        let operations = async {
            tokio::join!(
                app.send("POST", "/api/v1/notifications", None, config(&url)),
                app.send("PUT", &replace_path, None, changed),
            )
        };
        tokio::pin!(operations);
        tokio::select! {
            _ = &mut operations => panic!("slow mock must hold both requests"),
            _ = async { mock.next().await; mock.next().await; } => {}
        }
        app.stop.cancel();
        let (created, replaced) = timeout(Duration::from_secs(1), &mut operations)
            .await
            .unwrap();
        assert_eq!(created.0, StatusCode::BAD_GATEWAY);
        assert_eq!(replaced.0, StatusCode::BAD_GATEWAY);
        assert!(!created.1.to_string().contains(&mock.url));
    }
    let rows = notification::list_notifications(&app.db).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].config.name, "fixture");
    assert_eq!(
        timeout(
            Duration::from_secs(1),
            app.send("POST", "/api/v1/notifications", None, config(&mock.url),)
        )
        .await
        .unwrap()
        .0,
        StatusCode::BAD_GATEWAY
    );
    assert!(mock.received.try_recv().is_err());
    app.shutdown().await;
    mock.shutdown().await;
}

#[tokio::test]
async fn expanded_test_over_limit_never_reaches_http_or_storage() {
    let app = App::new().await;
    let mut mock = Mock::start(200).await;
    let mut input = config(&mock.url);
    input["body"] = json!(json!({"text":"#PIKALOT#".repeat(450_000)}).to_string());
    assert_eq!(
        app.send("POST", "/api/v1/notifications", None, input.clone())
            .await
            .0,
        StatusCode::PAYLOAD_TOO_LARGE,
    );
    let pikalot_core::account::SessionLookup::Valid(session) =
        pikalot_core::account::authenticate_session(&app.db, "fake-session", "127.0.0.1", NOW)
            .await
            .unwrap()
    else {
        panic!("fixture session must be valid")
    };
    let auth = ApiAuth::Session(account::AuthUser { session });
    let context = AuthContext::with_clock(app.db.clone(), Arc::new(|| NOW));
    let error = save_notification(auth, context, app.notifier.clone(), None, input)
        .await
        .unwrap_err()
        .into_response();
    assert_eq!(error.status(), StatusCode::BAD_GATEWAY);
    let error = to_bytes(error.into_body(), 1024).await.unwrap();
    assert!(!String::from_utf8_lossy(&error).contains(&mock.url));
    assert!(notification::list_notifications(&app.db)
        .await
        .unwrap()
        .is_empty());
    assert!(timeout(Duration::from_millis(100), mock.received.recv())
        .await
        .is_err());
    app.shutdown().await;
    mock.shutdown().await;
}
