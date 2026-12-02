use super::*;
use crate::service::{
    account::{ApiAuth, Clock, TokenAccess, SESSION_COOKIE_NAME},
    http::{self, ClientIps, IpSource},
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request},
    routing::get,
};
use pikalot_core::{
    account,
    storage::{migrations, Database},
    waf,
};
use serde_json::json;
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
};
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;

struct App {
    _directory: tempfile::TempDir,
    database: Arc<Database>,
    clock: Arc<AtomicI64>,
    router: Router,
}

impl App {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let database = Arc::new(Database::open(directory.path().join("tokens.db")).unwrap());
        database.migrate(vec![migrations::core()]).await.unwrap();
        database
            .write(|tx| {
                tx.execute_batch(
                    "INSERT INTO users(id, username, password_hash, role, agent_secret)
                VALUES (1, 'admin', 'fixture-hash', 'admin', 'fixture-admin-secret');
                INSERT INTO nodes(id, uuid, owner_id, name)
                VALUES (1, '00000000-0000-4000-8000-000000000001', 1, 'one'),
                       (2, '00000000-0000-4000-8000-000000000002', 1, 'two');",
                )?;
                tx.execute(
                    "INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
                VALUES (?1, 1, 'fixture-csrf', '127.0.0.1', ?2)",
                    (account::hash_token("fixture-session"), NOW + 3_600_000),
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let clock = Arc::new(AtomicI64::new(NOW));
        let clock_fn: Clock = {
            let clock = clock.clone();
            Arc::new(move || clock.load(Ordering::SeqCst))
        };
        let context = AuthContext::with_clock(database.clone(), clock_fn);
        let router = mount(crate::service::account::mount(http::routes()))
            .route(
                "/api/v1/scoped",
                get(scoped)
                    .post(scoped)
                    .layer(Extension(TokenAccess(&["pikalot:server:read"]))),
            )
            .route("/api/v1/unmarked", get(scoped))
            .route(
                "/api/v1/scoped-nodes/{id}",
                get(scoped_node).layer(Extension(TokenAccess(&["pikalot:server:read"]))),
            );
        let router = http::finish(
            router,
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(context));
        Self {
            _directory: directory,
            database,
            clock,
            router,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        cookie: bool,
        csrf: bool,
        bearer: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json");
        if cookie {
            request = request.header(
                header::COOKIE,
                format!("{SESSION_COOKIE_NAME}=fixture-session"),
            );
        }
        if csrf {
            request = request.header("x-csrf-token", "fixture-csrf");
        }
        if let Some(token) = bearer {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let mut request = request
            .body(Body::from(serde_json::to_vec(&body).unwrap()))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:19001".parse::<SocketAddr>().unwrap(),
        ));
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (
            status,
            if body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&body).unwrap()
            },
        )
    }

    async fn token(&self, scopes: &[&str], server_ids: &[i64]) -> (i64, String) {
        let (status, body) = self.send("POST", "/api/v1/api-tokens", true, true, None,
            json!({"name":"fixture","scopes":scopes,"server_ids":server_ids,"expires_in_days":1})).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        (
            body["data"]["id"].as_i64().unwrap(),
            body["data"]["token"].as_str().unwrap().to_owned(),
        )
    }
}

async fn scoped(auth: ApiAuth) -> Response {
    ok_data(json!({"user":auth.user().id,"token":auth.token().is_some()}))
}

async fn scoped_node(auth: ApiAuth, Path(id): Path<i64>) -> Result<Response, ApiError> {
    auth.require_nodes(&[id])?;
    Ok(ok_data(id))
}

