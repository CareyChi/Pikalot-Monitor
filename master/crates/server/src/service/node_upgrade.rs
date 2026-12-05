use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    agent::{AgentHub, CommandError},
    http::{ok_data, ApiError, ApiJson, ErrorCode},
};
use axum::{extract::Extension, response::Response, routing::post, Router};
use pikalot_core::{
    node::{self, NodeErrorRecord},
    storage::Database,
};
use pikalot_protocol::{envelope::Payload, UpdateAgent, UpdateResult, UpdateStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

const RELEASE_API: &str = "https://api.github.com/repos/CareyChi/Pikalot-Monitor";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: Option<String>,
}

#[derive(Default)]
struct AgentReleases {
    stable: Option<([u64; 3], String, String)>,
    dev: Option<([u64; 3], String, String)>,
}

impl AgentReleases {
    fn add(&mut self, release: Release) {
        if release.draft {
            return;
        }
        let Some(version) = release.tag_name.strip_prefix("agent-v") else {
            return;
        };
        let (base, dev) = match version.split_once('+') {
            Some((base, hash))
                if !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                (base, true)
            }
            Some(_) => return,
            None => (version, false),
        };
        if dev != release.prerelease {
            return;
        }
        let Ok(numbers) = base
            .split('.')
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
        else {
            return;
        };
        let Ok(numbers): Result<[u64; 3], _> = numbers.try_into() else {
            return;
        };
        let Some(published) = release.published_at.filter(|time| !time.is_empty()) else {
            return;
        };
        let entry = if dev { &mut self.dev } else { &mut self.stable };
        let candidate = (numbers, published, version.to_owned());
        if entry.as_ref().is_none_or(|previous| candidate > *previous) {
            *entry = Some(candidate);
        }
    }

    fn latest(&self, channel: &str) -> Option<&str> {
        let entry = if channel == "dev" {
            &self.dev
        } else {
            &self.stable
        };
        entry.as_ref().map(|(_, _, version)| version.as_str())
    }
}

async fn fetch_agent_releases(
    api: &str,
    mirrors: &[String],
) -> Result<AgentReleases, reqwest::Error> {
    let client = reqwest::Client::builder()
        .user_agent("Pikalot-Master")
        .timeout(Duration::from_secs(15))
        .build()?;
    let prefixes = crate::github::prefixes_for(&client, api, mirrors).await;
    let mut catalog = AgentReleases::default();
    for page in 1.. {
        let client = &client;
        let releases = crate::github::try_prefixes(&prefixes, |prefix| async move {
            client
                .get(format!("{prefix}{api}/releases?per_page=100&page={page}"))
                .send()
                .await?
                .error_for_status()?
                .json::<Vec<Release>>()
                .await
        })
        .await?;
        let last_page = releases.len() < 100;
        for release in releases {
            catalog.add(release);
        }
        if last_page {
            return Ok(catalog);
        }
    }
    unreachable!()
}

/// 按 `node_id` 串行化同一节点的 `UpdateAgent` 下发（含清空 `update_error`）与 `UpdateResult` 落盘，
/// 避免新下发清空错误与异步回报写入错误之间发生乱序覆盖。
#[derive(Default)]
struct NodeLocks {
    locks: Mutex<HashMap<i64, Weak<tokio::sync::Mutex<()>>>>,
}

struct NodeLockGuard {
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    locks: Arc<NodeLocks>,
    node_id: i64,
}

impl Drop for NodeLockGuard {
    fn drop(&mut self) {
        self.guard.take();
        let mut map = self.locks.locks.lock().unwrap();
        if let Some(weak) = map.get(&self.node_id) {
            if weak.strong_count() == 0 {
                map.remove(&self.node_id);
            }
        }
    }
}

