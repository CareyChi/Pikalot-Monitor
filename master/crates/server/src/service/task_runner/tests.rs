use super::*;
use crate::service::{
    account::{self, AuthContext},
    agent::{AgentConfig, TaskTestPeer},
    http::{self, ClientIps, IpSource},
    outbound::Outbound,
    task_api,
};
use axum::{
    body::{to_bytes, Body},
    extract::{ConnectInfo, Extension},
    http::{Request, StatusCode},
    Router,
};
use pikalot_core::{
    account::hash_token,
    api_token::{self, TokenCreate},
    storage::{initialize, migrations, InitOptions},
    task::TaskConfig,
};
use pikalot_protocol::TaskResult;
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    sync::atomic::{AtomicI64, Ordering},
};
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;

struct Fixture {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    hub: AgentHub,
    runner: TaskRunner,
    router: Router,
    clock: Arc<AtomicI64>,
    stop: CancellationToken,
    worker: JoinHandle<()>,
    notifier: JoinHandle<()>,
    initial: Option<i64>,
}
impl Fixture {
    async fn new(initial: Option<TaskConfig>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.db");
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
            tx.execute_batch("INSERT INTO nodes(id,uuid,owner_id,name) VALUES
                (1,'node-one',1,'one'),(2,'node-two',1,'two');")?;
            tx.execute("INSERT INTO sessions(token_hash,user_id,csrf_token,ip,expires_at) VALUES(?1,1,'csrf','127.0.0.1',?2)",
                (hash_token("fixture-session"), NOW + 86_400_000))?;
            Ok(())
        }).await.unwrap();
        let initial = match initial {
            Some(config) => Some(
                task::save(
                    &db,
                    &TaskChanges::default(),
                    1,
                    None,
                    NodeAccess::All,
                    config,
                    NOW,
                )
                .await
                .unwrap()
                .id,
            ),
            None => None,
        };
        let clock = Arc::new(AtomicI64::new(NOW));
        let time = clock.clone();
        let now: account::Clock = Arc::new(move || time.load(Ordering::SeqCst));
        let hub = AgentHub::with_config(db.clone(), AgentConfig::default(), now.clone());
        let auth = AuthContext::with_clock(db.clone(), now);
        let stop = CancellationToken::new();
        let (notifier, notify_worker) = Notifier::start(
            db.clone(),
            hub.clone(),
            Outbound::new().unwrap(),
            stop.clone(),
        );
        let (runner, worker) = TaskRunner::start(db.clone(), hub.clone(), notifier, stop.clone())
            .await
            .unwrap();
        let router = http::finish(
            task_api::mount(http::routes()),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(auth))
        .layer(Extension(runner.clone()));
        Self {
            _dir: dir,
            db,
            hub,
            runner,
            router,
            clock,
            stop,
            worker,
            notifier: notify_worker,
            initial,
        }
    }
    async fn save(&self, config: TaskConfig) -> Task {
        task::save(
            &self.db,
            self.runner.changes(),
            1,
            None,
            NodeAccess::All,
            config,
            NOW,
        )
        .await
        .unwrap()
    }
    async fn request(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        request = match token {
            Some(token) => request.header("authorization", format!("Bearer {token}")),
            None => request
                .header("cookie", "pikalot_session=fixture-session")
                .header("x-csrf-token", "csrf"),
        };
        let request = request
            .extension(ConnectInfo("127.0.0.1:9001".parse::<SocketAddr>().unwrap()))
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
    async fn token(&self, scopes: &[&str], nodes: &[i64]) -> String {
        api_token::create(
            &self.db,
            1,
            TokenCreate {
                name: "fixture".into(),
                scopes: scopes.iter().map(|s| (*s).into()).collect(),
                server_ids: nodes.to_vec(),
                expires_in_days: 1,
            },
            NOW,
        )
        .await
        .unwrap()
        .token
    }
    async fn wait_result(&self, id: i64, at: i64, success: bool) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let task = task::get(&self.db, id, NodeAccess::All).await.unwrap();
                if task.last_run_at == Some(at) && task.last_success == Some(success) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    async fn close(self) {
        self.runner.shutdown().await;
        self.stop.cancel();
        self.worker.await.unwrap();
        self.notifier.await.unwrap();
        drop(self.router);
        drop(self.runner);
        drop(self.hub);
        Arc::into_inner(self.db).unwrap().close().await.unwrap();
    }
}
fn config() -> TaskConfig {
    TaskConfig {
        name: "fixture".into(),
        kind: "trigger".into(),
        command: "echo fixture".into(),
        server_ids: vec![1],
        ..Default::default()
    }
}
fn completed(run_id: u64, success: bool) -> TaskResult {
    TaskResult {
        run_id,
        success,
        exit_code: Some(if success { 0 } else { 1 }),
        output: b"private-command-output".to_vec(),
        truncated: false,
        duration_ms: 1,
        error_code: None,
        error: None,
    }
}

