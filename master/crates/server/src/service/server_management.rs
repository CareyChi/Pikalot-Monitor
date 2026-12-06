use super::{
    account::{ApiAuth, AuthContext, AuthUser, TokenAccess},
    agent::AgentHub,
    geo::{GeoService, RefreshError},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    snapshot::SnapshotStore,
};
use axum::{
    extract::{Extension, Path, RawQuery},
    response::Response,
    routing::{get, patch, post},
    Router,
};
use pikalot_core::{
    geo,
    node::valid_agent_address,
    node_management::{self, ManagementNode, NodePatch},
    settings::{self, AgentInstallSettings},
    storage::Result as CoreResult,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/servers",
            get(list).layer(Extension(TokenAccess(&["pikalot:inventory:read"]))),
        )
        .route(
            "/api/v1/servers/{id}",
            patch(update).layer(Extension(TokenAccess(&["pikalot:server:write"]))),
        )
        .route(
            "/api/v1/servers/{id}/geo/refresh",
            post(refresh_geo).layer(Extension(TokenAccess(&["pikalot:server:write"]))),
        )
        .route("/api/v1/install-command", get(install_command))
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "节点不存在")
}

fn internal<T>(result: CoreResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        tracing::error!(%error, "节点管理存储操作失败");
        ApiError::new(ErrorCode::Internal, "节点管理存储操作失败")
    })
}

fn node_id(id: &str) -> Result<i64, ApiError> {
    id.parse().ok().filter(|&id| id > 0).ok_or_else(not_found)
}

pub(super) fn fill_live_fields(hub: &AgentHub, node: &mut ManagementNode, now: i64) {
    node.online = hub
        .node_state(node.id)
        .is_some_and(|state| state.is_online(now));
    node.report = hub.node_report(node.id).unwrap_or_default();
}

async fn list(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
) -> Result<Response, ApiError> {
    let mut nodes = internal(node_management::list(context.database(), None).await)?;
    nodes.retain(|node| auth.node_access().allows(node.id));
    let now = hub.now_ms();
    for node in &mut nodes {
        fill_live_fields(&hub, node, now);
    }
    Ok(ok_data(nodes))
}

async fn update(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(hub): Extension<AgentHub>,
    Extension(snapshot): Extension<SnapshotStore>,
    Path(id): Path<String>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let id = node_id(&id)?;
    auth.require_nodes(&[id])?;
    let database = context.database();
    let (patch, master_address) = match parse_patch(value) {
        Ok(patch) => patch,
        Err(error) => {
            if !internal(node_management::is_accessible(database, id, None).await)? {
                return Err(not_found());
            }
            return Err(error);
        }
    };
    if let Some(address) = master_address {
        if !internal(node_management::is_accessible(database, id, None).await)? {
            return Err(not_found());
        }
        hub.switch_node_endpoint(id, address).await?;
    }
    let update_hub = hub.clone();
    let policy_changed = patch.update_channel.is_some() || patch.auto_update_mode.is_some();
    let mut node = internal(
        node_management::update_with_completion(database, id, None, patch, move || {
            snapshot.evict_node_history(id);
            update_hub.node_monitoring_changed(id);
            if policy_changed {
                update_hub.notify_node_update_policy(id);
            }
        })
        .await,
    )?
    .ok_or_else(not_found)?;
    fill_live_fields(&hub, &mut node, hub.now_ms());
    Ok(ok_data(node))
}

type Fields = BTreeMap<String, String>;

fn object(value: Value) -> Result<Map<String, Value>, ApiError> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    }
}

fn field<T: DeserializeOwned>(
    body: &mut Map<String, Value>,
    name: &str,
    fields: &mut Fields,
) -> Option<T> {
    let value = body.remove(name)?;
    match serde_json::from_value(value) {
        Ok(value) => Some(value),
        Err(_) => {
            fields.insert(name.to_owned(), "invalid".into());
            None
        }
    }
}

fn validate(fields: Fields) -> Result<(), ApiError> {
    if fields.is_empty() {
        Ok(())
    } else {
        Err(ApiError::validation("请检查请求字段", fields))
    }
}

