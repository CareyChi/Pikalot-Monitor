use super::{
    account::AuthUser,
    http::{ok_data, ApiError, ErrorCode},
    snapshot::{HistoryLoadError, HistoryRange, SnapshotStore},
};
use axum::{
    extract::{Extension, Path, RawQuery},
    response::Response,
    routing::get,
    Router,
};
use pikalot_core::snapshot::{self, NodeNetAccess};
use std::collections::BTreeMap;

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/api/v1/live", get(auth_live))
        .route("/api/v1/meta", get(auth_meta))
        .route("/api/v1/nodes/{id}/net", get(auth_node_net))
}

/// API19 认证实时快照：`GET /api/v1/live`
async fn auth_live(
    auth: AuthUser,
    Extension(store): Extension<SnapshotStore>,
) -> Result<Response, ApiError> {
    let payload = store.build_auth_live(&auth).await.map_err(|error| {
        tracing::error!(%error, "生成认证实时快照失败");
        ApiError::new(ErrorCode::Internal, "主控内部错误")
    })?;
    Ok(ok_data(payload))
}

/// API20 认证元数据：`GET /api/v1/meta`
async fn auth_meta(
    auth: AuthUser,
    Extension(store): Extension<SnapshotStore>,
) -> Result<Response, ApiError> {
    let payload = store.build_auth_meta(&auth).await.map_err(|error| {
        tracing::error!(%error, "生成认证元数据失败");
        ApiError::new(ErrorCode::Internal, "主控内部错误")
    })?;
    Ok(ok_data(payload))
}

/// API21 节点网络历史：`GET /api/v1/nodes/<id>/net?range=1d|7d|30d`
async fn auth_node_net(
    auth: AuthUser,
    Extension(store): Extension<SnapshotStore>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let node_id = id
        .parse::<i64>()
        .ok()
        .filter(|&value| value > 0)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "节点不存在"))?;

    let access = snapshot::check_auth_node_access(
        store.database(),
        node_id,
        auth.user().id,
        auth.is_admin(),
    )
    .await
    .map_err(|error| {
        tracing::error!(node_id, %error, "检查节点访问权限失败");
        ApiError::new(ErrorCode::Internal, "主控内部错误")
    })?;

    if access == NodeNetAccess::NotFound {
        return Err(ApiError::new(ErrorCode::NotFound, "节点不存在"));
    }

    let range = parse_range(query.as_deref()).ok_or_else(|| {
        let mut fields = BTreeMap::new();
        fields.insert("range".into(), "invalid".into());
        ApiError::validation("范围参数无效", fields)
    })?;

    if access == NodeNetAccess::GuestVisible && range != HistoryRange::Day1 {
        return Err(ApiError::new(ErrorCode::Forbidden, "无权读取该时间范围"));
    }

    let include_hidden_services = access == NodeNetAccess::OwnerOrAdmin;
    let payload = store
        .get_auth_net(node_id, range, include_hidden_services)
        .await
        .map_err(|error| match error {
            HistoryLoadError::NotFound => ApiError::new(ErrorCode::NotFound, "节点不存在"),
            HistoryLoadError::Internal => ApiError::new(ErrorCode::Internal, "主控内部错误"),
        })?;

    Ok(ok_data(payload.as_ref()))
}

fn parse_range(query: Option<&str>) -> Option<HistoryRange> {
    let Some(query) = query.filter(|q| !q.is_empty()) else {
        return Some(HistoryRange::Day1);
    };
    let mut found: Option<String> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if decode_query_component(key).as_deref() == Some("range") {
            if found.is_some() {
                return None;
            }
            found = Some(decode_query_component(value)?);
        }
    }
    match found.as_deref() {
        None | Some("1d") => Some(HistoryRange::Day1),
        Some("7d") => Some(HistoryRange::Day7),
        Some("30d") => Some(HistoryRange::Day30),
        Some(_) => None,
    }
}

