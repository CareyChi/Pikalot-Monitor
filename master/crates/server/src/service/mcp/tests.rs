use super::*;
use crate::service::{
    account,
    agent::{self, AgentConfig, TaskTestPeer},
    http::{self, ClientIps, IpSource},
    listeners::{LocalPort, PortClosing},
    notify::Notifier,
    outbound::Outbound,
};
use axum::{
    extract::ConnectInfo,
    http::{Method, Request as HttpRequest},
};
use pikalot_core::{
    account::hash_token,
    api_token::TokenCreate,
    storage::{initialize, migrations, Database, InitOptions},
};
use pikalot_protocol::{TaskErrorCode, TaskResult};
use std::{
    net::SocketAddr,
    sync::atomic::{AtomicI64, Ordering},
};
use tokio::task::JoinHandle;
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;

struct Fixture {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    hub: AgentHub,
    runner: TaskRunner,
    mcp: McpContext,
    router: Router,
    clock: Arc<AtomicI64>,
    stop: CancellationToken,
    task_worker: JoinHandle<()>,
    notify_worker: JoinHandle<()>,
}

impl Fixture {
    async fn new(enabled: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "localhost:8008",
                agent_tls: false,
                site_name: "fixture",
                admin_user: "admin",
                password: Some("fixture-password"),
            },
        )
        .unwrap();
        let db = Arc::new(Database::open(path).unwrap());
        db.write(|tx| {
            tx.execute_batch("INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'one',1,'one'),(2,'two',1,'two');")?;
            tx.execute("INSERT INTO sessions(token_hash,user_id,csrf_token,ip,expires_at) VALUES(?1,1,'csrf','127.0.0.1',?2)",
                (hash_token("fixture-session"),NOW+86_400_000))?;
            Ok(())
        }).await.unwrap();
        let clock = Arc::new(AtomicI64::new(NOW));
        let time = clock.clone();
        let now: account::Clock = Arc::new(move || time.load(Ordering::SeqCst));
        let hub = AgentHub::with_config(db.clone(), AgentConfig::default(), now.clone());
        let auth = AuthContext::with_clock(db.clone(), now).with_relays(hub.relays().clone());
        let stop = CancellationToken::new();
        let (notify, notify_worker) = Notifier::start(
            db.clone(),
            hub.clone(),
            Outbound::new().unwrap(),
            stop.clone(),
        );
        let (runner, task_worker) =
            TaskRunner::start(db.clone(), hub.clone(), notify, stop.clone())
                .await
                .unwrap();
        let mcp = McpContext::new(auth.clone(), hub.clone(), runner.clone(), enabled);
        let router = http::finish(
            mount(agent::mount(crate::service::api_tokens::mount(
                crate::service::system_settings::mount(http::routes()),
            ))),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(auth))
        .layer(Extension(mcp.clone()))
        .layer(Extension(hub.clone()))
        .layer(Extension(LocalPort(8008)))
        .layer(Extension(PortClosing(stop.clone())))
        .layer(Extension(
            pikalot_core::monitoring::MonitoringEvents::default(),
        ));
        Self {
            _dir: dir,
            db,
            hub,
            runner,
            mcp,
            router,
            clock,
            stop,
            task_worker,
            notify_worker,
        }
    }
    async fn token(&self, scopes: &[&str], nodes: &[i64]) -> (i64, String) {
        let token = api_token::create(
            &self.db,
            1,
            TokenCreate {
                name: "fixture".into(),
                scopes: scopes.iter().map(|s| (*s).into()).collect(),
                server_ids: nodes.to_vec(),
                expires_in_days: 1,
            },
            self.clock.load(Ordering::SeqCst),
        )
        .await
        .unwrap();
        (token.id, token.token)
    }
    async fn post(
        &self,
        token: &str,
        method: &str,
        params: Value,
    ) -> (StatusCode, Value, HeaderMap) {
        send(
            self.router.clone(),
            request(
                token,
                json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
            ),
        )
        .await
    }
    async fn call(&self, token: &str, name: &str, arguments: Value) -> Value {
        let (status, value, _) = self
            .post(
                token,
                "tools/call",
                json!({"name":name,"arguments":arguments}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        value
    }
    async fn audit_count(&self, n: i64) {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let count = self
                    .db
                    .read(|c| {
                        Ok(c.query_row("SELECT count(*) FROM mcp_audit", [], |r| {
                            r.get::<_, i64>(0)
                        })?)
                    })
                    .await
                    .unwrap();
                if count == n {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    async fn close(self) {
        self.mcp.stop();
        self.mcp.wait().await;
        self.hub.relays().stop();
        self.hub.relays().wait().await;
        self.runner.shutdown().await;
        self.stop.cancel();
        self.task_worker.await.unwrap();
        self.notify_worker.await.unwrap();
        drop(self.router);
        drop(self.mcp);
        drop(self.runner);
        drop(self.hub);
        Arc::into_inner(self.db).unwrap().close().await.unwrap();
    }
}
fn request(token: &str, body: Value) -> HttpRequest<Body> {
    HttpRequest::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "localhost:8008")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-11-25")
        .header("authorization", format!("Bearer {token}"))
        .extension(ConnectInfo("127.0.0.1:9001".parse::<SocketAddr>().unwrap()))
        .body(Body::from(body.to_string()))
        .unwrap()
}
async fn send(router: Router, request: HttpRequest<Body>) -> (StatusCode, Value, HeaderMap) {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
        headers,
    )
}
fn data(value: &Value) -> Value {
    serde_json::from_str(value["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}
fn rpc(method: &str) -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":method,"params":{}})
}

#[tokio::test]
async fn p5_mcp_requires_bearer_without_cookie_fallback_and_rejects_legacy_member() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:inventory:read"], &[]).await;
    let mut cookie = request(&token, rpc("ping"));
    cookie.headers_mut().remove(header::AUTHORIZATION);
    cookie.headers_mut().insert(
        header::COOKIE,
        "pikalot_session=fixture-session".parse().unwrap(),
    );
    assert_eq!(
        send(env.router.clone(), cookie).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut invalid = request("invalid", rpc("ping"));
    invalid.headers_mut().insert(
        header::COOKIE,
        "pikalot_session=fixture-session".parse().unwrap(),
    );
    assert_eq!(
        send(env.router.clone(), invalid).await.0,
        StatusCode::UNAUTHORIZED
    );
    env.close().await;

    let env = Fixture::new(true).await;
    let (id, token) = env.token(&["pikalot:*"], &[]).await;
    assert_eq!(env.post(&token, "ping", json!({})).await.0, StatusCode::OK);
    env.db
        .write(move |tx| {
            tx.execute_batch("INSERT INTO users(id,username,password_hash,role,agent_secret) VALUES(2,'legacy','fake','member','legacy');")?;
            assert_eq!(tx.execute("UPDATE api_tokens SET user_id=2 WHERE id=?1", [id])?, 1);
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        env.post(
            &token,
            "tools/call",
            json!({"name":"server.exec","arguments":{"server_id":1,"command":"echo fixture"}})
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_is_stateless_json_with_pinned_protocol_and_explicit_method_set() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:server:read"], &[1]).await;
    let (status,value,headers)=env.post(&token,"initialize",json!({
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}
    })).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["result"]["protocolVersion"], "2025-11-25");
    assert!(headers["content-type"]
        .to_str()
        .unwrap()
        .starts_with("application/json"));
    assert!(!headers.contains_key("mcp-session-id"));
    let (status, value, _) = env.post(&token, "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let names: Vec<_> = value["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"meta.whoami"));
    assert!(names.contains(&"server.get"));
    assert!(!names.contains(&"server.exec"));
    let mut initialized = request(
        &token,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );
    initialized.headers_mut().remove("mcp-protocol-version");
    assert_eq!(
        send(env.router.clone(), initialized).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        env.post(&token, "resources/list", json!({})).await.1["error"]["code"],
        -32601
    );
    for method in [Method::GET, Method::DELETE] {
        let mut request = request(&token, rpc("ping"));
        *request.method_mut() = method;
        assert_eq!(
            send(env.router.clone(), request).await.0,
            StatusCode::METHOD_NOT_ALLOWED
        );
    }
    env.mcp.set_enabled(false);
    assert_eq!(
        env.post(&token, "ping", json!({})).await.1["error"]["code"],
        -32002
    );
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_validates_dynamic_host_and_effective_same_origin() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:server:read"], &[]).await;
    env.db
        .write(|tx| {
            tx.execute(
                "UPDATE settings SET value='[\"panel.example\"]' WHERE key='reserved_hosts'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    for (host, origin, status) in [
        ("panel.example:8008", None, StatusCode::OK),
        (
            "PANEL.example:8008",
            Some("http://panel.example:8008"),
            StatusCode::OK,
        ),
        (
            "panel.example:8008",
            Some("http://panel.example"),
            StatusCode::FORBIDDEN,
        ),
        (
            "panel.example:8008",
            Some("https://panel.example:8008"),
            StatusCode::FORBIDDEN,
        ),
        ("unlisted.example:8008", None, StatusCode::FORBIDDEN),
        ("localhost:8008", Some("null"), StatusCode::FORBIDDEN),
    ] {
        let mut request = request(&token, rpc("ping"));
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        if let Some(origin) = origin {
            request
                .headers_mut()
                .insert(header::ORIGIN, origin.parse().unwrap());
        }
        assert_eq!(
            send(env.router.clone(), request).await.0,
            status,
            "{host} {origin:?}"
        );
    }
    let mut duplicate = request(&token, rpc("ping"));
    duplicate
        .headers_mut()
        .append(header::HOST, "localhost:8008".parse().unwrap());
    assert_eq!(
        send(env.router.clone(), duplicate).await.0,
        StatusCode::FORBIDDEN
    );
    env.db
        .write(|tx| {
            tx.execute(
                "UPDATE settings SET value='[]' WHERE key='reserved_hosts'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let mut removed = request(&token, rpc("ping"));
    removed
        .headers_mut()
        .insert(header::HOST, "panel.example:8008".parse().unwrap());
    assert_eq!(
        send(env.router.clone(), removed).await.0,
        StatusCode::FORBIDDEN
    );
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_enforces_second_minute_and_global_inflight_limits() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:server:read"], &[]).await;
    for second in 0..12 {
        env.clock.store(NOW + second * 1000, Ordering::SeqCst);
        for _ in 0..10 {
            assert_eq!(env.post(&token, "ping", json!({})).await.0, StatusCode::OK);
        }
        if second == 0 {
            let (status, value, _) = env.post(&token, "ping", json!({})).await;
            assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(value["error"]["code"], -32029);
        }
    }
    env.clock.store(NOW + 12_000, Ordering::SeqCst);
    assert_eq!(
        env.post(&token, "ping", json!({})).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    env.clock.store(NOW + 60_000, Ordering::SeqCst);
    assert_eq!(env.post(&token, "ping", json!({})).await.0, StatusCode::OK);
    let permits = env
        .mcp
        .0
        .slots
        .acquire_many(MAX_INFLIGHT as u32)
        .await
        .unwrap();
    assert_eq!(
        env.post(&token, "ping", json!({})).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    drop(permits);
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_node_tools_scope_filter_fields_and_audit_never_include_argument_secrets() {
    let env = Fixture::new(true).await;
    let (_, inventory) = env.token(&["pikalot:inventory:read"], &[1]).await;
    let (_, read) = env.token(&["pikalot:server:read"], &[1]).await;
    let who = data(&env.call(&read, "meta.whoami", json!({})).await);
    assert_eq!(who["role"], "admin");
    assert_eq!(who["server_ids"], json!([1]));
    assert_eq!(
        data(&env.call(&inventory, "server.list", json!({})).await),
        json!([{"id":1,"name":"one","online":false}])
    );
    let got = data(&env.call(&read, "server.get", json!({"server_id":1})).await);
    assert_eq!(got["uuid"], "one");
    assert!(got.get("private_note").is_some());
    assert!(got.get("agent_secret").is_none());
    assert!(got.get("token_hash").is_none());
    assert_eq!(
        data(&env.call(&read, "server.get", json!({"server_id":2})).await)["code"],
        "NOT_FOUND"
    );
    let failed = env
        .call(
            &read,
            "server.exec",
            json!({"server_id":1,"command":"fake-private-secret"}),
        )
        .await;
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(data(&failed)["code"], "FORBIDDEN");
    let unknown = env
        .call(
            &read,
            "unknown-private-value",
            json!({"content":"fake-file-secret"}),
        )
        .await;
    assert_eq!(unknown["result"]["isError"], true);
    env.audit_count(6).await;
    env.db.read(|c|{
        let mut stmt=c.prepare("SELECT tool,args_summary,args_sha256,error_message,result FROM mcp_audit ORDER BY id")?;
        let rows=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,String>(4)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for row in &rows {
            let text=format!("{row:?}");
            assert!(!text.contains("fake-private-secret"));assert!(!text.contains("fake-file-secret"));
            assert!(!text.contains("unknown-private-value"));assert_eq!(row.2.len(),64);
            assert!(row.1.chars().count()<=512);
        }
        assert_eq!(rows[4].4,"error");assert_eq!(rows[5].0,"unknown");Ok(())
    }).await.unwrap();
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_exec_reports_offline_disabled_and_lossy_bounded_output() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:server:exec"], &[1]).await;
    assert_eq!(
        data(
            &env.call(
                &token,
                "server.exec",
                json!({"server_id":1,"command":"echo fake"})
            )
            .await
        )["code"],
        "NODE_OFFLINE"
    );
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    for disabled in [false, true] {
        let operation = env.call(
            &token,
            "server.exec",
            json!({"server_id":1,"command":"echo fixture"}),
        );
        tokio::pin!(operation);
        let task = tokio::select! {
            task=peer.next()=>task,
            value=&mut operation=>panic!("execution must wait for node: {value}"),
        };
        assert_eq!(task.command, "echo fixture");
        peer.reply(if disabled {
            TaskResult {
                run_id: task.run_id,
                error_code: Some(TaskErrorCode::TaskErrorDisabled as i32),
                error: Some("disabled".into()),
                ..Default::default()
            }
        } else {
            TaskResult {
                run_id: task.run_id,
                success: true,
                exit_code: Some(0),
                output: b"output-\xff".to_vec(),
                truncated: true,
                duration_ms: 19,
                ..Default::default()
            }
        });
        let value = operation.await;
        let output = data(&value);
        assert_eq!(value["result"]["isError"], disabled);
        assert_eq!(output["success"], !disabled);
        if !disabled {
            assert_eq!(output["output"], "output-�");
            assert_eq!(output["duration_ms"], 19);
            assert_eq!(output["truncated"], true);
        }
    }
    env.audit_count(3).await;
    let summaries = env
        .db
        .read(|c| {
            let mut stmt = c.prepare("SELECT args_summary FROM mcp_audit")?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.join(""))
        })
        .await
        .unwrap();
    assert!(!summaries.contains("output-"));
    assert!(!summaries.contains("echo fixture"));
    drop(peer);
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_cancel_disable_revoke_expiry_and_shutdown_write_audit_and_release_waiters() {
    for cause in ["cancel", "disable", "revoke", "expire", "shutdown"] {
        let env = Fixture::new(true).await;
        let (token_id, token) = env.token(&["pikalot:server:exec"], &[1]).await;
        let mut peer = TaskTestPeer::connect(&env.hub, 1);
        let operation = tokio::spawn(send(
            env.router.clone(),
            request(
                &token,
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"server.exec","arguments":{"server_id":1,"command":"echo fixture"}}}),
            ),
        ));
        let _task = peer.next().await;
        match cause {
            "cancel" => operation.abort(),
            "disable" => env.mcp.set_enabled(false),
            "revoke" => {
                env.db
                    .write(move |tx| {
                        tx.execute("DELETE FROM api_tokens WHERE id=?1", [token_id])?;
                        Ok(())
                    })
                    .await
                    .unwrap();
                env.mcp.revoke_token(token_id);
            }
            "expire" => env.clock.store(NOW + 86_400_000, Ordering::SeqCst),
            "shutdown" => env.mcp.stop(),
            _ => unreachable!(),
        }
        let response = tokio::time::timeout(Duration::from_secs(3), operation)
            .await
            .unwrap();
        if cause == "cancel" {
            assert!(response.unwrap_err().is_cancelled());
        } else {
            assert_eq!(response.unwrap().1["result"]["isError"], true, "{cause}");
        }
        env.audit_count(1).await;
        env.db
            .read(|c| {
                assert_eq!(
                    c.query_row("SELECT result FROM mcp_audit", [], |r| r
                        .get::<_, String>(0))?,
                    "error"
                );
                Ok(())
            })
            .await
            .unwrap();
        drop(peer);
        env.close().await;
    }
}

mod admission;
mod files;