fn parse_patch(value: Value) -> Result<(NodePatch, Option<String>), ApiError> {
    let mut body = object(value)?;
    let mut fields = Fields::new();
    let master_address: Option<String> = field(&mut body, "master_address", &mut fields);
    if master_address
        .as_deref()
        .is_some_and(|address| !valid_agent_address(address))
    {
        fields.insert("master_address".into(), "invalid".into());
    }
    let patch = NodePatch {
        name: field(&mut body, "name", &mut fields),
        update_channel: field(&mut body, "update_channel", &mut fields),
        auto_update_mode: field(&mut body, "auto_update_mode", &mut fields),
        weight: field(&mut body, "weight", &mut fields),
        region_manual: field(&mut body, "region_manual", &mut fields),
        hidden_for_guest: field(&mut body, "hidden_for_guest", &mut fields),
        private_note: field(&mut body, "private_note", &mut fields),
        public_note: field(&mut body, "public_note", &mut fields),
    };
    if patch
        .update_channel
        .as_deref()
        .is_some_and(|value| !settings::update_channels::valid_selection(value))
    {
        fields.insert("update_channel".into(), "invalid".into());
    }
    if patch
        .auto_update_mode
        .as_deref()
        .is_some_and(|value| !settings::update_channels::valid_auto_update_mode(value))
    {
        fields.insert("auto_update_mode".into(), "invalid".into());
    }
    if patch
        .name
        .as_ref()
        .is_some_and(|name| name.trim().is_empty())
    {
        fields.insert("name".into(), "required".into());
    }
    if patch
        .region_manual
        .as_ref()
        .and_then(Option::as_deref)
        .is_some_and(|code| !geo::valid_region(code))
    {
        fields.insert("region_manual".into(), "invalid".into());
    }
    validate(fields)?;
    Ok((patch, master_address))
}

async fn refresh_geo(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(service): Extension<GeoService>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let id = node_id(&id)?;
    auth.require_nodes(&[id])?;
    let target =
        internal(geo::target(context.database(), id, None).await)?.ok_or_else(not_found)?;
    if target.ip.is_none() {
        return Err(geo_error(RefreshError::MissingIp));
    }
    Ok(ok_data(service.refresh(id).await.map_err(geo_error)?))
}

fn geo_error(error: RefreshError) -> ApiError {
    match error {
        RefreshError::MissingNode => not_found(),
        RefreshError::MissingIp => ApiError::new(ErrorCode::Conflict, "节点还没有上报公网地址"),
        RefreshError::Upstream => ApiError::new(ErrorCode::UpstreamFailed, "地区查询失败或超时"),
        RefreshError::Internal => ApiError::new(ErrorCode::Internal, "地区查询存储操作失败"),
        RefreshError::Stopped => ApiError::new(ErrorCode::Internal, "地区查询已停止"),
    }
}

enum Os {
    Linux,
    Windows,
}

impl Os {
    fn from_query(query: &str) -> Option<Self> {
        let mut os = query.split('&').filter_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode_query(key).as_deref() == Some(b"os")).then_some(value)
        });
        let value = decode_query(os.next()?)?;
        if os.next().is_some() {
            return None;
        }
        match value.as_slice() {
            b"linux" => Some(Self::Linux),
            b"windows" => Some(Self::Windows),
            _ => None,
        }
    }
}

fn decode_query(value: &str) -> Option<Vec<u8>> {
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
    Some(decoded)
}