fn decode_query_component(value: &str) -> Option<String> {
    let mut input = value.bytes();
    let mut decoded = Vec::with_capacity(value.len());
    while let Some(byte) = input.next() {
        match byte {
            b'%' => {
                let high = (input.next()? as char).to_digit(16)?;
                let low = (input.next()? as char).to_digit(16)?;
                decoded.push((high * 16 + low) as u8);
            }
            b'+' => decoded.push(b' '),
            _ => decoded.push(byte),
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{
        account::{AuthContext, Clock, SESSION_COOKIE_NAME},
        agent::{AgentConfig, AgentHub},
        http::{self, ClientIps, IpSource},
        snapshot::SnapshotStore,
    };
    use axum::{
        body::{to_bytes, Body},
        extract::ConnectInfo,
        http::{header, Request, StatusCode},
    };
    use pikalot_core::{
        account::{self, CreatedSession},
        node::{NodeMetrics, StoredHostInfo},
        storage::{initialize, migrations, Database, InitOptions, MAIN_DB_FILENAME},
    };
    use serde_json::Value;
    use std::{
        net::SocketAddr,
        sync::{
            atomic::{AtomicI64, Ordering},
            Arc,
        },
    };
    use tower::ServiceExt;

    struct AuthTestEnv {
        _dir: tempfile::TempDir,
        db: Arc<Database>,
        app: Router,
        admin: CreatedSession,
        member: CreatedSession,
    }

    async fn setup_auth_env() -> AuthTestEnv {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MAIN_DB_FILENAME);
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:443",
                agent_tls: false,
                site_name: "认证测试站",
                admin_user: "admin",
                password: Some("adminpass"),
            },
        )
        .unwrap();
        let db = Arc::new(Database::open(path).unwrap());
        let now = 1_795_820_000_000_i64;
        let clock_val = Arc::new(AtomicI64::new(now));
        let clock: Clock = {
            let clock_val = Arc::clone(&clock_val);
            Arc::new(move || clock_val.load(Ordering::SeqCst))
        };

        let member_hash = account::hash_password("memberpass").unwrap();
        let host_json = serde_json::to_string(&StoredHostInfo {
            platform: "debian".into(),
            platform_version: "12.8".into(),
            arch: "aarch64".into(),
            cpu_model: "ARM".into(),
            cpu_cores: 2,
            mem_total: 2_000_000_000,
            swap_total: 0,
            disk_total: 20_000_000_000,
            virtualization: None,
            boot_time: 1_795_000_000,
        })
        .unwrap();
        let metrics_json = serde_json::to_string(&NodeMetrics {
            cpu: 5.555,
            mem_used: 500_000_000,
            swap_used: 0,
            disk_used: 5_000_000_000,
            net_up_speed: 100.0,
            net_down_speed: 200.0,
            net_up_total: 10_000,
            net_down_total: 20_000,
            uptime: 1000,
            boot_time: 1_795_000_000,
            load1: Some(0.1),
            load5: None,
            load15: None,
            tcp_count: None,
            udp_count: None,
            process_count: None,
            temperature: Some(42.345),
        })
        .unwrap();
        let protocol_version = AgentConfig::default().master_protocol_version as i64;
        db.write(move |tx| {
            tx.execute(
                "UPDATE settings SET value = '\"<!-- dash -->\"' WHERE key = 'dashboard_custom_code'",
                [],
            )?;
            tx.execute(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (2, 'member', ?1, 'member', 'member-secret-123456789012345678')",
                [member_hash],
            )?;
            tx.execute(
                "INSERT INTO nodes (
                    id, uuid, owner_id, name, weight, hidden_for_guest,
                    host_info, agent_version, protocol_version, last_seen_at, last_metrics
                 ) VALUES
                 (1, '00000000-0000-4000-8000-000000000001', 1, 'admin-public', 10, 0, ?1, '1.0.1', ?3, ?4, ?2),
                 (2, '00000000-0000-4000-8000-000000000002', 1, 'admin-hidden', 20, 1, NULL, '1.0.2', ?3, ?4, ?2),
                 (3, '00000000-0000-4000-8000-000000000003', 2, 'member-hidden', 5, 1, NULL, '1.0.3', ?3, ?4, ?2)",
                (host_json, metrics_json, protocol_version, now - 500),
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let admin = account::login(&db, "admin", "adminpass", "192.0.2.1", now)
            .await
            .unwrap();
        let member = account::login(&db, "member", "memberpass", "192.0.2.1", now)
            .await
            .unwrap();
        let hub = AgentHub::with_config(db.clone(), AgentConfig::default(), Arc::clone(&clock));
        hub.load_from_db().await.unwrap();
        let store = SnapshotStore::with_clock(db.clone(), hub, 3, Arc::clone(&clock));
        store.refresh_once().await.unwrap();

        let app = http::finish(
            mount(http::routes()).layer(Extension(store)),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(AuthContext::with_clock(db.clone(), clock)))
        .layer(Extension(ConnectInfo(
            "192.0.2.1:12345".parse::<SocketAddr>().unwrap(),
        )));

        AuthTestEnv {
            _dir: dir,
            db,
            app,
            admin,
            member,
        }
    }

    async fn get_auth(app: &Router, uri: &str, token: Option<&str>) -> Response {
        let mut builder = Request::builder().uri(uri);
        if let Some(token) = token {
            builder = builder.header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={token}"));
        }
        app.clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn api19_and_api20_respect_role_scope_headers_and_hash() {
        let env = setup_auth_env().await;

        // 未登录一律 401。
        for path in ["/api/v1/live", "/api/v1/meta", "/api/v1/nodes/1/net"] {
            let resp = get_auth(&env.app, path, None).await;
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{path}");
            assert_eq!(resp.headers()[header::CACHE_CONTROL], "private, no-store");
        }

        // 管理员看到全部 3 个节点，含 theme.load_error = null、panel_version、dashboard_custom_code、版本字段。
        let admin_meta_resp = get_auth(&env.app, "/api/v1/meta", Some(&env.admin.token)).await;
        assert_eq!(admin_meta_resp.status(), StatusCode::OK);
        assert_eq!(
            admin_meta_resp.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let admin_meta: Value = serde_json::from_slice(
            &to_bytes(admin_meta_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        let admin_hash = admin_meta["data"]["hash"].as_str().unwrap().to_owned();
        assert_eq!(admin_hash.len(), 16);
        assert_eq!(admin_meta["data"]["panel_version"], crate::PANEL_VERSION);
        assert_eq!(
            admin_meta["data"]["site"]["dashboard_custom_code"],
            "<!-- dash -->"
        );
        assert!(admin_meta["data"]["theme"]
            .as_object()
            .unwrap()
            .contains_key("load_error"));
        assert_eq!(admin_meta["data"]["theme"]["load_error"], Value::Null);
        let admin_node_ids: Vec<i64> = admin_meta["data"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_i64().unwrap())
            .collect();
        assert_eq!(admin_node_ids, vec![2, 1, 3]);
        assert_eq!(admin_meta["data"]["nodes"][1]["agent_version"], "1.0.1");
        assert_eq!(admin_meta["data"]["nodes"][1]["platform_version"], "12.8");

        // API19 meta 等于 API20 hash。
        let admin_live: Value = serde_json::from_slice(
            &to_bytes(
                get_auth(&env.app, "/api/v1/live", Some(&env.admin.token))
                    .await
                    .into_body(),
                1024 * 1024,
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert_eq!(admin_live["data"]["meta"], admin_hash);
        assert_eq!(admin_live["data"]["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(admin_live["data"]["nodes"][1][3], 5.56);
        assert_eq!(admin_live["data"]["nodes"][1][18], 42.35);

        // 成员只看到游客可见节点 1 与本人节点 3，不含 theme.load_error。
        let member_meta: Value = serde_json::from_slice(
            &to_bytes(
                get_auth(&env.app, "/api/v1/meta", Some(&env.member.token))
                    .await
                    .into_body(),
                1024 * 1024,
            )
            .await
            .unwrap(),
        )
        .unwrap();
        let member_hash = member_meta["data"]["hash"].as_str().unwrap().to_owned();
        assert_ne!(member_hash, admin_hash);
        assert!(!member_meta["data"]["theme"]
            .as_object()
            .unwrap()
            .contains_key("load_error"));
        let member_node_ids: Vec<i64> = member_meta["data"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_i64().unwrap())
            .collect();
        assert_eq!(member_node_ids, vec![1, 3]);

        let member_live: Value = serde_json::from_slice(
            &to_bytes(
                get_auth(&env.app, "/api/v1/live", Some(&env.member.token))
                    .await
                    .into_body(),
                1024 * 1024,
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert_eq!(member_live["data"]["meta"], member_hash);

        // 修改 agent_version 后 API20 hash 随之变化。
        env.db
            .write(|tx| {
                tx.execute("UPDATE nodes SET agent_version = '2.0.0' WHERE id = 1", [])?;
                Ok(())
            })
            .await
            .unwrap();
        let admin_meta_after: Value = serde_json::from_slice(
            &to_bytes(
                get_auth(&env.app, "/api/v1/meta", Some(&env.admin.token))
                    .await
                    .into_body(),
                1024 * 1024,
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert_ne!(
            admin_meta_after["data"]["hash"].as_str().unwrap(),
            admin_hash
        );
    }

    #[tokio::test]
    async fn api21_enforces_visibility_range_and_permission_rules() {
        let env = setup_auth_env().await;

        // 管理员对隐藏节点可取默认 1d、7d、30d。
        for uri in [
            "/api/v1/nodes/2/net",
            "/api/v1/nodes/2/net?range=1d",
            "/api/v1/nodes/2/net?range=7d",
            "/api/v1/nodes/2/net?range=30d",
        ] {
            let resp = get_auth(&env.app, uri, Some(&env.admin.token)).await;
            assert_eq!(resp.status(), StatusCode::OK, "{uri}");
            let body: Value =
                serde_json::from_slice(&to_bytes(resp.into_body(), 1024).await.unwrap()).unwrap();
            assert_eq!(
                body["data"],
                serde_json::json!({
                    "v": 1,
                    "node_id": 2,
                    "services": [],
                    "series": []
                })
            );
        }

        // 成员对他人隐藏节点 2 返回 404。
        assert_eq!(
            get_auth(&env.app, "/api/v1/nodes/2/net", Some(&env.member.token))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        // 成员对他人游客可见节点 1 可取 1d，但 7d 与 30d 返回 403。
        assert_eq!(
            get_auth(&env.app, "/api/v1/nodes/1/net", Some(&env.member.token))
                .await
                .status(),
            StatusCode::OK
        );
        for range in ["7d", "30d"] {
            let resp = get_auth(
                &env.app,
                &format!("/api/v1/nodes/1/net?range={range}"),
                Some(&env.member.token),
            )
            .await;
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
            let body: Value =
                serde_json::from_slice(&to_bytes(resp.into_body(), 1024).await.unwrap()).unwrap();
            assert_eq!(body["error"]["code"], "FORBIDDEN");
        }
        // 成员对本人隐藏节点 3 可取 30d。
        assert_eq!(
            get_auth(
                &env.app,
                "/api/v1/nodes/3/net?range=30d",
                Some(&env.member.token)
            )
            .await
            .status(),
            StatusCode::OK
        );
        // 非法 range 返回 422。
        for bad in [
            "/api/v1/nodes/1/net?range=2d",
            "/api/v1/nodes/1/net?range=",
            "/api/v1/nodes/1/net?range=1d&range=7d",
        ] {
            let resp = get_auth(&env.app, bad, Some(&env.admin.token)).await;
            assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
            let body: Value =
                serde_json::from_slice(&to_bytes(resp.into_body(), 1024).await.unwrap()).unwrap();
            assert_eq!(body["error"]["code"], "VALIDATION_FAILED");
            assert_eq!(body["error"]["fields"]["range"], "invalid");
        }
    }
}
