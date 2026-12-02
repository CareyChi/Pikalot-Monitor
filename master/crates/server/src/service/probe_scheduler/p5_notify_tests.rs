use super::*;
use crate::service::{
    agent::{AgentConfig, TaskTestPeer},
    monitor_notify::MonitorNotify,
    notify::Notifier,
    outbound::Outbound,
    task_runner::TaskRunner,
};
use axum::{extract::Json, http::StatusCode, routing::post, Router};
use pikalot_core::{
    monitoring::{ServiceConfig, ServiceWrite},
    storage::{initialize, migrations, InitOptions},
};
use pikalot_protocol::{probe_result::Certificate as WireCertificate, TaskResult};
use serde_json::Value;
use tokio::{net::TcpListener, time::timeout};

const NOW: i64 = 1_700_000_000_000;
const DAY: i64 = 86_400_000;

struct Fixture {
    _dir: tempfile::TempDir,
    database: Arc<Database>,
    scheduler: Scheduler,
    peer: TaskTestPeer,
    service_id: i64,
    next: u64,
    messages: mpsc::Receiver<String>,
    stop: CancellationToken,
    workers: Vec<JoinHandle<()>>,
}

impl Fixture {
    async fn new(avg: u64, trigger: bool, latency: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("monitor-notifications.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "localhost:8008",
                agent_tls: false,
                site_name: "fixture",
                admin_user: "admin",
                password: Some("fake-password"),
            },
        )
        .unwrap();
        let database = Arc::new(Database::open(path).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/notify", listener.local_addr().unwrap());
        let (sender, messages) = mpsc::channel::<String>(16);
        let stop = CancellationToken::new();
        let http_stop = stop.clone();
        let http = tokio::spawn(async move {
            let app = Router::new().route(
                "/notify",
                post(move |Json(value): Json<Value>| {
                    let sender = sender.clone();
                    async move {
                        sender
                            .send(value["message"].as_str().unwrap().to_owned())
                            .await
                            .unwrap();
                        StatusCode::NO_CONTENT
                    }
                }),
            );
            axum::serve(listener, app)
                .with_graceful_shutdown(http_stop.cancelled_owned())
                .await
                .unwrap();
        });
        database.write(move |tx| {
            tx.execute_batch(
                "UPDATE settings SET value='\"en\"' WHERE key='language';
                 INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'node-1',1,'node-1');
                 INSERT INTO notification_groups(id,owner_id,name,created_at,updated_at) VALUES(1,1,'group',0,0);
                 INSERT INTO tasks(id,owner_id,name,type,command,cover,created_at,updated_at)
                 VALUES(1,1,'failure','trigger','fake command','alert_node',0,0);"
            )?;
            tx.execute("INSERT INTO notifications(id,owner_id,name,url,method,content_type,body,created_at,updated_at)
                VALUES(1,1,'sink',?1,'POST','json','{\"message\":\"#PIKALOT#\"}',0,0)",[url])?;
            tx.execute("INSERT INTO notification_group_members(group_id,notification_id) VALUES(1,1)",[])?;
            Ok(())
        }).await.unwrap();
        let hub = AgentHub::with_config(database.clone(), AgentConfig::default(), Arc::new(|| NOW));
        let peer = TaskTestPeer::connect(&hub, 1);
        let conn_id = hub.active_connection_info(1).unwrap().0;
        let (notifier, notify_worker) = Notifier::start(
            database.clone(),
            hub.clone(),
            Outbound::new().unwrap(),
            stop.clone(),
        );
        let (tasks, task_worker) = TaskRunner::start(
            database.clone(),
            hub.clone(),
            notifier.clone(),
            stop.clone(),
        )
        .await
        .unwrap();
        let config = ServiceConfig {
            name: "website".into(),
            target: "https://example.invalid/".into(),
            cover: "include".into(),
            server_ids: vec![1],
            notification_group_id: Some(1),
            notify_failure: true,
            notify_latency: latency,
            max_latency_ms: 50,
            enable_trigger_tasks: trigger,
            failure_task_ids: if trigger { vec![1] } else { vec![] },
            ..ServiceConfig::default()
        };
        let saved = monitoring::save(
            &database,
            &MonitoringEvents::default(),
            ServiceWrite::Create { owner_id: 1 },
            config,
            NOW,
        )
        .await
        .unwrap();
        let service_id = saved.id;
        let slot = ProbeSlot {
            conn_id,
            config: ScheduledProbe {
                service_id,
                kind: "http".into(),
                target: "https://example.invalid/".into(),
                interval_secs: 30,
                large_packet: false,
                packet_size: None,
            },
            phase: (0, 1),
            due: Duration::ZERO,
            retrying: false,
            pending: VecDeque::new(),
        };
        let scheduler = Scheduler {
            database: database.clone(),
            hub,
            avg_ping_count: avg,
            epoch: Instant::now(),
            nodes: BTreeMap::new(),
            slots: BTreeMap::from([((service_id, 1), slot)]),
            history: BTreeMap::new(),
            last_sent: BTreeMap::new(),
            deadlines: BTreeSet::new(),
            notifications: Some(MonitorNotify::new(notifier, tasks)),
        };
        Self {
            _dir: dir,
            database,
            scheduler,
            peer,
            service_id,
            next: 1,
            messages,
            stop,
            workers: vec![http, notify_worker, task_worker],
        }
    }