impl NodeLocks {
    async fn lock(self: &Arc<Self>, node_id: i64) -> NodeLockGuard {
        let mutex = {
            let mut map = self.locks.lock().unwrap();
            if let Some(existing) = map.get(&node_id).and_then(Weak::upgrade) {
                existing
            } else {
                let created = Arc::new(tokio::sync::Mutex::new(()));
                map.insert(node_id, Arc::downgrade(&created));
                created
            }
        };
        let guard = mutex.lock_owned().await;
        NodeLockGuard {
            guard: Some(guard),
            locks: Arc::clone(self),
            node_id,
        }
    }
}

/// 供 `AgentHub` 直接调用的 `UpdateResult` 持久化记录器。
///
/// 不持有 `AgentHub` 引用，避免循环引用；直接由控制连接接收任务调用，不受 broadcast 滞后丢事件影响。
#[derive(Clone)]
pub(super) struct UpdateResultRecorder {
    database: Arc<Database>,
    node_locks: Arc<NodeLocks>,
}

impl UpdateResultRecorder {
    pub(super) async fn handle_update_result(&self, node_id: i64, result: &UpdateResult) {
        let _guard = self.node_locks.lock(node_id).await;
        let error = map_update_result(result);
        if let Err(err) = node::record_update_result(&self.database, node_id, error).await {
            tracing::error!(node_id, error = %err, "持久化节点更新结果失败");
        }
    }
}

/// 按 dev-master.md §8.2 与 api.md §10.2 将 `UpdateResult` 映射为 `update_error`。
fn map_update_result(result: &UpdateResult) -> Option<NodeErrorRecord> {
    let detail = (!result.error.is_empty()).then(|| result.error.clone());
    match UpdateStatus::try_from(result.status) {
        Ok(UpdateStatus::Succeeded) => None,
        Ok(UpdateStatus::Disabled) => Some(NodeErrorRecord {
            code: "NODE_DISABLED".into(),
            detail,
        }),
        Ok(
            UpdateStatus::DownloadFailed
            | UpdateStatus::VerifyFailed
            | UpdateStatus::RolledBack
            | UpdateStatus::Unspecified,
        )
        | Err(_) => Some(NodeErrorRecord {
            code: "UPSTREAM_FAILED".into(),
            detail,
        }),
    }
}

struct NodeUpgradeInner {
    database: Arc<Database>,
    hub: AgentHub,
    release_api: String,
    node_locks: Arc<NodeLocks>,
}

/// 手动节点端升级服务（API30）。
#[derive(Clone)]
pub struct NodeUpgradeService {
    inner: Arc<NodeUpgradeInner>,
}

impl NodeUpgradeService {
    pub fn new(database: Arc<Database>, hub: AgentHub) -> Self {
        Self::with_release_api(database, hub, RELEASE_API.into())
    }

    fn with_release_api(database: Arc<Database>, hub: AgentHub, release_api: String) -> Self {
        Self {
            inner: Arc::new(NodeUpgradeInner {
                database,
                hub,
                release_api,
                node_locks: Arc::new(NodeLocks::default()),
            }),
        }
    }

    pub(super) fn result_recorder(&self) -> UpdateResultRecorder {
        UpdateResultRecorder {
            database: Arc::clone(&self.inner.database),
            node_locks: Arc::clone(&self.inner.node_locks),
        }
    }
}

pub(super) fn mount(router: Router) -> Router {
    router.route(
        "/api/v1/servers/force-update",
        post(force_update).layer(Extension(TokenAccess(&["pikalot:server:write"]))),
    )
}

#[derive(Serialize)]
struct ForceUpdateItem {
    id: i64,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<ErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

impl ForceUpdateItem {
    fn ok(id: i64) -> Self {
        Self {
            id,
            ok: true,
            code: None,
            detail: None,
        }
    }

