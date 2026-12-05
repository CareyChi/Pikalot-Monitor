use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    http::{ok_data, ApiError, ApiJson, ClientIps, ErrorCode, IpSource},
    mcp::McpContext,
};
use axum::{http::HeaderName, response::Response, routing::get, Extension, Router};
use pikalot_core::{
    monitoring::MonitoringEvents,
    settings::{load_system_settings, p5},
    storage::Result as StorageResult,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn mount(router: Router) -> Router {
    router.route(
        "/api/v1/settings",
        get(read_settings)
            .patch(write_settings)
            .layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
    )
}

fn internal<T>(result: StorageResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        if let Some(validation) = error.downcast_ref::<p5::ValidationError>() {
            return ApiError::validation("请检查请求字段", validation.0.clone());
        }
        if error.is::<p5::ScopeError>() {
            return ApiError::new(ErrorCode::Forbidden, "IP通知超出API令牌节点范围");
        }
        tracing::error!(%error, "系统设置存储操作失败");
        ApiError::new(ErrorCode::Internal, "系统设置存储操作失败")
    })
}

async fn read_settings(
    _admin: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    Ok(ok_data(internal(
        load_system_settings(context.database()).await,
    )?))
}

#[derive(Deserialize)]
struct IpSourceSettings {
    web_real_ip_header: String,
    web_use_direct_ip: bool,
    agent_real_ip_header: String,
    agent_use_direct_ip: bool,
    mcp_enabled: bool,
}