#[tokio::test]
async fn api_token_crud_returns_plaintext_once_and_revokes_immediately() {
    let app = App::new().await;
    let (id, token) = app.token(&["pikalot:server:read"], &[1]).await;
    let (status, body) = app
        .send("GET", "/api/v1/api-tokens", true, false, None, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"][0]["id"], id);
    assert_eq!(body["data"][0]["server_ids"], json!([1]));
    assert_eq!(body["data"][0]["last_used_at"], Value::Null);
    assert!(body["data"][0].get("token").is_none());
    assert!(body["data"][0].get("token_hash").is_none());
    assert!(!body.to_string().contains(&token));
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped",
            false,
            false,
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::OK
    );
    let used = api_token::list(&app.database, 1).await.unwrap();
    assert_eq!(used[0].last_used_at, Some(NOW));
    assert_eq!(
        app.send(
            "DELETE",
            &format!("/api/v1/api-tokens/{id}"),
            true,
            true,
            None,
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped",
            true,
            false,
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn bearer_precedes_cookie_skips_csrf_and_respects_default_denial() {
    let app = App::new().await;
    let (_, token) = app.token(&["pikalot:*"], &[]).await;
    let (status, body) = app
        .send(
            "POST",
            "/api/v1/scoped",
            true,
            false,
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["token"], true);
    let (status, body) = app
        .send("POST", "/api/v1/scoped", true, false, None, Value::Null)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "CSRF_INVALID");
    for (method, path) in [
        ("GET", "/api/v1/unmarked"),
        ("GET", "/api/v1/session"),
        ("POST", "/api/v1/session/refresh"),
        ("DELETE", "/api/v1/session"),
        ("GET", "/api/v1/profile"),
        ("PATCH", "/api/v1/profile"),
        ("GET", "/api/v1/api-tokens"),
        ("POST", "/api/v1/api-tokens"),
        ("DELETE", "/api/v1/api-tokens/1"),
    ] {
        let (status, body) = app
            .send(method, path, true, true, Some(&token), json!({}))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {body}");
    }
    let (status, body) = app
        .send(
            "GET",
            "/api/v1/scoped",
            true,
            true,
            Some("bad-token"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "UNAUTHENTICATED");
}

#[tokio::test]
async fn scope_and_node_limits_are_independent() {
    let app = App::new().await;
    let (_, wrong) = app.token(&["pikalot:inventory:read"], &[1]).await;
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped",
            false,
            false,
            Some(&wrong),
            Value::Null
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (_, right) = app.token(&["pikalot:server:read"], &[1]).await;
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped-nodes/1",
            false,
            false,
            Some(&right),
            Value::Null
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped-nodes/2",
            false,
            false,
            Some(&right),
            Value::Null
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert!(waf::list_records(&app.database, 100, 0)
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn invalid_and_expired_tokens_count_as_token_failures() {
    let app = App::new().await;
    let (_, token) = app.token(&["pikalot:server:read"], &[]).await;
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped",
            true,
            false,
            Some("bad-token"),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let records = waf::list_records(&app.database, 100, 0).await.unwrap();
    assert_eq!(records.items.len(), 1);
    assert_eq!(records.items[0].block_identifier, "token");
    assert_eq!(records.items[0].last_reason, "token_invalid");
    assert_eq!(records.items[0].count, 1);
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped",
            false,
            false,
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    app.clock.store(NOW + 4_000, Ordering::SeqCst);
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped",
            false,
            false,
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(waf::list_records(&app.database, 100, 0)
        .await
        .unwrap()
        .items
        .is_empty());
    app.clock.store(NOW + 86_400_000, Ordering::SeqCst);
    assert_eq!(
        app.send(
            "GET",
            "/api/v1/scoped",
            false,
            false,
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        waf::list_records(&app.database, 100, 0)
            .await
            .unwrap()
            .items[0]
            .count,
        1
    );
}

#[tokio::test]
async fn create_validates_scopes_node_references_and_session_csrf() {
    let app = App::new().await;
    assert_eq!(
        app.send("GET", "/api/v1/api-tokens", false, false, None, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/api-tokens",
            true,
            false,
            None,
            json!({"name":"x","scopes":["pikalot:*"]})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for body in [
        json!({"name":"","scopes":["pikalot:*"]}),
        json!({"name":"x","scopes":["pikalot:admin:read"]}),
        json!({"name":"x","scopes":["pikalot:*"],"server_ids":[999]}),
        json!({"name":"x","scopes":["pikalot:*"],"expires_in_days":-1}),
        json!({"name":"x","scopes":"pikalot:*"}),
    ] {
        assert_eq!(
            app.send("POST", "/api/v1/api-tokens", true, true, None, body)
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert!(api_token::list(&app.database, 1).await.unwrap().is_empty());
}

#[tokio::test]
async fn malformed_or_duplicate_bearer_never_falls_back_to_cookie() {
    let app = App::new().await;
    let (_, token) = app.token(&["pikalot:server:read"], &[]).await;
    for values in [
        vec![format!("Bearer {token} extra")],
        vec![format!("Bearer {token}"), format!("Bearer {token}")],
        vec!["Basic fixture".to_owned(), format!("Bearer {token}")],
    ] {
        let mut request = Request::builder().uri("/api/v1/scoped").header(
            header::COOKIE,
            format!("{SESSION_COOKIE_NAME}=fixture-session"),
        );
        for value in values {
            request = request.header(header::AUTHORIZATION, value);
        }
        let mut request = request.body(Body::empty()).unwrap();
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:19001".parse::<SocketAddr>().unwrap(),
        ));
        let response = app.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        app.clock.fetch_add(1_000_000, Ordering::SeqCst);
    }
    assert_eq!(
        waf::list_records(&app.database, 100, 0)
            .await
            .unwrap()
            .items[0]
            .count,
        3
    );
}