async fn install_command(
    auth: AuthUser,
    Extension(context): Extension<AuthContext>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let os = query.as_deref().and_then(Os::from_query).ok_or_else(|| {
        ApiError::validation("请选择节点端系统", [("os".into(), "invalid".into())].into())
    })?;
    let channels =
        pikalot_core::settings::update_channels::load(context.database(), "stable".into())
            .await
            .map_err(|error| {
                tracing::error!(%error, "读取节点默认更新通道失败");
                ApiError::new(ErrorCode::Internal, "读取节点默认更新通道失败")
            })?;
    const SCRIPT_BASE: &str =
        "https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script";
    let settings =
        internal(settings::agent_install_settings(context.database(), auth.user().id).await)?
            .ok_or_else(|| ApiError::new(ErrorCode::Unauthenticated, "用户不存在"))?;
    Ok(ok_data(
        json!({ "command": command(os, SCRIPT_BASE, &channels.default_agent, &channels.github_mirrors, &settings) }),
    ))
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn ps_quote(value: &str) -> String {
    format!(
        "'{}'",
        value
            .replace('\'', "''")
            .replace('‘', "‘‘")
            .replace('’', "’’")
    )
}

fn command(
    os: Os,
    script_base: &str,
    channel: &str,
    mirrors: &[String],
    settings: &AgentInstallSettings,
) -> String {
    let tls = if settings.tls { " --tls" } else { "" };
    match os {
        Os::Linux => {
            let loader = include_str!("../../../../../script/online.sh")
                .replace(
                    "https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.sh",
                    &format!("{script_base}/pikalot.sh"),
                )
                .replace('\\', "\\\\")
                .replace('\n', "\\n");
            let loader = sh_quote(&loader);
            let server = sh_quote(&settings.address);
            let secret = sh_quote(&settings.secret);
            let mirrors = sh_quote(&mirrors.join("\n").replace('\n', "\\n"));
            format!(
                "(if [ -f /etc/alpine-release ]; then apk add --no-cache bash curl ca-certificates coreutils; fi && PIKALOT_GITHUB_MIRRORS=\"$(printf '%b' {mirrors})\" PIKALOT_AGENT_SECRET={secret} bash -c \"$(printf '%b' {loader})\" pika install agent --server {server}{tls} --channel {channel} --non-interactive)"
            )
        }
        Os::Windows => {
            let server = ps_quote(&settings.address);
            let secret = ps_quote(&settings.secret);
            let tls = if settings.tls { ", '--tls'" } else { "" };
            let mirrors = mirrors
                .iter()
                .map(|value| ps_quote(value))
                .collect::<Vec<_>>()
                .join(", ");
            let loader = include_str!("../../../../../script/online.ps1")
                .trim_start_matches('\u{feff}')
                .replace("https://raw.githubusercontent.com/CareyChi/Pikalot-Monitor/main/script/pikalot.ps1", &format!("{script_base}/pikalot.ps1"))
                .replace("exit $rc", "if ($rc -ne 0) { throw \"Pikalot installation failed ($rc)\" }");
            let loader = ps_quote(
                &loader
                    .replace("\r\n", "\n")
                    .replace('\n', "__PIKALOT_LINE__"),
            );
            format!(
                r#"& {{ $prev = $env:PIKALOT_AGENT_SECRET; $prevMirrors = $env:PIKALOT_GITHUB_MIRRORS; $prevArgs = $env:PIKALOT_MANAGER_ARGS; try {{ $env:PIKALOT_AGENT_SECRET = {secret}; $env:PIKALOT_GITHUB_MIRRORS = (@({mirrors}) -join [char]10) + [char]10; $env:PIKALOT_MANAGER_ARGS = ConvertTo-Json -Compress -InputObject @('install', 'agent', '--server', {server}{tls}, '--channel', '{channel}', '--non-interactive'); . ([ScriptBlock]::Create(({loader}).Replace('__PIKALOT_LINE__', [string][char]10))) }} finally {{ $env:PIKALOT_AGENT_SECRET = $prev; $env:PIKALOT_GITHUB_MIRRORS = $prevMirrors; $env:PIKALOT_MANAGER_ARGS = $prevArgs }} }}"#
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{
        node_removal::{self, NodeRemovalService},
        snapshot::HistoryLoadError,
    };
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use pikalot_core::{
        account::{self, CreatedSession},
        storage::{initialize, migrations, Database, InitOptions},
    };
    use std::sync::Arc;
    use tokio::task::JoinHandle;
    use tokio_util::sync::CancellationToken;
    use tower::ServiceExt;

    const MEMBER_SECRET: &str = "example-member-secret-0123456789";

    struct App {
        router: Router,
        db: Arc<Database>,
        hub: AgentHub,
        snapshot: SnapshotStore,
        admin: CreatedSession,
        stop: CancellationToken,
        worker: JoinHandle<()>,
        _dir: tempfile::TempDir,
    }

    impl App {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("test.db");
            initialize(
                &path,
                &[migrations::core()],
                InitOptions {
                    panel_port: 8008,
                    agent_address: "example.com:443",
                    agent_tls: true,
                    site_name: "测试面板",
                    admin_user: "admin",
                    password: Some("adminpass"),
                },
            )
            .unwrap();
            let db = Arc::new(Database::open(path).unwrap());
            let hash = account::hash_password("memberpass").unwrap();
            db.write(move |tx| {
                tx.execute(
                    "INSERT INTO users (id, username, password_hash, role, agent_secret)
                     VALUES (2, 'member', ?1, 'member', ?2)",
                    (hash, MEMBER_SECRET),
                )?;
                tx.execute_batch(
                    "INSERT INTO nodes (id, uuid, owner_id, name, weight, protocol_version, force_update_disabled)
                     VALUES (1, '00000000-0000-4000-8000-000000000001', 1, 'one', 1, NULL, 0),
                            (2, '00000000-0000-4000-8000-000000000002', 2, 'two', 9, 99999, 1),
                            (3, '00000000-0000-4000-8000-000000000003', 2, 'three', 9, 99999, 0);
                     UPDATE nodes SET ipv4 = '192.0.2.3', update_error = '{\"code\":\"UPSTREAM_FAILED\"}' WHERE id = 3;
                     INSERT INTO node_geo (node_id, region, ip, checked_at) VALUES (3, 'JP', '192.0.2.3', 1000);",
                )?;
                Ok(())
            }).await.unwrap();
            let ip = "192.0.2.1";
            let now = 1_000_000;
            let admin = account::login(&db, "admin", "adminpass", ip, now)
                .await
                .unwrap();
            assert!(account::login(&db, "member", "memberpass", ip, now)
                .await
                .is_err());
            let stop = CancellationToken::new();
            let (geo, worker) = GeoService::spawn_for_test(db.clone(), stop.clone(), |_| async {
                Ok("192.0.2.3 无标注".into())
            });
            let hub = AgentHub::new(db.clone());
            let snapshot = SnapshotStore::new(db.clone(), hub.clone(), 3);
            let removal = NodeRemovalService::new(db.clone(), hub.clone());
            hub.register_uninstall_handler(removal.handler());
            let router = node_removal::mount(mount(Router::new()))
                .layer(Extension(hub.clone()))
                .layer(Extension(geo))
                .layer(Extension(snapshot.clone()))
                .layer(Extension(removal))
                .layer(Extension(AuthContext::with_clock(
                    db.clone(),
                    Arc::new(move || now),
                )))
                .layer(Extension(super::super::http::ClientIp(ip.parse().unwrap())));
            Self {
                router,
                db,
                hub,
                snapshot,
                admin,
                stop,
                worker,
                _dir: dir,
            }
        }

        async fn request(
            &self,
            session: &CreatedSession,
            method: &str,
            path: &str,
            body: Value,
        ) -> (StatusCode, Value) {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", format!("pikalot_session={}", session.token))
                .header("x-csrf-token", &session.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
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

        async fn stop(self) {
            self.stop.cancel();
            self.worker.await.unwrap();
        }
    }

    #[tokio::test]
    async fn monitor_probe_node_management_publishes_only_committed_changes() {
        use pikalot_core::monitoring::{MonitoringEvent, MonitoringEvents};

        let app = App::new().await;
        let events = MonitoringEvents::default();
        let mut changes = events.subscribe();
        let (sender, _receiver) = tokio::sync::mpsc::channel(1);
        app.hub.register_probe_results(sender, events);
        let (status, _) = app
            .request(
                &app.admin,
                "PATCH",
                "/api/v1/servers/2",
                json!({"name": "已保存"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(changes.try_recv().unwrap(), MonitoringEvent::NodeChanged(2));
        app.stop().await;
    }

    #[tokio::test]
    async fn list_patch_and_batch_delete_enforce_ownership_and_keep_geo_separate() {
        let app = App::new().await;
        let (status, admin_list) = app
            .request(&app.admin, "GET", "/api/v1/servers", Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK);
        let admin_list = admin_list["data"].as_array().unwrap();
        assert_eq!(
            admin_list
                .iter()
                .map(|node| node["id"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            [2, 3, 1]
        );
        assert_eq!(
            admin_list[0],
            json!({
                "id": 2, "uuid": "00000000-0000-4000-8000-000000000002", "name": "two", "weight": 9,
                "owner": {"id": 2, "username": "member"}, "online": false,
                "protocol_version": null, "use_ipv6_for_region": null,
                "ipv4": null, "ipv6": null, "connected_address": null, "connected_tls": null, "agent_version": null,
                "update_channel": "default", "auto_update_mode": "default", "default_update_channel": "stable",
                "default_auto_update": true, "reported_update_channel": null, "reported_auto_update": null,
                "update_error": null, "force_update_disabled": null,
                "remote_uninstall_disabled": null, "uninstall_pending": false, "uninstall_error": null,
                "probe_interval_min_ms": null, "probe_interval_max_ms": null,
                "supports_terminal": null, "supports_large_packet": null, "hidden_for_guest": false,
                "private_note": "", "public_note": "", "region_manual": null, "region_detected": null,
                "region_ip": null, "region_checked_at": null
            })
        );
        assert_eq!(
            admin_list[1]["update_error"],
            json!({"code":"UPSTREAM_FAILED"})
        );
        for id in [999] {
            let path = format!("/api/v1/servers/{id}");
            let (status, response) = app
                .request(&app.admin, "PATCH", &path, json!({"name": ""}))
                .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(response["error"]["code"], "NOT_FOUND");
            let (status, _) = app
                .request(
                    &app.admin,
                    "POST",
                    &format!("{path}/geo/refresh"),
                    Value::Null,
                )
                .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
        let path = "/api/v1/servers/3";
        let (status, invalid) = app
            .request(
                &app.admin,
                "PATCH",
                path,
                json!({
                    "weight": "9", "name": " ", "region_manual": "XK",
                    "public_note": {"planDataMod": {"trafficType": "out"}}
                }),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(invalid["error"]["fields"].as_object().unwrap().len(), 4);
        let (status, ignored) = app
            .request(&app.admin, "PATCH", path, json!({"unknown_field": true}))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(ignored["data"].get("unknown_field").is_none());
        let note = "{\"billingDataMod\":{\"startDate\":\"2024-02-29\",\"endDate\":\"0000-00-00\"}, \"planDataMod\":{\"IPv6\":\"1\"}}";
        let (status, updated) = app.request(&app.admin, "PATCH", path, json!({
            "region_manual": "TW", "name": "updated", "weight": 12, "hidden_for_guest": true,
            "private_note": "私有", "public_note": note
        })).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["data"]["region_manual"], "TW");
        assert_eq!(updated["data"]["region_detected"], "JP");
        assert_eq!(updated["data"]["public_note"], note);
        let (status, cleared) = app
            .request(&app.admin, "PATCH", path, json!({"region_manual": null}))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cleared["data"]["region_manual"], Value::Null);
        assert_eq!(cleared["data"]["region_detected"], "JP");
        assert_eq!(cleared["data"]["region_ip"], "192.0.2.3");

        let path = "/api/v1/servers/batch-delete";
        for invalid_id in [999] {
            let (status, _) = app
                .request(&app.admin, "POST", path, json!({"ids": [2, invalid_id]}))
                .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }
        for (body, key) in [
            (
                json!({"ids":[2],"uninstall":false,"offline_action":"invalid"}),
                "offline_action",
            ),
            (json!({"ids":[0]}), "ids"),
        ] {
            let (status, error) = app.request(&app.admin, "POST", path, body).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(error["error"]["fields"][key].is_string());
        }
        let (_, listed) = app
            .request(&app.admin, "GET", "/api/v1/servers", Value::Null)
            .await;
        assert_eq!(listed["data"].as_array().unwrap().len(), 3);
        let (status, response) = app
            .request(&app.admin, "POST", path, json!({"ids": [2, 3, 2]}))
            .await;
        assert_eq!((status, response), (StatusCode::NO_CONTENT, Value::Null));
        let (_, listed) = app
            .request(&app.admin, "GET", "/api/v1/servers", Value::Null)
            .await;
        assert_eq!(listed["data"].as_array().unwrap().len(), 1);
        app.stop().await;
    }

    #[tokio::test]
    async fn patch_rejects_invalid_master_address_with_other_invalid_fields() {
        let app = App::new().await;
        for address in [
            Value::Null,
            json!(443),
            json!(":443"),
            json!("example.com:0"),
            json!("example.com:65536"),
            json!("2001:db8::1:443"),
        ] {
            let (status, response) = app
                .request(
                    &app.admin,
                    "PATCH",
                    "/api/v1/servers/1",
                    json!({"master_address": address, "name": " ", "weight": 20}),
                )
                .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(response["error"]["fields"]["master_address"], "invalid");
            assert_eq!(response["error"]["fields"]["name"], "required");
        }
        let (_, response) = app
            .request(&app.admin, "GET", "/api/v1/servers", Value::Null)
            .await;
        let nodes = response["data"].as_array().unwrap();
        let node = nodes.iter().find(|node| node["id"] == 1).unwrap();
        assert_eq!(node["weight"], 1);
        app.stop().await;
    }

    #[test]
    fn patch_accepts_valid_master_address_formats() {
        for address in ["example.com:1", "192.0.2.1:0443", "[2001:db8::1]:65535"] {
            assert!(parse_patch(json!({"master_address": address})).is_ok());
        }
    }

    #[tokio::test]
    async fn public_note_preserves_strings_and_rejects_non_strings() {
        let app = App::new().await;
        let path = "/api/v1/servers/2";
        for note in [
            r#" { "billingDataMod": {"endDate": "2024-02-30"}, "planDataMod": {"trafficType": "out", "IPv6": 1} } "#,
            "  原始备注\r\n{未闭合\t  ",
        ] {
            let (status, updated) = app
                .request(&app.admin, "PATCH", path, json!({"public_note": note}))
                .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(updated["data"]["public_note"], note);

            let (status, listed) = app
                .request(&app.admin, "GET", "/api/v1/servers", Value::Null)
                .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(listed["data"][0]["public_note"], note);
        }
        for value in [json!({"planDataMod": {}}), Value::Null] {
            let (status, invalid) = app
                .request(&app.admin, "PATCH", path, json!({"public_note": value}))
                .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(invalid["error"]["fields"]["public_note"], "invalid");
        }
        app.stop().await;
    }

    #[tokio::test]
    async fn manual_refresh_errors_and_install_command_request_validation() {
        let app = App::new().await;
        for (id, status, code) in [
            (2, StatusCode::CONFLICT, "CONFLICT"),
            (3, StatusCode::BAD_GATEWAY, "UPSTREAM_FAILED"),
        ] {
            let path = format!("/api/v1/servers/{id}/geo/refresh");
            let result = app.request(&app.admin, "POST", &path, Value::Null).await;
            assert_eq!(result.0, status);
            assert_eq!(result.1["error"]["code"], code);
        }
        let (_, listed) = app
            .request(&app.admin, "GET", "/api/v1/servers", Value::Null)
            .await;
        assert_eq!(listed["data"][1]["region_checked_at"], 1_000);
        for query in ["", "?os=mac", "?os=windows&os=linux"] {
            let path = format!("/api/v1/install-command{query}");
            let (status, body) = app.request(&app.admin, "GET", &path, Value::Null).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(body["error"]["fields"]["os"], "invalid");
        }
        let (status, body) = app
            .request(
                &app.admin,
                "GET",
                "/api/v1/install-command?os=lin%75x",
                Value::Null,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let cmd = body["data"]["command"].as_str().unwrap();
        assert!(!cmd.contains(MEMBER_SECRET));
        assert!(cmd.contains("--server 'example.com:443' --tls"));
        assert!(!cmd.contains("--version"));
        app.stop().await;
    }

    #[test]
    fn install_commands_quote_values_and_use_independent_raw_scripts() {
        let repo = "https://example.com/project";
        let mut settings = AgentInstallSettings {
            address: "example.com:443".into(),
            secret: "fake'$(example);$env:VAR".into(),
            tls: true,
        };
        let mirrors = vec![
            "https://mirror.example.com/".into(),
            "https://gh-proxy.org/".into(),
        ];
        let linux = command(Os::Linux, repo, "dev", &mirrors, &settings);
        assert!(linux.contains(
            "if [ -f /etc/alpine-release ]; then apk add --no-cache bash curl ca-certificates coreutils; fi"
        ));
        assert!(linux.contains("https://example.com/project/pikalot.sh"));
        assert!(linux.contains("https://gh-proxy.org/"));
        assert!(linux.contains("code=$(curl -fsSL"));
        assert!(linux.contains("source <(printf"));
        assert!(!linux.contains("mktemp") && !linux.contains("/opt/pikalot/manager"));
        assert!(!linux.contains("/releases/download/"));
        assert!(linux.contains(r"PIKALOT_AGENT_SECRET='fake'\''$(example);$env:VAR'"));
        assert!(linux.contains(
            "install agent --server 'example.com:443' --tls --channel dev --non-interactive"
        ));
        assert_eq!(linux.lines().count(), 1);
        settings.tls = false;
        settings.address = "example'quoted.com:8008".into();
        let windows = command(Os::Windows, repo, "stable", &mirrors, &settings);
        assert!(windows.contains("https://example.com/project/pikalot.ps1"));
        assert!(windows.contains("https://mirror.example.com/"));
        assert!(windows.contains("https://gh-proxy.org/"));
        assert!(windows.contains("[ScriptBlock]::Create"));
        assert!(!windows.contains("-OutFile") && !windows.contains("Pikalot Manager"));
        assert!(!windows.contains("/releases/download/"));
        assert!(windows.contains("$env:PIKALOT_AGENT_SECRET = 'fake''$(example);$env:VAR'"));
        assert!(windows.contains(
            "'install', 'agent', '--server', 'example''quoted.com:8008', '--channel', 'stable', '--non-interactive'"
        ));
        assert!(!windows.contains("--tls") && !windows.contains("--version"));
        assert_eq!(windows.lines().count(), 1);
    }

    #[tokio::test]
    async fn cancelled_patch_still_evicts_both_history_caches_on_commit() {
        use crate::service::snapshot::HistoryRange;

        let app = App::new().await;
        app.snapshot.get_public_net_1d(2).await.unwrap();
        app.snapshot
            .get_auth_net(2, HistoryRange::Day1, true)
            .await
            .unwrap();
        assert_eq!(app.snapshot.public_net_cache_len(), 1);
        assert_eq!(app.snapshot.auth_net_cache_len(), 1);

        // 占住写线程，让 PATCH 入队后可以确定性地取消等待。
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let db = app.db.clone();
        let blocker = tokio::spawn(async move {
            db.write(move |_| {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(())
            })
            .await
        });
        entered_rx.await.unwrap();

        let mut request = Box::pin(update(
            ApiAuth::Session(AuthUser {
                session: app.admin.session.clone(),
            }),
            Extension(AuthContext::with_clock(
                app.db.clone(),
                Arc::new(|| 1_000_000),
            )),
            Extension(app.hub.clone()),
            Extension(app.snapshot.clone()),
            Path("2".into()),
            ApiJson(json!({"hidden_for_guest": true})),
        ));
        let state = futures_util::poll!(request.as_mut());
        drop(request);
        release_tx.send(()).unwrap();
        blocker.await.unwrap().unwrap();
        assert!(state.is_pending());

        // 同一写队列中的下一笔事务返回时，PATCH 的提交回调必已结束。
        app.db.write(|_| Ok(())).await.unwrap();
        assert_eq!(app.snapshot.public_net_cache_len(), 0);
        assert_eq!(app.snapshot.auth_net_cache_len(), 0);
        assert!(matches!(
            app.snapshot.get_public_net_1d(2).await,
            Err(HistoryLoadError::NotFound)
        ));
        app.stop().await;
    }

    #[tokio::test]
    async fn patch_hidden_for_guest_evicts_public_history_cache() {
        let app = App::new().await;
        // 先经公开 1 天网络历史接口填充缓存（节点 2 初始对游客可见）
        let cached = app.snapshot.get_public_net_1d(2).await;
        assert!(
            cached.is_ok(),
            "初始公开节点应可命中公开 1 天历史并写入缓存"
        );

        // 通过 PATCH 将节点 2 设为对游客隐藏，必须立即驱逐该节点公开历史缓存
        let (status, updated) = app
            .request(
                &app.admin,
                "PATCH",
                "/api/v1/servers/2",
                json!({"hidden_for_guest": true}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["data"]["hidden_for_guest"], true);

        let after_hide = app.snapshot.get_public_net_1d(2).await;
        assert!(
            matches!(after_hide, Err(HistoryLoadError::NotFound)),
            "隐藏节点后公开历史缓存必须已被驱逐并返回 NotFound"
        );
        app.stop().await;
    }
}