async fn write_settings(
    admin: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(ips): Extension<ClientIps>,
    Extension(events): Extension<MonitoringEvents>,
    mcp: Option<Extension<McpContext>>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let Value::Object(updates) = value else {
        return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象"));
    };
    let mut fields = BTreeMap::new();
    for (key, value) in &updates {
        let valid = match key.as_str() {
            "site_name" | "custom_code" | "dashboard_custom_code" => value.is_string(),

            "dispatch_timeout_secs" => matches!(value.as_u64(), Some(10..=3600)),
            "default_packet_size" => matches!(value.as_u64(), Some(40..=1400)),
            "default_probe_mode" => matches!(value.as_str(), Some("large" | "small")),
            "default_probe_interval_secs" => value.as_i64().is_some_and(|seconds| seconds >= 1),
            "web_use_direct_ip" | "agent_use_direct_ip" | "hide_footer" => value.is_boolean(),
            "web_real_ip_header" | "agent_real_ip_header" => value
                .as_str()
                .is_some_and(|name| name.is_empty() || name.parse::<HeaderName>().is_ok()),
            key if p5::is_key(key) => true,
            _ => false,
        };
        if !valid {
            fields.insert(key.clone(), "invalid".into());
        }
    }
    if !fields.is_empty() {
        return Err(ApiError::validation("请检查请求字段", fields));
    }

    Ok(ok_data(internal(
        p5::update(
            context.database(),
            updates,
            admin.node_access().clone(),
            events,
            move |settings| {
                let settings: IpSourceSettings =
                    serde_json::from_value(Value::Object(settings.clone()))?;
                let web = IpSource::new(settings.web_use_direct_ip, settings.web_real_ip_header)?;
                let agent =
                    IpSource::new(settings.agent_use_direct_ip, settings.agent_real_ip_header)?;
                Ok(move || {
                    ips.update_sources(web, agent);
                    if let Some(Extension(mcp)) = mcp {
                        mcp.set_enabled(settings.mcp_enabled);
                    }
                })
            },
        )
        .await,
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::http::{self, ClientIp};
    use axum::{
        body::{to_bytes, Body},
        extract::ConnectInfo,
        http::{Request, StatusCode},
    };
    use pikalot_core::{
        account::{login, CreatedSession},
        storage::{initialize, migrations, Database, InitOptions},
    };
    use serde_json::json;
    use std::{net::SocketAddr, sync::Arc};
    use tower::ServiceExt;

    async fn resolved_ip(router: &Router, path: &str) -> String {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
                    .header("x-web-ip", "192.0.2.1")
                    .header("x-agent-ip", "192.0.2.2")
                    .header("x-new-web-ip", "192.0.2.3")
                    .header("x-new-agent-ip", "192.0.2.4")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 128).await.unwrap();
        String::from_utf8(body.to_vec()).unwrap()
    }

    async fn request(
        router: &Router,
        method: &str,
        body: Value,
        session: Option<&CreatedSession>,
        csrf: bool,
    ) -> (StatusCode, Value) {
        request_from(
            router,
            method,
            body,
            session,
            csrf,
            "127.0.0.1:5000".parse::<SocketAddr>().unwrap(),
        )
        .await
    }

    async fn request_from(
        router: &Router,
        method: &str,
        body: Value,
        session: Option<&CreatedSession>,
        csrf: bool,
        peer_addr: SocketAddr,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri("/api/v1/settings")
            .extension(ConnectInfo(peer_addr))
            .header("content-type", "application/json");
        if let Some(session) = session {
            request = request.header("cookie", format!("pikalot_session={}", session.token));
            if csrf {
                request = request.header("x-csrf-token", &session.session.csrf_token);
            }
        } else {
            request = request.header(
                "authorization",
                "Bearer pkl_12345678901234567890123456789012",
            );
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn monitoring_settings_response_and_atomic_updates_require_admin_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:8008",
                agent_tls: false,
                site_name: "测试站点",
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
        let context = AuthContext::with_clock(db.clone(), Arc::new(|| 1_000_000));
        let admin = login(&db, "admin", "test-password", "127.0.0.1", 1_000_000)
            .await
            .unwrap();
        assert!(
            login(&db, "member", "test-password", "127.0.0.1", 1_000_000)
                .await
                .is_err()
        );
        let ips = ClientIps::new(
            vec!["127.0.0.1/32".parse().unwrap()],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        let probe_ip = |Extension(ip): Extension<ClientIp>| async move { ip.0.to_string() };
        let events = MonitoringEvents::default();
        let mut changes = events.subscribe();
        let router = http::finish(
            mount(http::routes())
                .route("/api/v1/ip", get(probe_ip))
                .route("/agent/v1/ip", get(probe_ip)),
            ips,
        )
        .layer(Extension(context))
        .layer(Extension(events));
        let defaults = json!({
            "site_name": "测试站点",
            "custom_code": "",
            "dashboard_custom_code": "",
            "hide_footer": false,
            "oauth2_callback_host": "",
            "reserved_hosts": [],
            "default_packet_size": 1200,
            "default_probe_mode": "small",
            "default_probe_interval_secs": 30,
            "dispatch_timeout_secs": 60,
            "ddns_dns_servers": [],
            "web_real_ip_header": "",
            "web_use_direct_ip": true,
            "agent_real_ip_header": "",
            "agent_use_direct_ip": true,
            "ip_change_notify": {
                "enabled": false,
                "cover": "exclude",
                "server_ids": [],
                "notification_group_id": null,
                "show_full_ip": false
            },
            "mcp_enabled": false
        });
        let (status, response) = request(&router, "GET", Value::Null, Some(&admin), false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["data"], defaults);

        for (method, peer_addr) in [
            ("GET", "127.0.0.2:5000".parse::<SocketAddr>().unwrap()),
            ("PATCH", "127.0.0.3:5000".parse::<SocketAddr>().unwrap()),
        ] {
            assert_eq!(
                request_from(&router, method, json!({}), None, false, peer_addr)
                    .await
                    .0,
                StatusCode::UNAUTHORIZED
            );
        }
        let (status, response) = request(&router, "PATCH", json!({}), Some(&admin), false).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(response["error"]["code"], "CSRF_INVALID");

        for (field, value) in [
            ("hide_footer", json!("true")),
            ("default_packet_size", json!(39)),
            ("default_packet_size", json!(1401)),
            ("default_packet_size", json!(40.5)),
            ("default_probe_mode", json!("other")),
            ("default_probe_mode", json!("default")),
            ("default_probe_interval_secs", json!(0)),
            ("default_probe_interval_secs", json!(1.5)),
            ("panel_port", json!(9000)),
            ("agent_address", json!("example.com:9000")),
            ("agent_tls", json!(true)),
            ("dispatch_timeout_secs", json!(9)),
            ("dispatch_timeout_secs", json!(3601)),
            ("web_real_ip_header", json!("invalid header")),
        ] {
            let (status, response) = request(
                &router,
                "PATCH",
                json!({"site_name": "不应写入", (field): value}),
                Some(&admin),
                true,
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(response["error"]["fields"][field], "invalid");
        }
        assert_eq!(
            request(&router, "GET", Value::Null, Some(&admin), false)
                .await
                .1["data"],
            defaults
        );
        let (status, response) = request(
            &router,
            "PATCH",
            json!({"site_name": "新站点", "hide_footer": true, "dispatch_timeout_secs": 120, "default_packet_size": 1400, "default_probe_mode": "large", "default_probe_interval_secs": 2}),
            Some(&admin),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let mut expected = defaults;
        expected["site_name"] = json!("新站点");
        expected["hide_footer"] = json!(true);
        expected["dispatch_timeout_secs"] = json!(120);
        expected["default_packet_size"] = json!(1400);
        expected["default_probe_mode"] = json!("large");
        expected["default_probe_interval_secs"] = json!(2);
        assert_eq!(
            changes.try_recv().unwrap(),
            pikalot_core::monitoring::MonitoringEvent::Changed
        );
        assert!(changes.try_recv().is_err());
        assert_eq!(response["data"], expected);
        assert_eq!(
            request(&router, "GET", Value::Null, Some(&admin), false)
                .await
                .1["data"],
            expected
        );

        let web = "/api/v1/ip";
        let agent = "/agent/v1/ip";
        for path in [web, agent] {
            assert_eq!(resolved_ip(&router, path).await, "127.0.0.1");
        }
        for (patch, web_ip, agent_ip) in [
            (
                json!({
                    "web_real_ip_header": "x-web-ip",
                    "web_use_direct_ip": false,
                    "agent_real_ip_header": "x-agent-ip",
                    "agent_use_direct_ip": false
                }),
                "192.0.2.1",
                "192.0.2.2",
            ),
            (
                json!({
                    "web_real_ip_header": "x-new-web-ip",
                    "agent_real_ip_header": "x-new-agent-ip"
                }),
                "192.0.2.3",
                "192.0.2.4",
            ),
        ] {
            let (status, response) = request(&router, "PATCH", patch, Some(&admin), true).await;
            assert_eq!(status, StatusCode::OK);
            expected = response["data"].clone();
            assert_eq!(resolved_ip(&router, web).await, web_ip);
            assert_eq!(resolved_ip(&router, agent).await, agent_ip);
        }
        let (status, response) = request(
            &router,
            "PATCH",
            json!({
                "web_use_direct_ip": true,
                "agent_use_direct_ip": true,
                "agent_real_ip_header": "invalid header"
            }),
            Some(&admin),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response["error"]["fields"]["agent_real_ip_header"],
            "invalid"
        );
        assert_eq!(
            request(&router, "GET", Value::Null, Some(&admin), false)
                .await
                .1["data"],
            expected
        );
        assert_eq!(resolved_ip(&router, web).await, "192.0.2.3");
        assert_eq!(resolved_ip(&router, agent).await, "192.0.2.4");

        let (status, _) = request(
            &router,
            "PATCH",
            json!({"web_use_direct_ip": true, "agent_use_direct_ip": true}),
            Some(&admin),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        for path in [web, agent] {
            assert_eq!(resolved_ip(&router, path).await, "127.0.0.1");
        }
    }
}

#[cfg(test)]
mod p5_tests;