    async fn result(
        &mut self,
        success: bool,
        latency: Option<f64>,
        certificate: Option<WireCertificate>,
    ) {
        let task_id = self.next;
        self.next += 1;
        let slot = self.scheduler.slots.get_mut(&(self.service_id, 1)).unwrap();
        slot.pending.push_back((task_id, Duration::from_secs(60)));
        let result = ReceivedProbe {
            node_id: 1,
            conn_id: slot.conn_id,
            received_at: NOW + task_id as i64,
            received_instant: Instant::now(),
            result: ProbeResult {
                task_id,
                service_id: self.service_id as u64,
                success,
                latency_ms: latency,
                error: if success {
                    String::new()
                } else {
                    "HTTP 503".into()
                },
                certificate,
                large_packet_used: false,
            },
        };
        self.scheduler.accept(result).await;
    }

    async fn message(&mut self) -> String {
        timeout(Duration::from_secs(2), self.messages.recv())
            .await
            .unwrap()
            .unwrap()
    }

    async fn records(&self) -> Vec<(f64, f64)> {
        self.database
            .read(|connection| {
                let mut statement =
                    connection.prepare("SELECT latency_ms, packet_loss FROM probe_records ORDER BY ts")?;
                let rows = statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<(f64, f64)>>>()?;
                Ok(rows)
            })
            .await
            .unwrap()
    }

    async fn close(self) {
        self.stop.cancel();
        for worker in self.workers {
            timeout(Duration::from_secs(2), worker)
                .await
                .unwrap()
                .unwrap();
        }
        self.scheduler.hub.shutdown().await;
    }
}

#[tokio::test]
async fn p5_monitor_scheduler_notifies_raw_failures_and_triggers_before_latency_average_is_complete(
) {
    let mut f = Fixture::new(2, true, true).await;
    f.result(false, None, None).await;
    let message = f.message().await;
    assert!(
        message.contains("[Monitor]") && message.contains("failed") && message.contains("HTTP 503")
    );
    assert!(f.records().await.is_empty());
    let task = f.peer.next().await;
    assert_eq!(task.command, "fake command");
    f.peer.reply(TaskResult {
        run_id: task.run_id,
        success: true,
        exit_code: Some(0),
        output: vec![],
        truncated: false,
        duration_ms: 1,
        error_code: None,
        error: None,
    });
    f.result(true, Some(100.0), None).await;
    assert_eq!(f.records().await, vec![(100.0, 50.0)]);
    f.result(true, Some(200.0), None).await;
    assert_eq!(f.records().await, vec![(100.0, 50.0)]);
    f.result(true, Some(200.0), None).await;
    assert_eq!(f.records().await, vec![(100.0, 50.0), (200.0, 0.0)]);
    let message = f.message().await;
    assert!(
        message.contains("[Latency]") && message.contains("200 ms") && message.contains("50 ms")
    );
    assert!(timeout(Duration::from_millis(100), f.messages.recv())
        .await
        .is_err());
    f.close().await;
}

fn certificate(issuer: &str, not_after: i64, verified: Option<bool>) -> WireCertificate {
    WireCertificate {
        issuer: issuer.into(),
        not_after: not_after as u64,
        sha256: "a".repeat(64),
        verified,
    }
}

#[tokio::test]
async fn p5_monitor_scheduler_keeps_unverified_out_of_baseline_and_ignores_stale_config_results() {
    let mut f = Fixture::new(100, false, false).await;
    let end = NOW + 30 * DAY;
    f.result(true, Some(1.0), Some(certificate("absent", end, None)))
        .await;
    f.result(
        true,
        Some(1.0),
        Some(certificate("trusted", end + DAY, Some(true))),
    )
    .await;
    f.result(
        true,
        Some(1.0),
        Some(certificate("untrusted", end + 2 * DAY, Some(false))),
    )
    .await;
    f.result(
        false,
        None,
        Some(certificate("changed", end + 3 * DAY, Some(true))),
    )
    .await;
    let messages = [f.message().await, f.message().await];
    assert!(messages
        .iter()
        .any(|message| message.contains("[Monitor]") && message.contains("HTTP 503")));
    assert!(messages
        .iter()
        .any(|message| message.contains("[Certificate]")
            && message.contains("trusted")
            && message.contains("changed")
            && !message.contains("untrusted")));
    assert!(f.records().await.is_empty());
    let mut services = monitoring::list(&f.database, None).await.unwrap();
    assert_eq!(services[0].certificate.as_ref().unwrap().issuer, "changed");
    let mut config = services.remove(0).config;
    config.target = "https://different.invalid/".into();
    monitoring::save(
        &f.database,
        &MonitoringEvents::default(),
        ServiceWrite::Replace {
            id: f.service_id,
            scope: None,
        },
        config,
        NOW + 10,
    )
    .await
    .unwrap();
    f.result(
        true,
        Some(1.0),
        Some(certificate("must ignore", end + 4 * DAY, Some(true))),
    )
    .await;
    assert!(monitoring::list(&f.database, None).await.unwrap()[0]
        .certificate
        .is_none());
    assert!(timeout(Duration::from_millis(100), f.messages.recv())
        .await
        .is_err());
    f.close().await;
}
