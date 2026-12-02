use super::{
    http::{ApiError, ErrorCode},
    snapshot::{respond_encoded, HistoryLoadError, SnapshotStore},
};
use axum::{
    extract::{Extension, Path},
    http::{HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};

const META_CACHE_CONTROL: HeaderValue =
    HeaderValue::from_static("public, max-age=31536000, immutable");
const NET_1D_CACHE_CONTROL: HeaderValue = HeaderValue::from_static("public, max-age=60");

pub(super) fn mount(router: Router) -> Router {
    router
        .route("/data/v1/live.json", get(public_live))
        .route("/data/v1/meta/{file}", get(public_meta))
        .route("/data/v1/node/{id}/net-1d.json", get(public_net_1d))
}

fn public_not_found() -> Response {
    ApiError::new(ErrorCode::NotFound, "资源不存在").into_response()
}

fn valid_meta_hash(hash: &str) -> bool {
    hash.len() == 16
        && hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// API01 实时快照：`GET /data/v1/live.json`
async fn public_live(headers: HeaderMap, Extension(store): Extension<SnapshotStore>) -> Response {
    let snapshot = store.public_snapshot();
    respond_encoded(&headers, &snapshot.live, store.live_cache_control())
}

/// API02 公开元数据：`GET /data/v1/meta/<hash>.json`
async fn public_meta(
    headers: HeaderMap,
    Extension(store): Extension<SnapshotStore>,
    Path(file): Path<String>,
) -> Response {
    let Some(hash) = file.strip_suffix(".json").filter(|h| valid_meta_hash(h)) else {
        return public_not_found();
    };
    let snapshot = store.public_snapshot();
    let Some(meta) = snapshot.find_meta(hash) else {
        return public_not_found();
    };
    respond_encoded(&headers, meta, META_CACHE_CONTROL)
}

/// API03 公开 1 天网络历史：`GET /data/v1/node/<id>/net-1d.json`
async fn public_net_1d(
    headers: HeaderMap,
    Extension(store): Extension<SnapshotStore>,
    Path(id): Path<String>,
) -> Response {
    let Ok(node_id) = id.parse::<i64>() else {
        return public_not_found();
    };
    if node_id <= 0 {
        return public_not_found();
    }
    match store.get_public_net_1d(node_id).await {
        Ok(body) => respond_encoded(&headers, &body, NET_1D_CACHE_CONTROL),
        Err(HistoryLoadError::NotFound) => public_not_found(),
        Err(HistoryLoadError::Internal) => {
            ApiError::new(ErrorCode::Internal, "主控内部错误").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{
        account::{AuthContext, Clock, SESSION_COOKIE_NAME},
        agent::{AgentConfig, AgentHub},
        http::{self, ClientIps, IpSource},
        snapshot::LIVE_COLUMNS,
    };
    use axum::{
        body::{to_bytes, Body},
        extract::ConnectInfo,
        http::{header, Request, StatusCode},
    };
    use flate2::read::GzDecoder;
    use pikalot_core::{
        account,
        node::{NodeMetrics, StoredHostInfo},
        storage::{initialize, Database, InitOptions, MAIN_DB_FILENAME},
    };
    use serde_json::Value;
    use std::{
        io::Read,
        net::SocketAddr,
        sync::{
            atomic::{AtomicI64, Ordering},
            Arc,
        },
    };
    use tower::ServiceExt;

    struct TestEnv {
        _dir: tempfile::TempDir,
        db: Arc<Database>,
        hub: AgentHub,
        store: SnapshotStore,
        clock: Arc<AtomicI64>,
        app: Router,
        admin_token: String,
    }

    async fn setup_env(poll_interval_secs: u64) -> TestEnv {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MAIN_DB_FILENAME);
        initialize(
            &path,
            &crate::service::extensions::migration_groups(),
            InitOptions {
                panel_port: 8008,
                agent_address: "agent-secret-endpoint.example.com:9443",
                agent_tls: true,
                site_name: "公开测试站",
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

        let host_json = serde_json::to_string(&StoredHostInfo {
            platform: "ubuntu".into(),
            platform_version: "24.04.9-SECRET-PLATVER".into(),
            arch: "x86_64".into(),
            cpu_model: "Example Xeon".into(),
            cpu_cores: 8,
            mem_total: 8_000_000_000,
            swap_total: 2_000_000_000,
            disk_total: 100_000_000_000,
            virtualization: Some("kvm".into()),
            boot_time: 1_795_000_000,
        })
        .unwrap();
        let metrics_json = serde_json::to_string(&NodeMetrics {
            cpu: 12.3456,
            mem_used: 1_893_000_000,
            swap_used: 110_000_000,
            disk_used: 47_400_000_000,
            net_up_speed: 995.678,
            net_down_speed: 37.912,
            net_up_total: 418_600_000_000,
            net_down_total: 504_300_000_000,
            uptime: 5_470_000,
            boot_time: 1_795_000_000,
            load1: Some(0.126),
            load5: Some(0.084),
            load15: Some(0.055),
            tcp_count: Some(45),
            udp_count: Some(6),
            process_count: Some(131),
            temperature: None,
        })
        .unwrap();

        let protocol_version = AgentConfig::default().master_protocol_version as i64;
        db.write(move |tx| {
            tx.execute(
                "UPDATE settings SET value = '\"<script>DASHBOARD_ONLY_SECRET</script>\"' WHERE key = 'dashboard_custom_code'",
                [],
            )?;
            tx.execute(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (2, 'member', 'unused', 'member', 'MEMBER_SECRET_TOKEN_123456789012')",
                [],
            )?;
            tx.execute(
                "INSERT INTO nodes (
                    id, uuid, owner_id, name, weight, hidden_for_guest,
                    private_note, public_note, region_manual, host_info,
                    ipv4, ipv6, agent_version, protocol_version, connected_address,
                    last_seen_at, last_metrics
                 ) VALUES
                 (1, '00000000-0000-4000-8000-000000000001', 1, 'public-one', 10, 0,
                  'PRIVATE_NOTE_LEAK_CHECK', 'public-note-1', 'SG', ?1,
                  '192.0.2.11', '2001:db8::11', '9.9.9-AGENT-VER', ?3, 'connected-addr.example.com:8008',
                  ?4, ?2),
                 (2, '00000000-0000-4000-8000-000000000002', 1, 'HIDDEN_NODE_SECRET_NAME', 20, 1,
                  'HIDDEN_PRIVATE_NOTE', 'hidden-public-note', NULL, NULL,
                  '192.0.2.22', NULL, '9.9.8-HIDDEN-AGENT', ?3, 'hidden-conn.example.com:8008',
                  ?4, ?2),
                 (3, '00000000-0000-4000-8000-000000000003', 2, 'public-no-host', 5, 0,
                  'PRIV_3', '', NULL, NULL,
                  '192.0.2.33', NULL, '9.9.7-AGENT', ?3, NULL,
                  NULL, NULL)",
                (host_json, metrics_json, protocol_version, now - 1_000),
            )?;
            tx.execute(
                "INSERT INTO node_geo (node_id, region, ip, checked_at)
                 VALUES (1, 'JP', '192.0.2.11', 1000),
                        (3, 'US', '192.0.2.33', 1000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO endpoint_migration (id, seq, panel_port, agent_address, agent_tls, started_at)
                 VALUES (1, 7, 19443, 'migration-target-secret.example.com:19443', 1, 2000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO endpoint_migration_nodes (node_id, seq, done, dispatched_at, detail)
                 VALUES (1, 7, 0, 2000, 'MIGRATION_CONNECT_ERROR_SECRET_DETAIL')",
                [],
            )?;
            tx.execute(
                "INSERT INTO endpoint_old_ports (port, opened_at)
                 VALUES (18008, 2000)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let admin_session = account::login(&db, "admin", "adminpass", "192.0.2.1", now)
            .await
            .unwrap();
        let hub = AgentHub::with_config(db.clone(), AgentConfig::default(), Arc::clone(&clock));
        hub.load_from_db().await.unwrap();
        let store = SnapshotStore::with_clock(
            db.clone(),
            hub.clone(),
            poll_interval_secs,
            Arc::clone(&clock),
        );
        hub.register_history_evictor(store.history_evictor());
        store.refresh_once().await.unwrap();

        let app = http::finish(
            mount(http::routes()).layer(Extension(store.clone())),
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

        TestEnv {
            _dir: dir,
            db,
            hub,
            store,
            clock: clock_val,
            app,
            admin_token: admin_session.token,
        }
    }

    async fn get_resp(app: &Router, uri: &str, headers: &[(&str, &str)]) -> Response {
        let mut builder = Request::builder().uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        app.clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn public_endpoints_serve_precompressed_bytes_without_db_or_serialization() {
        let env = setup_env(3).await;
        let gen_before = env.store.generation_count();

        // 在未进入下一生成周期前修改数据库，公开请求应仍返回现成内存字节，不查库不序列化。
        env.db
            .write(|tx| {
                tx.execute("UPDATE nodes SET name = 'changed-in-db' WHERE id = 1", [])?;
                Ok(())
            })
            .await
            .unwrap();

        let resp = get_resp(&env.app, "/data/v1/live.json", &[]).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()[header::CACHE_CONTROL],
            "public, max-age=0, s-maxage=3"
        );
        assert_eq!(resp.headers()[header::VARY], "Accept-Encoding");
        assert!(resp.headers().get(header::SET_COOKIE).is_none());
        let etag = resp.headers()[header::ETAG].to_str().unwrap().to_owned();
        let plain_bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let expected_etag = http::public_etag(&plain_bytes);
        assert_eq!(etag, expected_etag.to_str().unwrap());

        // If-None-Match 命中返回 304。
        let resp_304 = get_resp(&env.app, "/data/v1/live.json", &[("if-none-match", &etag)]).await;
        assert_eq!(resp_304.status(), StatusCode::NOT_MODIFIED);
        assert!(to_bytes(resp_304.into_body(), 1024)
            .await
            .unwrap()
            .is_empty());

        // Accept-Encoding: br 与 gzip 协商并解压校验与明文完全一致。
        let resp_br = get_resp(
            &env.app,
            "/data/v1/live.json",
            &[("accept-encoding", "br, gzip")],
        )
        .await;
        assert_eq!(resp_br.status(), StatusCode::OK);
        assert_eq!(resp_br.headers()[header::CONTENT_ENCODING], "br");
        let br_bytes = to_bytes(resp_br.into_body(), 1024 * 1024).await.unwrap();
        let mut decoded_br = Vec::new();
        brotli::Decompressor::new(br_bytes.as_ref(), 4096)
            .read_to_end(&mut decoded_br)
            .unwrap();
        assert_eq!(decoded_br, plain_bytes.as_ref());

        let resp_gz = get_resp(
            &env.app,
            "/data/v1/live.json",
            &[("accept-encoding", "gzip;q=0.9, br;q=0.1")],
        )
        .await;
        assert_eq!(resp_gz.status(), StatusCode::OK);
        assert_eq!(resp_gz.headers()[header::CONTENT_ENCODING], "gzip");
        let gz_bytes = to_bytes(resp_gz.into_body(), 1024 * 1024).await.unwrap();
        let mut decoded_gz = Vec::new();
        GzDecoder::new(gz_bytes.as_ref())
            .read_to_end(&mut decoded_gz)
            .unwrap();
        assert_eq!(decoded_gz, plain_bytes.as_ref());

        // 全部请求期间未触发重新生成或序列化。
        assert_eq!(env.store.generation_count(), gen_before);

        // 校验 live 字段与精度、离线恢复值、缺主机信息节点表现。
        let live: Value = serde_json::from_slice(&plain_bytes).unwrap();
        assert_eq!(live["v"], 1);
        assert_eq!(live["online"], 0);
        let nodes = live["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 2);
        // 节点 1（权重 10）：有恢复的指标与两位小数。
        assert_eq!(nodes[0][0], 1);
        assert_eq!(nodes[0][1], 1);
        assert_eq!(nodes[0][3], 12.35);
        assert_eq!(nodes[0][7], 995.68);
        assert_eq!(nodes[0][8], 37.91);
        assert_eq!(nodes[0][12], 0.13);
        assert_eq!(nodes[0][13], 0.08);
        assert_eq!(nodes[0][14], 0.06);
        assert_eq!(nodes[0][18], Value::Null);
        // 节点 3（权重 5）：无指标记录时必需数值列为 0，可空列为 null。
        assert_eq!(nodes[1][0], 3);
        assert_eq!(nodes[1][1], 0);
        assert_eq!(nodes[1][3], 0.0);
        assert_eq!(nodes[1][12], Value::Null);

        // 读取对应 meta：仍是修改前的名称 "public-one"。
        let meta_hash = live["meta"].as_str().unwrap();
        let meta_resp = get_resp(&env.app, &format!("/data/v1/meta/{meta_hash}.json"), &[]).await;
        assert_eq!(meta_resp.status(), StatusCode::OK);
        assert_eq!(
            meta_resp.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        let meta_bytes = to_bytes(meta_resp.into_body(), 1024 * 1024).await.unwrap();
        let meta: Value = serde_json::from_slice(&meta_bytes).unwrap();
        assert_eq!(meta["v"], 1);
        assert_eq!(meta["poll_interval_secs"], 3);
        assert_eq!(meta["columns"], serde_json::json!(LIVE_COLUMNS));
        assert_eq!(meta["site"]["resource_history"], false);
        assert_eq!(
            meta["extensions"],
            serde_json::json!(["traffic", "netcard"])
        );
        assert_eq!(meta["theme"]["id"], "default");
        assert_eq!(meta["theme"]["assets_base"], Value::Null);
        assert_eq!(meta["nodes"][0]["name"], "public-one");
        assert_eq!(meta["nodes"][0]["region"], "SG");
        assert_eq!(meta["nodes"][0]["platform"], "ubuntu");
        assert_eq!(meta["nodes"][1]["region"], "US");
        assert_eq!(meta["nodes"][1]["platform"], Value::Null);
        assert_eq!(meta["nodes"][1]["cpu_cores"], Value::Null);
    }

    #[tokio::test]
    async fn seq_monotonic_and_meta_keeps_last_5_versions_and_hides_node_next_cycle() {
        let env = setup_env(3).await;
        let first_live: Value = serde_json::from_slice(
            &to_bytes(
                get_resp(&env.app, "/data/v1/live.json", &[])
                    .await
                    .into_body(),
                1024 * 1024,
            )
            .await
            .unwrap(),
        )
        .unwrap();
        let first_seq = first_live["seq"].as_i64().unwrap();
        let first_meta_hash = first_live["meta"].as_str().unwrap().to_owned();

        // 时钟回拨时 seq 依然严格递增，且 meta 内容不变不出新哈希。
        env.clock.fetch_sub(5_000, Ordering::SeqCst);
        env.store.refresh_once().await.unwrap();
        let second_live: Value = serde_json::from_slice(
            &to_bytes(
                get_resp(&env.app, "/data/v1/live.json", &[])
                    .await
                    .into_body(),
                1024 * 1024,
            )
            .await
            .unwrap(),
        )
        .unwrap();
        assert_eq!(second_live["seq"].as_i64().unwrap(), first_seq + 1);
        assert_eq!(second_live["meta"].as_str().unwrap(), first_meta_hash);

        // 连续修改 5 次站点名，产生 5 个新 meta 版本（连同首版共 6 版），首版应被淘汰返回 404。
        let mut hashes = vec![first_meta_hash.clone()];
        for i in 1..=5 {
            env.db
                .write(move |tx| {
                    tx.execute(
                        "UPDATE settings SET value = ?1 WHERE key = 'site_name'",
                        [format!("\"站点-{i}\"")],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
            env.store.refresh_once().await.unwrap();
            let live: Value = serde_json::from_slice(
                &to_bytes(
                    get_resp(&env.app, "/data/v1/live.json", &[])
                        .await
                        .into_body(),
                    1024 * 1024,
                )
                .await
                .unwrap(),
            )
            .unwrap();
            hashes.push(live["meta"].as_str().unwrap().to_owned());
        }
        assert_eq!(
            get_resp(&env.app, &format!("/data/v1/meta/{}.json", hashes[0]), &[])
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        for kept in &hashes[1..=5] {
            assert_eq!(
                get_resp(&env.app, &format!("/data/v1/meta/{kept}.json"), &[])
                    .await
                    .status(),
                StatusCode::OK
            );
        }

        // 将节点 1 改为对游客隐藏，下一周期后从公开数据消失。
        env.db
            .write(|tx| {
                tx.execute("UPDATE nodes SET hidden_for_guest = 1 WHERE id = 1", [])?;
                Ok(())
            })
            .await
            .unwrap();
        env.store.refresh_once().await.unwrap();
        let live: Value = serde_json::from_slice(
            &to_bytes(
                get_resp(&env.app, "/data/v1/live.json", &[])
                    .await
                    .into_body(),
                1024 * 1024,
            )
            .await
            .unwrap(),
        )
        .unwrap();
        let ids: Vec<i64> = live["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[0].as_i64().unwrap())
            .collect();
        assert_eq!(ids, vec![3]);
    }

    #[tokio::test]
    async fn public_data_never_leaks_private_fields_or_varies_by_auth() {
        let env = setup_env(3).await;
        let admin_cookie = format!("{SESSION_COOKIE_NAME}={}", env.admin_token);
        let auth_headers = [
            ("cookie", admin_cookie.as_str()),
            (
                "authorization",
                "Bearer pkl_fake_token_12345678901234567890123456789012",
            ),
        ];

        // 1. live.json 与带认证头响应完全一致且无 Set-Cookie。
        let guest_live_resp = get_resp(&env.app, "/data/v1/live.json", &[]).await;
        let auth_live_resp = get_resp(&env.app, "/data/v1/live.json", &auth_headers).await;
        assert!(guest_live_resp.headers().get(header::SET_COOKIE).is_none());
        assert!(auth_live_resp.headers().get(header::SET_COOKIE).is_none());
        let guest_live = to_bytes(guest_live_resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let auth_live = to_bytes(auth_live_resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(guest_live, auth_live);

        let live_json: Value = serde_json::from_slice(&guest_live).unwrap();
        let meta_hash = live_json["meta"].as_str().unwrap();
        let meta_path = format!("/data/v1/meta/{meta_hash}.json");
        let guest_meta = to_bytes(
            get_resp(&env.app, &meta_path, &[]).await.into_body(),
            1024 * 1024,
        )
        .await
        .unwrap();
        let auth_meta = to_bytes(
            get_resp(&env.app, &meta_path, &auth_headers)
                .await
                .into_body(),
            1024 * 1024,
        )
        .await
        .unwrap();
        assert_eq!(guest_meta, auth_meta);

        let guest_net = to_bytes(
            get_resp(&env.app, "/data/v1/node/1/net-1d.json", &[])
                .await
                .into_body(),
            1024 * 1024,
        )
        .await
        .unwrap();
        let auth_net = to_bytes(
            get_resp(&env.app, "/data/v1/node/1/net-1d.json", &auth_headers)
                .await
                .into_body(),
            1024 * 1024,
        )
        .await
        .unwrap();
        assert_eq!(guest_net, auth_net);

        // 2. data-delivery.md §2.6 泄露清单检查。
        let combined = format!(
            "{}\n{}\n{}",
            String::from_utf8_lossy(&guest_live),
            String::from_utf8_lossy(&guest_meta),
            String::from_utf8_lossy(&guest_net),
        );
        for forbidden in [
            "HIDDEN_NODE_SECRET_NAME",
            "HIDDEN_PRIVATE_NOTE",
            "PRIVATE_NOTE_LEAK_CHECK",
            "192.0.2.11",
            "192.0.2.22",
            "2001:db8::11",
            "MEMBER_SECRET_TOKEN_123456789012",
            env.admin_token.as_str(),
            "9.9.9-AGENT-VER",
            "9.9.8-HIDDEN-AGENT",
            "24.04.9-SECRET-PLATVER",
            "panel_version",
            "load_error",
            "connected-addr.example.com",
            "agent-secret-endpoint.example.com",
            "DASHBOARD_ONLY_SECRET",
            "00000000-0000-4000-8000-000000000001",
            "00000000-0000-4000-8000-000000000002",
            "migration-target-secret.example.com",
            "MIGRATION_CONNECT_ERROR_SECRET_DETAIL",
            "old_ports",
            "18008",
            "19443",
        ] {
            assert!(
                !combined.contains(forbidden),
                "公开响应中泄露了敏感信息: {forbidden}"
            );
        }
    }

    #[tokio::test]
    async fn api03_consistent_404_and_cache_bounds_and_eviction() {
        let env = setup_env(3).await;

        // 不存在节点与对游客隐藏节点返回完全相同的 404，且不建立缓存条目。
        let missing = get_resp(&env.app, "/data/v1/node/999/net-1d.json", &[]).await;
        let hidden = get_resp(&env.app, "/data/v1/node/2/net-1d.json", &[]).await;
        let invalid = get_resp(&env.app, "/data/v1/node/abc/net-1d.json", &[]).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
        assert_eq!(invalid.status(), StatusCode::NOT_FOUND);
        let missing_body = to_bytes(missing.into_body(), 1024).await.unwrap();
        let hidden_body = to_bytes(hidden.into_body(), 1024).await.unwrap();
        let invalid_body = to_bytes(invalid.into_body(), 1024).await.unwrap();
        assert_eq!(missing_body, hidden_body);
        assert_eq!(missing_body, invalid_body);
        assert_eq!(env.store.public_net_cache_len(), 0);

        let now = env.clock.load(Ordering::SeqCst);
        let start = now - 86_400_000;
        let first_bucket = start.div_euclid(30_000) * 30_000;
        let next_bucket = first_bucket + 30_000;
        env.db.write(move |tx| {
            tx.execute_batch(
                "INSERT INTO services (id, owner_id, name, target, hidden_for_guest, created_at, updated_at)
                 VALUES (1, 1, '公开', 'https://private-target.example.com', 0, 0, 0),
                        (2, 1, '隐藏服务', 'https://example.com', 1, 0, 0),
                        (3, 1, '无数据', 'https://example.com', 0, 0, 0);",
            )?;
            tx.execute(
                "INSERT INTO probe_records (node_id, ts, service_id, latency_ms) VALUES
                    (1, ?1, 1, 1.009), (1, ?3 - 1, 1, 0), (1, ?3, 1, 12.345),
                    (1, ?2 - 1, 1, 0),
                    (1, ?1 - 1, 1, 99), (1, ?2, 1, 99), (1, ?2 + 1, 1, 99),
                    (1, ?1, 2, 777), (1, ?1, 999, 888), (3, ?1, 3, 33)",
                (start, now, next_bucket),
            )?;
            Ok(())
        }).await.unwrap();

        // 只返回允许的字段，并对游客和携带凭据的请求返回同一内容。
        let ok = get_resp(&env.app, "/data/v1/node/1/net-1d.json", &[]).await;
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()[header::CACHE_CONTROL], "public, max-age=60");
        assert!(!ok.headers().contains_key(header::SET_COOKIE));
        let ok_body = to_bytes(ok.into_body(), 1024).await.unwrap();
        let cookie = format!("{SESSION_COOKIE_NAME}={}", env.admin_token);
        let credentialed = get_resp(
            &env.app,
            "/data/v1/node/1/net-1d.json",
            &[
                ("cookie", cookie.as_str()),
                ("authorization", "Bearer invalid"),
            ],
        )
        .await;
        assert_eq!(credentialed.status(), StatusCode::OK);
        assert!(!credentialed.headers().contains_key(header::SET_COOKIE));
        assert_eq!(
            ok_body,
            to_bytes(credentialed.into_body(), 1024).await.unwrap()
        );
        let parsed: Value = serde_json::from_slice(&ok_body).unwrap();
        assert_eq!(
            parsed,
            serde_json::json!({
                "v": 1,
                "node_id": 1,
                "services": [{"id": 1, "name": "公开"}],
                "series": [{
                    "service_id": 1,
                    "t": [first_bucket, next_bucket, now - 20_000],
                    "d": [0.5, 12.35, 0.0]
                }]
            })
        );
        assert_eq!(env.store.public_net_cache_len(), 1);

        // 删除节点后历史缓存立即回收，再次请求返回 404 且不建条目。
        assert!(env.hub.delete_nodes(vec![1], None).await.unwrap());
        assert_eq!(env.store.public_net_cache_len(), 0);
        let after_del = get_resp(&env.app, "/data/v1/node/1/net-1d.json", &[]).await;
        assert_eq!(after_del.status(), StatusCode::NOT_FOUND);
        assert_eq!(env.store.public_net_cache_len(), 0);
    }

    #[tokio::test]
    async fn evicts_old_meta_hashes_containing_hidden_or_deleted_node_while_keeping_others() {
        let env = setup_env(3).await;
        let current_meta_hash = |app: Router| async move {
            let live: Value = serde_json::from_slice(
                &to_bytes(
                    get_resp(&app, "/data/v1/live.json", &[]).await.into_body(),
                    1024 * 1024,
                )
                .await
                .unwrap(),
            )
            .unwrap();
            live["meta"].as_str().unwrap().to_owned()
        };

        // 基准：从未存在的哈希的 404 响应体。
        let nonexistent_resp = get_resp(&env.app, "/data/v1/meta/0000000000000000.json", &[]).await;
        assert_eq!(nonexistent_resp.status(), StatusCode::NOT_FOUND);
        let nonexistent_body = to_bytes(nonexistent_resp.into_body(), 1024).await.unwrap();

        // 初始两版公开 meta 都包含节点 1 与节点 3。
        let meta_with_1_v1 = current_meta_hash(env.app.clone()).await;
        env.db
            .write(|tx| {
                tx.execute(
                    "UPDATE settings SET value = '\"站点-改1\"' WHERE key = 'site_name'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        env.store.refresh_once().await.unwrap();
        let meta_with_1_v2 = current_meta_hash(env.app.clone()).await;
        assert_ne!(meta_with_1_v1, meta_with_1_v2);

        // 隐藏节点 1 后下一生成周期：包含节点 1 的两版旧 meta 全部淘汰并返回一致的 404。
        env.db
            .write(|tx| {
                tx.execute("UPDATE nodes SET hidden_for_guest = 1 WHERE id = 1", [])?;
                Ok(())
            })
            .await
            .unwrap();
        env.store.refresh_once().await.unwrap();
        for old_hash in [&meta_with_1_v1, &meta_with_1_v2] {
            let resp = get_resp(&env.app, &format!("/data/v1/meta/{old_hash}.json"), &[]).await;
            assert_eq!(resp.status(), StatusCode::NOT_FOUND);
            let body = to_bytes(resp.into_body(), 1024).await.unwrap();
            assert_eq!(body, nonexistent_body);
        }

        // 仅含节点 3 的两版 meta。
        let meta_only_3_v1 = current_meta_hash(env.app.clone()).await;
        env.db
            .write(|tx| {
                tx.execute(
                    "UPDATE settings SET value = '\"站点-改2\"' WHERE key = 'site_name'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        env.store.refresh_once().await.unwrap();
        let meta_only_3_v2 = current_meta_hash(env.app.clone()).await;

        // 把节点 2 设为公开，生成包含节点 2 与节点 3 的 meta。
        env.db
            .write(|tx| {
                tx.execute("UPDATE nodes SET hidden_for_guest = 0 WHERE id = 2", [])?;
                Ok(())
            })
            .await
            .unwrap();
        env.store.refresh_once().await.unwrap();
        let meta_with_2 = current_meta_hash(env.app.clone()).await;

        // 删除节点 2 并进入下一生成周期：含节点 2 的 meta 返回 404，不含节点 2 的旧版照常保留 200。
        assert!(env.hub.delete_nodes(vec![2], None).await.unwrap());
        env.store.refresh_once().await.unwrap();
        let evicted_resp =
            get_resp(&env.app, &format!("/data/v1/meta/{meta_with_2}.json"), &[]).await;
        assert_eq!(evicted_resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            to_bytes(evicted_resp.into_body(), 1024).await.unwrap(),
            nonexistent_body
        );
        for kept in [&meta_only_3_v1, &meta_only_3_v2] {
            assert_eq!(
                get_resp(&env.app, &format!("/data/v1/meta/{kept}.json"), &[])
                    .await
                    .status(),
                StatusCode::OK
            );
        }
    }

    #[tokio::test]
    async fn evicts_both_public_and_auth_history_caches_on_delete_and_snapshot_refresh() {
        use crate::service::snapshot::HistoryRange;

        let env = setup_env(3).await;
        // 填充节点 1 与节点 3 的公开和认证历史缓存。
        assert_eq!(
            get_resp(&env.app, "/data/v1/node/1/net-1d.json", &[])
                .await
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            get_resp(&env.app, "/data/v1/node/3/net-1d.json", &[])
                .await
                .status(),
            StatusCode::OK
        );
        env.store
            .get_auth_net(1, HistoryRange::Day1, true)
            .await
            .unwrap();
        env.store
            .get_auth_net(3, HistoryRange::Day1, true)
            .await
            .unwrap();
        assert_eq!(env.store.public_net_cache_len(), 2);
        assert_eq!(env.store.auth_net_cache_len(), 2);

        // 路径 1：删除节点 1（写库提交后驱逐），两个缓存均立即驱逐节点 1，保留节点 3。
        assert!(env.hub.delete_nodes(vec![1], None).await.unwrap());
        assert_eq!(env.store.public_net_cache_len(), 1);
        assert_eq!(env.store.auth_net_cache_len(), 1);

        // 路径 2：直接改库隐藏节点 3 后，周期快照移除节点 3 时同步驱逐公开与认证两个缓存。
        env.db
            .write(|tx| {
                tx.execute("UPDATE nodes SET hidden_for_guest = 1 WHERE id = 3", [])?;
                Ok(())
            })
            .await
            .unwrap();
        env.store.refresh_once().await.unwrap();
        assert_eq!(env.store.public_net_cache_len(), 0);
        assert_eq!(env.store.auth_net_cache_len(), 0);
    }
}
