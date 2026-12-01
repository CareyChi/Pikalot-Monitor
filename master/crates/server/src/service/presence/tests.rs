use super::*;
use crate::service::{
    agent::AgentHub,
    http::{self, ClientIps, IpSource},
    waf_management,
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::Request,
};
use pikalot_core::{
    account::login,
    storage::{initialize, migrations, Database, InitOptions},
};
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

const IP: &str = "192.0.2.1";

#[test]
fn repeated_heartbeats_keep_first_connection_and_expire_after_ninety_seconds() {
    let state = Presence::default();
    let ip = IP.parse().unwrap();
    let start = Instant::now();
    state.admit(ip, start).ok().unwrap();
    state.update(ip, 1, false, Some(7), 1, start).ok().unwrap();
    state.update(ip, 2, false, None, 2, start).ok().unwrap();
    let page = state.list(1, 0, start);
    assert_eq!(page.total, 2);
    assert_eq!(page.items[0].connected_at, 2);
    state.update(ip, 2, true, None, 3, start).ok().unwrap();
    assert_eq!(state.list(25, 0, start).total, 1);
    for minute in 1..=6 {
        let now = start + Duration::from_secs(60 * minute);
        state.admit(ip, now).ok().unwrap();
        state.update(ip, 1, false, None, 4, now).ok().unwrap();
        let page = state.list(25, 0, now);
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].connected_at, 1);
        assert_eq!(page.items[0].user_id, Some(7));
    }
    assert_eq!(state.list(25, 0, start + Duration::from_secs(450)).total, 0);
}

#[test]
fn page_and_request_limits_are_independent_and_leave_counts() {
    let state = Presence::default();
    let ip = IP.parse().unwrap();
    let start = Instant::now();
    for id in 0..PAGE_LIMIT as u128 {
        state.admit(ip, start).ok().unwrap();
        state.update(ip, id, false, None, 1, start).ok().unwrap();
    }
    state.admit(ip, start).ok().unwrap();
    assert_eq!(
        state
            .update(ip, PAGE_LIMIT as u128, false, None, 1, start)
            .unwrap_err()
            .into_response()
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    for _ in PAGE_LIMIT + 1..REQUEST_LIMIT {
        state.admit(ip, start).ok().unwrap();
        state.update(ip, 0, true, None, 1, start).ok().unwrap();
    }
    assert_eq!(
        state.admit(ip, start).unwrap_err().into_response().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    let next = start + RATE_WINDOW;
    state.admit(ip, next).ok().unwrap();
    state
        .update(ip, PAGE_LIMIT as u128, false, None, 2, next)
        .ok()
        .unwrap();
    assert_eq!(state.list(25, 0, next).total, PAGE_LIMIT);
    state.remove_ips(&[ip]);
    assert_eq!(state.list(25, 0, next).total, 0);
}

#[tokio::test]
async fn http_heartbeats_use_resolved_ip_and_only_admins_can_list() {
    const NOW: i64 = 1_000_000;
    const PRESENCE: &str = "/api/v1/presence";
    const ONLINE: &str = "/api/v1/online-users";
    const BLOCK: &str = "/api/v1/online-users/batch-block";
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
    let admin = login(&db, "admin", "test-password", IP, NOW).await.unwrap();
    let cookie = format!("{SESSION_COOKIE_NAME}={}", admin.token);
    let ips = ClientIps::new(
        vec!["127.0.0.1/32".parse().unwrap()],
        IpSource::new(false, "x-real-ip".into()).unwrap(),
        IpSource::new(true, String::new()).unwrap(),
    );
    let state = Presence::default();
    let router = http::finish(waf_management::mount(mount(http::routes())), ips)
        .layer(Extension(AuthContext::with_clock(
            db.clone(),
            Arc::new(|| NOW),
        )))
        .layer(Extension(AgentHub::new(db)))
        .layer(Extension(state.clone()));
    let send = |peer: &str, uri: &str, body: Option<Value>, signed_in: bool| {
        let mut request = Request::builder()
            .method(if body.is_some() { "POST" } else { "GET" })
            .uri(uri)
            .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()))
            .header("x-real-ip", IP)
            .header(
                "content-type",
                if uri == BLOCK {
                    "application/json"
                } else {
                    "text/plain"
                },
            );
        if signed_in {
            request = request.header("cookie", &cookie);
            if uri == BLOCK {
                request = request.header("x-csrf-token", &admin.session.csrf_token);
            }
        }
        router.clone().oneshot(
            request
                .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .unwrap(),
        )
    };
    let trusted = "127.0.0.1:5000";
    let untrusted = "192.0.2.2:5000";
    let page = json!({"page_id": "0123456789abcdef0123456789abcdef"});
    let other = json!({"page_id": "1123456789abcdef0123456789abcdef"});
    assert_eq!(
        send(trusted, PRESENCE, Some(json!({"page_id": "bad"})), false)
            .await
            .unwrap()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    for (peer, body) in [(trusted, page.clone()), (untrusted, other)] {
        assert_eq!(
            send(peer, PRESENCE, Some(body), true)
                .await
                .unwrap()
                .status(),
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(state.count(), 2);
    assert_eq!(
        send(trusted, ONLINE, None, false).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    for (uri, ip, user_id) in [
        (
            "/api/v1/online-users?limit=1",
            IP,
            Some(admin.session.user.id),
        ),
        ("/api/v1/online-users?limit=1&offset=1", "192.0.2.2", None),
    ] {
        let response = send(trusted, uri, None, true).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"data": {"total": 2, "items": [
                {"ip": ip, "user_id": user_id, "connected_at": NOW}
            ]}})
        );
    }
    let mut leave = page;
    leave["leave"] = json!(true);
    assert_eq!(
        send(trusted, PRESENCE, Some(leave), false)
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(state.count(), 1);
    assert_eq!(
        send(
            trusted,
            BLOCK,
            Some(json!({"ips": ["::ffff:192.0.2.2"]})),
            true,
        )
        .await
        .unwrap()
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(state.count(), 0);
    assert_eq!(
        send(untrusted, PRESENCE, Some(json!({})), false)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
}