#[test]
fn schedules_preserve_unchanged_cron_recalculate_edits_and_do_not_catch_up() {
    let mut task = Task {
        id: 1,
        owner_id: 1,
        created_at: NOW,
        updated_at: NOW,
        last_run_at: None,
        last_success: None,
        config: TaskConfig {
            kind: "cron".into(),
            schedule: Some("* * * * * *".into()),
            ..config()
        },
    };
    let mut current = schedules(&[task.clone()], &mut BTreeMap::new(), NOW);
    assert_eq!(current[&1].next, Some(NOW + 1000));
    task.config.name = "renamed".into();
    current = schedules(&[task.clone()], &mut current, NOW + 400);
    assert_eq!(current[&1].next, Some(NOW + 1000));
    assert_eq!(due(&mut current, NOW + 5000), vec![1]);
    assert_eq!(current[&1].next, Some(NOW + 6000));
    assert!(due(&mut current, NOW + 5000).is_empty());
    task.config.schedule = Some("*/10 * * * * *".into());
    current = schedules(&[task.clone()], &mut current, NOW + 5000);
    assert_eq!(current[&1].next, Some(NOW + 10_000));
    task.config.kind = "trigger".into();
    task.config.schedule = None;
    assert!(schedules(&[task], &mut current, NOW).is_empty());
}

#[tokio::test]
async fn p5_task_scheduler_loads_at_start_and_records_offline_execution() {
    let env = Fixture::new(Some(TaskConfig {
        kind: "cron".into(),
        schedule: Some("* * * * * *".into()),
        ..config()
    }))
    .await;
    let id = env.initial.unwrap();
    assert_eq!(
        task::get(&env.db, id, NodeAccess::All)
            .await
            .unwrap()
            .last_run_at,
        None
    );
    env.clock.store(NOW + 1000, Ordering::SeqCst);
    env.wait_result(id, NOW + 1000, false).await;
    env.close().await;
}

