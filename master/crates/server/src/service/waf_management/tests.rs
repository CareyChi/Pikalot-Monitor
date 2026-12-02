use super::*;
use crate::service::http::{self, ClientIps, IpSource};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::Request,
};
use pikalot_core::{
    account::{login, CreatedSession},
    storage::{initialize, migrations, Database, InitOptions},
};
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;

const BLOCK: &str = "/api/v1/online-users/batch-block";
const LIST: &str = "/api/v1/waf";
const UNBLOCK: &str = "/api/v1/waf/batch-unblock";
const NOW: i64 = 1_000_000;
const SOURCE: &str = "192.0.2.1";

#[tokio::test]
async fn management_requires_admin_and_applies_batches_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "example.com:8008",
            agent_tls: false,
            site_name: "测试面板",
            admin_user: "admin",
            password: Some("test-password"),
        },
    )
    .unwrap();
    let db = Arc::new(Database::open(path).unwrap());
    db.write(|tx| {
        tx.execute(
            "INSERT INTO users (username, password_hash, role, agent_secret)
             SELECT 'member', password_hash, 'member', 'test-member-secret'
             FROM users WHERE username = 'admin'",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let admin = login(&db, "admin", "test-password", SOURCE, NOW)
        .await
        .unwrap();
    assert!(login(&db, "member", "test-password", SOURCE, NOW)
        .await
        .is_err());
    let ips = ClientIps::new(
        vec!["127.0.0.1/32".parse().unwrap()],
        IpSource::new(false, "x-real-ip".into()).unwrap(),
        IpSource::new(true, String::new()).unwrap(),
    );
    let router = http::finish(mount(http::routes()), ips)
        .layer(Extension(AuthContext::with_clock(
            db.clone(),
            Arc::new(|| NOW),
        )))
        .layer(Extension(Presence::default()))
        .layer(Extension(AgentHub::new(db.clone())));
    let send = |path, body, session, csrf| request(&router, path, body, session, csrf);
    let targets = json!({"ips": ["192.0.2.2", "2001:0db8::2", "192.0.2.2"]});
    for path in [LIST, BLOCK, UNBLOCK] {
        let body = (path != LIST).then(|| targets.clone());
        let (status, _) = send(path, body.clone(), None, false).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        if path != LIST {
            let (status, error) = send(path, body, Some(&admin), false).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(error["error"]["code"], "CSRF_INVALID");
        }
    }
    for path in [BLOCK, UNBLOCK] {
        for invalid in [json!({"ips": []}), json!({"ips": ["192.0.2.2", "bad"]})] {
            let (status, error) = send(path, Some(invalid), Some(&admin), true).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(error["error"]["fields"]["ips"], "invalid");
        }
    }
    let (status, error) = send(
        BLOCK,
        Some(json!({"ips": ["192.0.2.2", "::ffff:192.0.2.1"]})),
        Some(&admin),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"]["code"], "CONFLICT");
    let (_, page) = send(LIST, None, Some(&admin), false).await;
    assert_eq!(page["data"], json!({"total": 0, "items": []}));

    db.waf()
        .record_login_failure("192.0.2.2".parse().unwrap(), NOW - 3_000);
    db.waf()
        .record_login_failure("192.0.2.3".parse().unwrap(), NOW - 3_000);
    let (status, _) = send(BLOCK, Some(targets.clone()), Some(&admin), true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for ip in ["192.0.2.2", "2001:db8::2"] {
        assert!(db.waf().is_manually_blocked(ip.parse().unwrap()));
    }

    let (_, full) = send(LIST, None, Some(&admin), false).await;
    assert_eq!(full["data"]["total"], 3);
    assert_eq!(full["data"]["items"][0]["blocked_at"], NOW);
    assert_eq!(full["data"]["items"][0]["kind"], "manual");
    assert_eq!(full["data"]["items"][0]["reason"], "manual");
    assert_eq!(full["data"]["items"][0]["expires_at"], Value::Null);
    assert_eq!(full["data"]["items"][2]["kind"], "login_cooldown");
    assert_eq!(full["data"]["items"][2]["expires_at"], NOW + 7_000);
    let (status, page) = send("/api/v1/waf?limit=1&offset=2", None, Some(&admin), false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["data"]["total"], 3);
    assert_eq!(page["data"]["items"], json!([full["data"]["items"][2]]));
    let (status, _) = send("/api/v1/waf?limit=101", None, Some(&admin), false).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, _) = send(
        UNBLOCK,
        Some(json!({"ips": ["192.0.2.2", "2001:db8::2", "192.0.2.3"]})),
        Some(&admin),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for ip in ["192.0.2.2", "2001:db8::2"] {
        assert!(!db.waf().is_manually_blocked(ip.parse().unwrap()));
    }
    assert!(!db.waf().login_limited("192.0.2.3".parse().unwrap(), NOW));
    let (_, page) = send(LIST, None, Some(&admin), false).await;
    assert_eq!(page["data"], json!({"total": 0, "items": []}));
}

async fn request(
    router: &Router,
    path: &str,
    body: Option<Value>,
    session: Option<&CreatedSession>,
    csrf: bool,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(if body.is_some() { "POST" } else { "GET" })
        .uri(path)
        .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
        .header("x-real-ip", SOURCE)
        .header("content-type", "application/json");
    if let Some(session) = session {
        request = request.header("cookie", format!("pikalot_session={}", session.token));
        if csrf {
            request = request.header("x-csrf-token", &session.session.csrf_token);
        }
    }
    let body = body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    let body = if status == StatusCode::NO_CONTENT {
        assert!(bytes.is_empty());
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}