    fn err(id: i64, code: ErrorCode) -> Self {
        Self {
            id,
            ok: false,
            code: Some(code),
            detail: None,
        }
    }
}

#[derive(Serialize)]
struct ForceUpdateResponse {
    results: Vec<ForceUpdateItem>,
}

fn parse_ids(value: Value) -> Result<Vec<i64>, ApiError> {
    let mut body = match value {
        Value::Object(map) => map,
        _ => return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象")),
    };
    let mut fields = BTreeMap::new();
    let ids = match body.remove("ids") {
        None => {
            fields.insert("ids".into(), "required".into());
            None
        }
        Some(raw) => match serde_json::from_value::<Vec<i64>>(raw) {
            Ok(ids) => Some(ids),
            Err(_) => {
                fields.insert("ids".into(), "invalid".into());
                None
            }
        },
    };
    if ids
        .as_ref()
        .is_some_and(|ids| ids.is_empty() || ids.iter().any(|&id| id <= 0))
    {
        fields.insert("ids".into(), "invalid".into());
    }
    if !fields.is_empty() {
        return Err(ApiError::validation("请检查请求字段", fields));
    }
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for id in ids.expect("已校验 ids") {
        if seen.insert(id) {
            unique.push(id);
        }
    }
    Ok(unique)
}

async fn force_update(
    auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
    Extension(upgrade): Extension<NodeUpgradeService>,
    ApiJson(value): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let ids = parse_ids(value)?;
    auth.require_nodes(&ids)?;
    let targets = node::load_upgrade_targets(context.database(), ids, None)
        .await
        .map_err(|error| {
            tracing::error!(%error, "查询强制升级节点列表失败");
            ApiError::new(ErrorCode::Internal, "查询节点信息失败")
        })?
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "节点不存在"))?;

    let mut releases = None;
    let mut results = Vec::with_capacity(targets.len());
    for target in targets {
        let _guard = upgrade.inner.node_locks.lock(target.id).await;
        if target.uninstall_pending || upgrade.inner.hub.is_uninstall_in_progress(target.id) {
            results.push(ForceUpdateItem::err(target.id, ErrorCode::Conflict));
            continue;
        }
        if upgrade
            .inner
            .hub
            .active_connection_info(target.id)
            .is_none()
        {
            results.push(ForceUpdateItem::err(target.id, ErrorCode::NodeOffline));
            continue;
        }
        if target.force_update_disabled {
            results.push(ForceUpdateItem::err(target.id, ErrorCode::NodeDisabled));
            continue;
        }

        if releases.is_none() {
            let mirrors = pikalot_core::settings::update_channels::mirrors(context.database())
                .await
                .map_err(|error| {
                    tracing::error!(%error, "读取 GitHub 镜像列表失败");
                    ApiError::new(ErrorCode::Internal, "读取 GitHub 镜像列表失败")
                })?;
            releases = Some(
                fetch_agent_releases(&upgrade.inner.release_api, &mirrors)
                    .await
                    .map_err(|error| {
                        tracing::warn!(%error, "查询节点端发布列表失败");
                        ApiError::new(ErrorCode::NodeReleaseUnavailable, "无法获取节点端发布列表")
                    })?,
            );
        }
        let Some(version) = releases
            .as_ref()
            .and_then(|catalog| catalog.latest(&target.effective_update_channel))
        else {
            let channel = if target.effective_update_channel == "dev" {
                "dev"
            } else {
                "正式版"
            };
            let mut item = ForceUpdateItem::err(target.id, ErrorCode::NodeReleaseUnavailable);
            item.detail = Some(format!("{channel}通道暂无可用的节点端发布"));
            results.push(item);
            continue;
        };

        match upgrade
            .inner
            .hub
            .send_command(
                target.id,
                Payload::UpdateAgent(UpdateAgent {
                    version: version.to_owned(),
                }),
            )
            .await
        {
            Ok(()) => {
                if let Err(error) =
                    node::clear_update_error(&upgrade.inner.database, target.id).await
                {
                    tracing::error!(
                        node_id = target.id,
                        %error,
                        "强制升级下发后清空 update_error 失败"
                    );
                }
                results.push(ForceUpdateItem::ok(target.id));
            }
            Err(CommandError::NodeOffline | CommandError::SendFailed) => {
                results.push(ForceUpdateItem::err(target.id, ErrorCode::NodeOffline));
            }
            Err(error) => {
                tracing::error!(node_id = target.id, %error, "强制升级指令发送失败");
                results.push(ForceUpdateItem::err(target.id, ErrorCode::Internal));
            }
        }
    }

    Ok(ok_data(ForceUpdateResponse { results }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{
        agent::{self, AgentConfig, AgentResultPayload},
        http::ClientIp,
        listeners::{LocalPort, PortClosing},
        server_management,
    };
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use futures_util::{SinkExt, StreamExt};
    use pikalot_core::{
        account::{self, CreatedSession},
        storage::{initialize, migrations, Database, InitOptions, MAIN_DB_FILENAME},
    };
    use pikalot_protocol::{Envelope, Hello, Metrics};
    use prost::Message as _;
    use serde_json::json;
    use std::net::SocketAddr;
    use tokio::{net::TcpListener, task::JoinHandle, time::timeout};
    use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};
    use tokio_util::sync::CancellationToken;
    use tower::ServiceExt;

    const MEMBER_SECRET: &str = "member-secret-upgrade-0123456789";

    struct TestServer {
        addr: SocketAddr,
        db: Arc<Database>,
        hub: AgentHub,
        router: Router,
        admin: CreatedSession,
        admin_secret: String,
        port_closing: CancellationToken,
        server_task: JoinHandle<()>,
        _dir: tempfile::TempDir,
    }

    impl TestServer {
        async fn start(master_protocol_version: u32, target_agent_version: Option<&str>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(MAIN_DB_FILENAME);
            initialize(
                &path,
                &[migrations::core()],
                InitOptions {
                    panel_port: 8008,
                    agent_address: "example.com:8008",
                    agent_tls: false,
                    site_name: "测试站点",
                    admin_user: "admin",
                    password: Some("adminpass"),
                },
            )
            .unwrap();
            let db = Arc::new(Database::open(path).unwrap());
            let member_hash = account::hash_password("memberpass").unwrap();
            db.write(move |tx| {
                tx.execute(
                    "INSERT INTO users (id, username, password_hash, role, agent_secret)
                     VALUES (2, 'member', ?1, 'member', ?2)",
                    (member_hash, MEMBER_SECRET),
                )?;
                Ok(())
            })
            .await
            .unwrap();
            let admin_secret: String = db
                .read(|conn| {
                    Ok(conn.query_row(
                        "SELECT agent_secret FROM users WHERE username = 'admin'",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .await
                .unwrap();

            let now = 1_000_000_i64;
            let ip = "192.0.2.1";
            let admin = account::login(&db, "admin", "adminpass", ip, now)
                .await
                .unwrap();
            assert!(account::login(&db, "member", "memberpass", ip, now)
                .await
                .is_err());

            let config = AgentConfig {
                master_protocol_version,
                ..AgentConfig::default()
            };
            let hub = AgentHub::with_config(db.clone(), config, Arc::new(move || now));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let upgrade = NodeUpgradeService::with_release_api(
                db.clone(),
                hub.clone(),
                format!("http://{addr}"),
            );
            hub.register_update_result_recorder(upgrade.result_recorder());
            let releases = target_agent_version
                .map(|version| {
                    json!({
                        "tag_name": format!("agent-v{version}"),
                        "prerelease": version.contains('+'),
                        "draft": false,
                        "published_at": "2026-01-01T00:00:00Z",
                    })
                })
                .into_iter()
                .collect::<Vec<_>>();
            let port_closing = CancellationToken::new();

            let ws_router = agent::mount(Router::new())
                .route(
                    "/releases",
                    axum::routing::get(move || {
                        let releases = releases.clone();
                        async move { axum::Json(releases) }
                    }),
                )
                .layer(Extension(hub.clone()))
                .layer(Extension(ClientIp(ip.parse().unwrap())))
                .layer(Extension(PortClosing(port_closing.clone())))
                .layer(Extension(LocalPort(addr.port())));

            let server_task = tokio::spawn(async move {
                let _ = axum::serve(listener, ws_router).await;
            });

            let snapshot = crate::service::snapshot::SnapshotStore::new(db.clone(), hub.clone(), 3);
            let router = mount(server_management::mount(Router::new()))
                .layer(Extension(hub.clone()))
                .layer(Extension(snapshot))
                .layer(Extension(upgrade.clone()))
                .layer(Extension(AuthContext::with_clock(
                    db.clone(),
                    Arc::new(move || now),
                )))
                .layer(Extension(ClientIp(ip.parse().unwrap())));

            Self {
                addr,
                db,
                hub,
                router,
                admin,
                admin_secret,
                port_closing,
                server_task,
                _dir: dir,
            }
        }

        async fn connect_agent(&self, hello: Hello) -> FakeAgent {
            let url = format!("ws://{}/agent/v1/ws", self.addr);
            let (mut ws, _) = connect_async(url).await.unwrap();
            let bytes = Envelope {
                payload: Some(Payload::Hello(hello)),
            }
            .encode_to_vec();
            ws.send(WsMessage::Binary(bytes.into())).await.unwrap();
            let frame = timeout(Duration::from_secs(3), ws.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let WsMessage::Binary(data) = frame else {
                panic!("预期二进制 Welcome 帧");
            };
            let env = Envelope::decode(data.as_ref()).unwrap();
            assert!(matches!(env.payload, Some(Payload::Welcome(_))));
            FakeAgent { ws }
        }

        async fn request(
            &self,
            session: &CreatedSession,
            method: &str,
            path: &str,
            body: Value,
        ) -> (StatusCode, Value) {
            let req = Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", format!("pikalot_session={}", session.token))
                .header("x-csrf-token", &session.session.csrf_token)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let resp = self.router.clone().oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
            (
                status,
                if bytes.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes).unwrap()
                },
            )
        }

        async fn node_id_by_uuid(&self, uuid: &str) -> i64 {
            let uuid = uuid.to_ascii_lowercase();
            self.db
                .read(move |conn| {
                    Ok(conn
                        .query_row("SELECT id FROM nodes WHERE uuid = ?1", [uuid], |r| r.get(0))?)
                })
                .await
                .unwrap()
        }

        async fn update_error_raw(&self, node_id: i64) -> Option<String> {
            self.db
                .read(move |conn| {
                    Ok(conn.query_row(
                        "SELECT update_error FROM nodes WHERE id = ?1",
                        [node_id],
                        |r| r.get(0),
                    )?)
                })
                .await
                .unwrap()
        }

        async fn shutdown(self) {
            self.port_closing.cancel();
            self.hub.shutdown().await;
            self.server_task.abort();
        }
    }

    struct FakeAgent {
        ws: tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    }

    impl FakeAgent {
        async fn recv_payload(&mut self, wait: Duration) -> Option<Payload> {
            match timeout(wait, self.ws.next()).await {
                Ok(Some(Ok(WsMessage::Binary(bytes)))) => {
                    Envelope::decode(bytes.as_ref()).unwrap().payload
                }
                _ => None,
            }
        }

        async fn send_payload(&mut self, payload: Payload) {
            let bytes = Envelope {
                payload: Some(payload),
            }
            .encode_to_vec();
            self.ws.send(WsMessage::Binary(bytes.into())).await.unwrap();
        }

        async fn close(mut self) {
            let _ = self.ws.close(None).await;
        }
    }

    fn make_hello(secret: &str, uuid: &str, protocol_version: u32, disabled: bool) -> Hello {
        Hello {
            protocol_version,
            agent_version: "0.1.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            secret: secret.into(),
            uuid: uuid.into(),
            server_address: "example.com:8008".into(),
            tls: false,
            force_update_disabled: disabled,
            remote_uninstall_disabled: false,
            probe: false,
        }
    }

    #[tokio::test]
    async fn different_protocol_versions_do_not_trigger_forced_updates() {
        let server = TestServer::start(2, Some("1.2.3")).await;
        for (uuid, protocol_version) in [
            ("550e8400-e29b-41d4-a716-446655440001", 1),
            ("550e8400-e29b-41d4-a716-446655440002", 3),
        ] {
            let mut agent = server
                .connect_agent(make_hello(
                    &server.admin_secret,
                    uuid,
                    protocol_version,
                    false,
                ))
                .await;
            assert!(agent
                .recv_payload(Duration::from_millis(100))
                .await
                .is_none());
            let node_id = server.node_id_by_uuid(uuid).await;
            assert!(server
                .hub
                .node_state(node_id)
                .unwrap()
                .is_public_online(1_000_000));
            agent.close().await;
        }
        server.shutdown().await;
    }

    #[tokio::test]
    async fn protocol_versions_do_not_mark_nodes_as_requiring_updates() {
        let server = TestServer::start(2, Some("1.2.3")).await;

        let uuid_disabled = "550e8400-e29b-41d4-a716-446655440011";
        let uuid_pending = "550e8400-e29b-41d4-a716-446655440012";
        server
            .db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO nodes (uuid, owner_id, name, protocol_version, uninstall_pending)
                     VALUES (?1, 1, 'pending-node', 1, 1)",
                    [uuid_pending],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let mut agent_disabled = server
            .connect_agent(make_hello(&server.admin_secret, uuid_disabled, 1, true))
            .await;
        let mut agent_pending = server
            .connect_agent(make_hello(&server.admin_secret, uuid_pending, 1, false))
            .await;

        assert!(agent_disabled
            .recv_payload(Duration::from_millis(100))
            .await
            .is_none());
        assert!(agent_pending
            .recv_payload(Duration::from_millis(100))
            .await
            .is_none());

        // 协议版本差异不要求节点更新。
        let (status, body) = server
            .request(&server.admin, "GET", "/api/v1/servers", Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK);
        let list = body["data"].as_array().unwrap();
        let disabled_item = list.iter().find(|n| n["uuid"] == uuid_disabled).unwrap();
        let pending_item = list.iter().find(|n| n["uuid"] == uuid_pending).unwrap();
        assert_eq!(disabled_item["protocol_state"], "current");
        assert_eq!(pending_item["protocol_state"], "current");

        agent_disabled.close().await;
        agent_pending.close().await;
        server.shutdown().await;
    }

    #[tokio::test]
    async fn update_result_records_and_clears_update_error_including_after_reconnect() {
        let server = TestServer::start(2, Some("1.2.3")).await;
        let uuid = "550e8400-e29b-41d4-a716-446655440021";

        let mut agent = server
            .connect_agent(make_hello(&server.admin_secret, uuid, 1, false))
            .await;
        let node_id = server.node_id_by_uuid(uuid).await;
        let mut results_rx = server.hub.subscribe_results();

        // 1. download_failed 带错误原文 -> UPSTREAM_FAILED + detail
        agent
            .send_payload(Payload::UpdateResult(UpdateResult {
                version: "1.2.3".into(),
                status: UpdateStatus::DownloadFailed as i32,
                error: "http 502".into(),
            }))
            .await;
        let _ = timeout(Duration::from_secs(2), results_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            server.update_error_raw(node_id).await.as_deref(),
            Some(r#"{"code":"UPSTREAM_FAILED","detail":"http 502"}"#)
        );

        // 2. 未知 status（空原文）-> UPSTREAM_FAILED 且省略 detail
        agent
            .send_payload(Payload::UpdateResult(UpdateResult {
                version: "1.2.3".into(),
                status: 99,
                error: String::new(),
            }))
            .await;
        let _ = timeout(Duration::from_secs(2), results_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            server.update_error_raw(node_id).await.as_deref(),
            Some(r#"{"code":"UPSTREAM_FAILED"}"#)
        );

        // 3. disabled -> NODE_DISABLED，且不改动 force_update_disabled
        agent
            .send_payload(Payload::UpdateResult(UpdateResult {
                version: "1.2.3".into(),
                status: UpdateStatus::Disabled as i32,
                error: "force update disabled".into(),
            }))
            .await;
        let _ = timeout(Duration::from_secs(2), results_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            server.update_error_raw(node_id).await.as_deref(),
            Some(r#"{"code":"NODE_DISABLED","detail":"force update disabled"}"#)
        );
        let force_update_disabled: bool = server
            .db
            .read(move |conn| {
                Ok(conn.query_row(
                    "SELECT force_update_disabled FROM nodes WHERE id = ?1",
                    [node_id],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert!(!force_update_disabled);
        let (_, body) = server
            .request(&server.admin, "GET", "/api/v1/servers", Value::Null)
            .await;
        let item = body["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == node_id)
            .unwrap();
        assert_eq!(item["protocol_state"], "current");
        assert_eq!(
            item["update_error"],
            json!({"code": "NODE_DISABLED", "detail": "force update disabled"})
        );
        agent.close().await;

        // 4. 升级成功后重连（协议版本已一致），重连后上报 UpdateResult::Succeeded -> 清空 update_error
        let mut reconnected = server
            .connect_agent(make_hello(&server.admin_secret, uuid, 2, false))
            .await;
        // 即使先发送业务消息、再延迟上报 UpdateResult，依然正确清空。
        reconnected
            .send_payload(Payload::Metrics(Metrics::default()))
            .await;
        reconnected
            .send_payload(Payload::UpdateResult(UpdateResult {
                version: "1.2.3".into(),
                status: UpdateStatus::Succeeded as i32,
                error: String::new(),
            }))
            .await;
        let received = timeout(Duration::from_secs(2), results_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            received.payload,
            AgentResultPayload::UpdateResult(_)
        ));
        assert!(server.update_error_raw(node_id).await.is_none());

        reconnected.close().await;
        server.shutdown().await;
    }

    #[tokio::test]
    async fn api30_force_update_checks_ownership_states_conflicts_and_clears_error() {
        let server = TestServer::start(1, Some("2.0.0")).await;

        let uuid_admin = "550e8400-e29b-41d4-a716-446655440031";
        let uuid_member_ok = "550e8400-e29b-41d4-a716-446655440032";
        let uuid_member_disabled = "550e8400-e29b-41d4-a716-446655440033";
        let uuid_member_uninstalling = "550e8400-e29b-41d4-a716-446655440034";

        let mut admin_agent = server
            .connect_agent(make_hello(&server.admin_secret, uuid_admin, 1, false))
            .await;
        let mut ok_agent = server
            .connect_agent(make_hello(&server.admin_secret, uuid_member_ok, 1, false))
            .await;
        let mut disabled_agent = server
            .connect_agent(make_hello(
                &server.admin_secret,
                uuid_member_disabled,
                1,
                true,
            ))
            .await;
        let mut uninstalling_agent = server
            .connect_agent(make_hello(
                &server.admin_secret,
                uuid_member_uninstalling,
                1,
                false,
            ))
            .await;

        let id_admin = server.node_id_by_uuid(uuid_admin).await;
        let id_ok = server.node_id_by_uuid(uuid_member_ok).await;
        let id_disabled = server.node_id_by_uuid(uuid_member_disabled).await;
        let id_uninstalling = server.node_id_by_uuid(uuid_member_uninstalling).await;

        // 预先写入离线节点、待卸载节点以及旧的 update_error。
        let (id_offline, id_pending): (i64, i64) = server
            .db
            .write(move |tx| {
                tx.execute(
                    "UPDATE nodes SET update_error = '{\"code\":\"UPSTREAM_FAILED\"}' WHERE id = ?1",
                    [id_ok],
                )?;
                tx.execute(
                    "INSERT INTO nodes (uuid, owner_id, name, protocol_version)
                     VALUES ('550e8400-e29b-41d4-a716-446655440035', 1, 'offline', 1)",
                    [],
                )?;
                let id_offline = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO nodes (uuid, owner_id, name, protocol_version, uninstall_pending)
                     VALUES ('550e8400-e29b-41d4-a716-446655440036', 1, 'pending', 1, 1)",
                    [],
                )?;
                let id_pending = tx.last_insert_rowid();
                Ok((id_offline, id_pending))
            })
            .await
            .unwrap();

        server.hub.set_uninstall_in_progress(id_uninstalling, true);

        // 参数校验
        let (status, _) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/force-update",
                json!([]),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        for invalid in [json!({}), json!({"ids": []}), json!({"ids": [0]})] {
            let (status, body) = server
                .request(
                    &server.admin,
                    "POST",
                    "/api/v1/servers/force-update",
                    invalid,
                )
                .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert!(body["error"]["fields"]["ids"].is_string());
        }

        // 管理员操作各种状态的节点
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/force-update",
                json!({"ids": [id_ok, id_offline, id_disabled, id_pending, id_uninstalling, id_ok]}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([
                {"id": id_ok, "ok": true},
                {"id": id_offline, "ok": false, "code": "NODE_OFFLINE"},
                {"id": id_disabled, "ok": false, "code": "NODE_DISABLED"},
                {"id": id_pending, "ok": false, "code": "CONFLICT"},
                {"id": id_uninstalling, "ok": false, "code": "CONFLICT"},
            ])
        );

        // 仅 id_ok 收到 UpdateAgent，且其旧 update_error 被清空；其余均未收到指令。
        assert_eq!(
            ok_agent.recv_payload(Duration::from_secs(2)).await,
            Some(Payload::UpdateAgent(UpdateAgent {
                version: "2.0.0".into()
            }))
        );
        assert!(server.update_error_raw(id_ok).await.is_none());
        assert!(disabled_agent
            .recv_payload(Duration::from_millis(50))
            .await
            .is_none());
        assert!(uninstalling_agent
            .recv_payload(Duration::from_millis(50))
            .await
            .is_none());

        // 管理员可操作成员节点
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/force-update",
                json!({"ids": [id_admin, id_ok]}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([
                {"id": id_admin, "ok": true},
                {"id": id_ok, "ok": true},
            ])
        );
        assert_eq!(
            admin_agent.recv_payload(Duration::from_secs(2)).await,
            Some(Payload::UpdateAgent(UpdateAgent {
                version: "2.0.0".into()
            }))
        );

        admin_agent.close().await;
        ok_agent.close().await;
        disabled_agent.close().await;
        uninstalling_agent.close().await;
        server.shutdown().await;
    }

    #[tokio::test]
    async fn missing_agent_release_does_not_send_an_update() {
        let server = TestServer::start(2, None).await;
        let uuid = "550e8400-e29b-41d4-a716-446655440041";

        let mut agent = server
            .connect_agent(make_hello(&server.admin_secret, uuid, 1, false))
            .await;
        let node_id = server.node_id_by_uuid(uuid).await;

        // 版本差异不触发自动强制更新。
        assert!(agent
            .recv_payload(Duration::from_millis(100))
            .await
            .is_none());

        // 无可用发布时返回节点错误，不下发指令。
        let (status, body) = server
            .request(
                &server.admin,
                "POST",
                "/api/v1/servers/force-update",
                json!({"ids": [node_id]}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["data"]["results"],
            json!([{"id":node_id,"ok":false,"code":"NODE_RELEASE_UNAVAILABLE","detail":"正式版通道暂无可用的节点端发布"}])
        );
        assert!(agent
            .recv_payload(Duration::from_millis(50))
            .await
            .is_none());

        agent.close().await;
        server.shutdown().await;
    }
}