#[tokio::test]
async fn p5_task_runner_allows_overlap_and_last_arrival_wins_without_output_storage() {
    let env = Fixture::new(None).await;
    let task = env
        .save(TaskConfig {
            server_ids: vec![1, 2],
            ..config()
        })
        .await;
    let mut one = TaskTestPeer::connect(&env.hub, 1);
    let mut two = TaskTestPeer::connect(&env.hub, 2);
    env.runner
        .run_manually(task.id, NodeAccess::All)
        .await
        .unwrap();
    let first_one = one.next().await;
    let first_two = two.next().await;
    env.clock.store(NOW + 10, Ordering::SeqCst);
    env.runner
        .run_manually(task.id, NodeAccess::All)
        .await
        .unwrap();
    let second_one = one.next().await;
    let second_two = two.next().await;
    let ids: HashSet<_> = [
        first_one.run_id,
        first_two.run_id,
        second_one.run_id,
        second_two.run_id,
    ]
    .into_iter()
    .collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(first_one.command, "echo fixture");
    one.reply(completed(first_one.run_id, false));
    one.reply(completed(second_one.run_id, true));
    two.reply(completed(second_two.run_id, false));
    two.reply(completed(first_two.run_id, true));
    env.wait_result(task.id, NOW, true).await;
    env.runner.shutdown().await;
    assert_eq!(
        task::get(&env.db, task.id, NodeAccess::All)
            .await
            .unwrap()
            .last_run_at,
        Some(NOW)
    );
    let dump = serde_json::to_string(&task::list(&env.db, NodeAccess::All).await.unwrap()).unwrap();
    assert!(!dump.contains("private-command-output"));
    let columns = env
        .db
        .read(|c| {
            Ok(c.prepare("PRAGMA table_info(tasks)")?
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap();
    assert!(!columns.iter().any(|name| name.contains("output")));
    drop(one);
    drop(two);
    env.close().await;
}

#[tokio::test]
async fn p5_task_trigger_disabled_result_and_shutdown_release_waiters() {
    let env = Fixture::new(None).await;
    let saved = env
        .save(TaskConfig {
            cover: "alert_node".into(),
            server_ids: vec![],
            ..config()
        })
        .await;
    let mut peer = TaskTestPeer::connect(&env.hub, 2);
    env.runner.trigger(vec![saved.id, saved.id], 2);
    let request = peer.next().await;
    peer.reply(TaskResult {
        run_id: request.run_id,
        error_code: Some(1),
        error: Some("fixture disabled".into()),
        ..Default::default()
    });
    env.wait_result(saved.id, NOW, false).await;
    env.runner.trigger(vec![saved.id], 2);
    let _pending = peer.next().await;
    tokio::time::timeout(Duration::from_secs(1), env.runner.shutdown())
        .await
        .unwrap();
    assert!(env.runner.0.jobs.is_empty());
    drop(peer);
    env.close().await;
}

#[tokio::test]
async fn p5_task_result_order_ignores_late_writes_and_deleted_tasks() {
    let env = Fixture::new(None).await;
    let task = env.save(config()).await;
    env.runner
        .record(
            &task,
            Target {
                id: 1,
                name: "one".into(),
            },
            TaskCompletion {
                dispatched_at: NOW + 2,
                sequence: 2,
                result: Ok(completed(2, true)),
            },
        )
        .await;
    env.runner
        .record(
            &task,
            Target {
                id: 1,
                name: "one".into(),
            },
            TaskCompletion {
                dispatched_at: NOW + 1,
                sequence: 1,
                result: Ok(completed(1, false)),
            },
        )
        .await;
    env.wait_result(task.id, NOW + 2, true).await;
    task::delete(
        &env.db,
        env.runner.changes(),
        NodeAccess::All,
        vec![task.id],
    )
    .await
    .unwrap();
    env.runner
        .record(
            &task,
            Target {
                id: 1,
                name: "one".into(),
            },
            TaskCompletion {
                dispatched_at: NOW + 3,
                sequence: 3,
                result: Ok(completed(3, false)),
            },
        )
        .await;
    assert!(!env
        .runner
        .0
        .last_sequence
        .lock()
        .await
        .contains_key(&task.id));
    env.close().await;
}

#[tokio::test]
async fn p5_task_api_enforces_crud_contract_and_token_node_scope() {
    let env = Fixture::new(None).await;
    let token = env
        .token(
            &[
                "pikalot:cron:read",
                "pikalot:cron:write",
                "pikalot:cron:delete",
            ],
            &[1],
        )
        .await;
    let other = env
        .save(TaskConfig {
            server_ids: vec![2],
            ..config()
        })
        .await;
    let body = serde_json::to_value(config()).unwrap();
    let (status, data) = env
        .request("POST", "/api/v1/tasks", Some(&token), body.clone())
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = data["data"]["id"].as_i64().unwrap();
    assert!(data["data"]["last_run_at"].is_null());
    let (status, list) = env
        .request("GET", "/api/v1/tasks", Some(&token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    let mut invalid = body.clone();
    invalid["server_ids"] = json!([2]);
    assert_eq!(
        env.request("PUT", &format!("/api/v1/tasks/{id}"), Some(&token), invalid)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        env.request(
            "PUT",
            &format!("/api/v1/tasks/{}", other.id),
            Some(&token),
            body.clone()
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        env.request(
            "POST",
            &format!("/api/v1/tasks/{id}/run"),
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        env.request(
            "POST",
            "/api/v1/tasks/batch-delete",
            Some(&token),
            json!({"ids":[id,other.id]})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert!(task::get(&env.db, id, NodeAccess::All).await.is_ok());
    assert_eq!(
        env.request(
            "POST",
            "/api/v1/tasks/batch-delete",
            Some(&token),
            json!({"ids":[id]})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (status, errors) = env
        .request(
            "POST",
            "/api/v1/tasks",
            None,
            json!({"name":"fixture","command":"true","schedule":"* * * * *"}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(errors["error"]["fields"]["schedule"].is_string());
    env.close().await;
}

#[tokio::test]
async fn p5_task_api_run_is_202_alert_node_conflicts_and_referenced_delete_is_409() {
    let env = Fixture::new(None).await;
    let task = env.save(config()).await;
    let exec = env.token(&["pikalot:cron:exec"], &[1]).await;
    let (status, body) = env
        .request(
            "POST",
            &format!("/api/v1/tasks/{}/run", task.id),
            Some(&exec),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(body.is_null());
    env.wait_result(task.id, NOW, false).await;
    let alert = env
        .save(TaskConfig {
            cover: "alert_node".into(),
            server_ids: vec![],
            ..config()
        })
        .await;
    assert_eq!(
        env.request(
            "POST",
            &format!("/api/v1/tasks/{}/run", alert.id),
            None,
            Value::Null
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let id = task.id;
    env.db.write(move|tx|{
        tx.execute("INSERT INTO alert_rules(owner_id,name,rules,failure_task_ids,created_at,updated_at) VALUES(1,'fixture','[]',?1,0,0)",
            [format!("[{id}]")])?;
        Ok(())
    }).await.unwrap();
    assert_eq!(
        env.request(
            "POST",
            "/api/v1/tasks/batch-delete",
            None,
            json!({"ids":[task.id]})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    env.close().await;
}

#[tokio::test]
async fn p5_task_notifications_follow_success_switch_and_preserve_failure_output_in_memory() {
    use pikalot_core::notification::{self, GroupConfig, NotificationConfig};
    let env = Fixture::new(None).await;
    env.db
        .write(|tx| {
            tx.execute(
                "UPDATE settings SET value='\"en\"' WHERE key='language'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let (sent, mut messages) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let stop_http = CancellationToken::new();
    let serve_stop = stop_http.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route(
                "/notify",
                axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
                    let sent = sent.clone();
                    async move {
                        sent.send(body).unwrap();
                        StatusCode::OK
                    }
                }),
            ),
        )
        .with_graceful_shutdown(serve_stop.cancelled_owned())
        .await
        .unwrap();
    });
    let notification = notification::save_notification(
        &env.db,
        None,
        1,
        NotificationConfig {
            name: "task-notice".into(),
            url: format!("http://{address}/notify"),
            method: "POST".into(),
            body: json!({"text":"#PIKALOT#"}).to_string(),
            ..Default::default()
        },
        NOW,
    )
    .await
    .unwrap();
    let group = notification::save_group(
        &env.db,
        None,
        1,
        GroupConfig {
            name: "task-notices".into(),
            notification_ids: vec![notification.id],
        },
        NOW,
    )
    .await
    .unwrap();
    let mut peer = TaskTestPeer::connect(&env.hub, 1);
    for (name, success, notify_success) in [
        ("quiet-success", true, false),
        ("announced-success", true, true),
        ("announced-failure", false, false),
    ] {
        let saved = env
            .save(TaskConfig {
                name: name.into(),
                notification_group_id: Some(group.id),
                notify_success,
                ..config()
            })
            .await;
        env.runner
            .run_manually(saved.id, NodeAccess::All)
            .await
            .unwrap();
        let request = peer.next().await;
        peer.reply(TaskResult {
            exit_code: success.then_some(0),
            error_code: (!success)
                .then_some(pikalot_protocol::TaskErrorCode::TaskErrorFailed as i32),
            output: if success {
                b"notification-only-output".to_vec()
            } else {
                b"invalid-utf8-\xff-output".to_vec()
            },
            error: (!success).then(|| "fixture execution error".into()),
            ..completed(request.run_id, success)
        });
        env.wait_result(saved.id, NOW, success).await;
        if success && !notify_success {
            assert!(
                tokio::time::timeout(Duration::from_millis(100), messages.recv())
                    .await
                    .is_err()
            );
        } else {
            let message = tokio::time::timeout(Duration::from_secs(3), messages.recv())
                .await
                .unwrap()
                .unwrap();
            let text = message["text"].as_str().unwrap();
            assert!(text.contains(name));
            if success {
                assert!(text.contains("succeeded"));
                assert!(text.contains("notification-only-output"));
            } else {
                assert!(text.contains("failed"));
                assert!(text.contains("invalid-utf8-�-output"));
                assert!(text.contains("fixture execution error"));
            }
        }
    }
    env.runner.shutdown().await;
    assert!(messages.try_recv().is_err());
    let tasks =
        serde_json::to_string(&task::list(&env.db, NodeAccess::All).await.unwrap()).unwrap();
    assert!(!tasks.contains("notification-only-output"));
    assert!(!tasks.contains("invalid-utf8"));
    assert!(!tasks.contains("fixture execution error"));
    drop(peer);
    env.close().await;
    stop_http.cancel();
    server.await.unwrap();
}
