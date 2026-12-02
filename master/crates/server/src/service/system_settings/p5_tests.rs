use super::*;
use crate::service::http;
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use pikalot_core::{
    account::{login, CreatedSession},
    api_token::{self, TokenCreate},
    storage::{initialize, migrations, Database, InitOptions},
};
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;

struct Fixture {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    router: Router,
    session: CreatedSession,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "localhost:8008",
                agent_tls: false,
                site_name: "P5 settings",
                admin_user: "admin",
                password: Some("fake-password"),
            },
        )
        .unwrap();
        let db = Arc::new(Database::open(path).unwrap());
        let context = AuthContext::with_clock(db.clone(), Arc::new(|| 1_000_000));
        let session = login(&db, "admin", "fake-password", "127.0.0.1", 1_000_000)
            .await
            .unwrap();
        let ips = ClientIps::new(
            vec![],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        let router = http::finish(mount(http::routes()), ips)
            .layer(Extension(context))
            .layer(Extension(MonitoringEvents::default()));
        Self {
            _dir: dir,
            db,
            router,
            session,
        }
    }

    async fn token(&self, scope: &str) -> String {
        api_token::create(
            &self.db,
            1,
            TokenCreate {
                name: "settings".into(),
                scopes: vec![scope.into()],
                server_ids: vec![],
                expires_in_days: 90,
            },
            1_000_000,
        )
        .await
        .unwrap()
        .token
    }

    async fn request(
        &self,
        method: &str,
        body: Value,
        token: Option<&str>,
        csrf: bool,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri("/api/v1/settings")
            .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        } else {
            request = request.header("cookie", format!("pikalot_session={}", self.session.token));
            if csrf {
                request = request.header("x-csrf-token", &self.session.session.csrf_token);
            }
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 16384).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }
}

#[tokio::test]
async fn p5_settings_http_permissions_and_immediate_updates() {
    let env = Fixture::new().await;
    let wrong = env.token("pikalot:server:read").await;
    let admin = env.token("pikalot:admin:*").await;
    for method in ["GET", "PATCH"] {
        assert_eq!(
            env.request(method, json!({}), Some(&wrong), false).await.0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        env.request("PATCH", json!({"mcp_enabled":true}), None, false)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, saved) = env.request("PATCH", json!({
        "mcp_enabled": true, "reserved_hosts": ["Panel.Example."],
        "oauth2_callback_host": "Login.Example.:443", "ddns_dns_servers": ["127.0.0.1:5353"],
        "ip_change_notify": {"enabled":true,"cover":"include","server_ids":[],"notification_group_id":null,"show_full_ip":false}
    }), Some(&admin), false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["data"]["reserved_hosts"], json!(["panel.example"]));
    assert_eq!(saved["data"]["oauth2_callback_host"], "login.example:443");
    assert_eq!(env.request("GET", Value::Null, None, false).await.1, saved);
    assert!(p5::load(&env.db).await.unwrap().mcp_enabled);
}

#[tokio::test]
async fn p5_settings_http_invalid_references_do_not_partially_save() {
    let env = Fixture::new().await;
    let before = env.request("GET", Value::Null, None, false).await.1;
    for (patch, key) in [
        (
            json!({"reserved_hosts":["http://invalid"]}),
            "reserved_hosts.0",
        ),
        (
            json!({"ddns_dns_servers":["dns.example"]}),
            "ddns_dns_servers.0",
        ),
        (json!({"mcp_enabled":"true"}), "mcp_enabled"),
        (
            json!({"ip_change_notify":{"enabled":true,"cover":"include","server_ids":[999],"notification_group_id":null,"show_full_ip":false}}),
            "ip_change_notify.server_ids.0",
        ),
        (
            json!({"ip_change_notify":{"enabled":true,"cover":"exclude","server_ids":[],"notification_group_id":999,"show_full_ip":false}}),
            "ip_change_notify.notification_group_id",
        ),
    ] {
        let mut patch = patch.as_object().unwrap().clone();
        patch.insert("site_name".into(), json!("must roll back"));
        let (status, error) = env.request("PATCH", Value::Object(patch), None, true).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error["error"]["code"], "VALIDATION_FAILED");
        assert!(error["error"]["fields"][key].is_string());
        assert_eq!(env.request("GET", Value::Null, None, false).await.1, before);
    }
}

#[tokio::test]
async fn p5_settings_invalid_bearer_is_unauthenticated() {
    for method in ["GET", "PATCH"] {
        let env = Fixture::new().await;
        let (status, body) = env
            .request(method, json!({}), Some("pkl_invalid"), false)
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["error"]["code"], "UNAUTHENTICATED");
    }
}
#[tokio::test]
async fn p5_settings_scoped_tokens_validate_old_and_new_ip_coverage_atomically() {
    let env = Fixture::new().await;
    env.db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO nodes(id,uuid,owner_id,name) VALUES
            (1,'00000000-0000-4000-8000-000000000001',1,'one'),
            (2,'00000000-0000-4000-8000-000000000002',1,'two');",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let token = api_token::create(
        &env.db,
        1,
        TokenCreate {
            name: "limited".into(),
            scopes: vec!["pikalot:admin:*".into()],
            server_ids: vec![1],
            expires_in_days: 1,
        },
        1_000_000,
    )
    .await
    .unwrap()
    .token;
    let config = |cover: &str, ids: Vec<i64>| {
        json!({"enabled":true,"cover":cover,
        "server_ids":ids,"notification_group_id":null,"show_full_ip":false})
    };
    let before = env.request("GET", Value::Null, None, false).await.1;
    let allowed = config("include", vec![1]);
    assert_eq!(
        env.request(
            "PATCH",
            json!({"ip_change_notify":allowed,"site_name":"must roll back"}),
            Some(&token),
            false
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(env.request("GET", Value::Null, None, false).await.1, before);
    assert_eq!(
        env.request("PATCH", json!({"ip_change_notify":allowed}), None, true)
            .await
            .0,
        StatusCode::OK
    );
    let before = env.request("GET", Value::Null, None, false).await.1;
    for new in [config("exclude", vec![]), config("include", vec![2])] {
        let (status, body) = env
            .request(
                "PATCH",
                json!({"ip_change_notify":new,"mcp_enabled":true}),
                Some(&token),
                false,
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(env.request("GET", Value::Null, None, false).await.1, before);
    }
    assert_eq!(
        env.request(
            "PATCH",
            json!({"ip_change_notify":allowed,"mcp_enabled":true}),
            Some(&token),
            false
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        env.request(
            "PATCH",
            json!({"ip_change_notify":config("include",vec![2])}),
            None,
            true
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        env.request(
            "PATCH",
            json!({"ip_change_notify":allowed}),
            Some(&token),
            false
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
}
