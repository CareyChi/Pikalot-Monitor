use super::*;
use crate::service::{
    agent::{AgentConfig, TaskTestPeer},
    outbound::Outbound,
    traffic::CYCLE_TOTAL_SQL,
};
use pikalot_core::{
    alert::{AlertConfig, AlertState},
    api_token::NodeAccess,
    node::NodeMetrics,
    storage::migrations,
    transfer::{hour_bucket_start, HOUR_MS},
};
use rusqlite::params;
use serde_json::json;
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::time::timeout;

const NOW: i64 = 1_700_000_000_000;

fn condition(kind: &str, duration: u32) -> Condition {
    Condition {
        kind: kind.into(),
        duration,
        max: 80.0,
        cover: "only".into(),
        servers: BTreeMap::from([(1, true)]),
        ..Condition::default()
    }
}

fn metrics(cpu: f64) -> NodeMetrics {
    serde_json::from_value(json!({
        "cpu":cpu,"mem_used":512,"swap_used":256,"disk_used":1024,
        "net_up_speed":20.0,"net_down_speed":10.0,
        "net_up_total":200,"net_down_total":100,"uptime":1,"boot_time":1,
        "load1":0.5,"load5":1.0,"load15":1.5,"tcp_count":3,"udp_count":4,
        "process_count":5,"temperature":60.0
    }))
    .unwrap()
}

fn sample() -> Sample {
    Sample { context: NodeContext {
        id:1,name:"one".into(),ipv4:Some("192.0.2.1".into()),ipv6:None,
        host:Some(serde_json::from_value(json!({
            "platform":"linux","platform_version":"fixture","arch":"x86_64","cpu_model":"fixture",
            "cpu_cores":1,"mem_total":1024,"swap_total":1024,"disk_total":4096,"boot_time":1
        })).unwrap()),metrics:Some(metrics(90.0))
    },online:true }
}

#[test]
fn p5_alert_windows_use_strict_seventy_percent_all_conditions_and_latest_cycle() {
    let conditions = vec![condition("cpu", 10)];
    let mut window = Samples::new(&conditions);
    for _ in 0..7 {
        window.push(&[true]);
        assert!(!window.abnormal(&conditions));
    }
    for _ in 0..3 {
        window.push(&[false]);
    }
    assert!(!window.abnormal(&conditions));
    for _ in 0..7 {
        window.push(&[true]);
    }
    assert!(!window.abnormal(&conditions));
    window.push(&[true]);
    assert!(window.abnormal(&conditions));
    assert_eq!(window.rows.len(), 10);

    let mut threshold = condition("cpu", 1);
    threshold.min = 20.0;
    assert!(!threshold.outside(20.0));
    assert!(!threshold.outside(80.0));
    assert!(threshold.outside(19.99));
    assert!(threshold.outside(80.01));
    threshold.min = 0.0;
    threshold.max = 0.0;
    assert!(!threshold.outside(-100.0));
    assert!(!threshold.outside(1000.0));

    let conditions = vec![condition("offline", 3), condition("cpu", 1)];
    let mut window = Samples::new(&conditions);
    window.push(&[true, true]);
    window.push(&[true, true]);
    assert!(!window.abnormal(&conditions));
    window.push(&[true, false]);
    assert!(!window.abnormal(&conditions));
    window.push(&[true, true]);
    assert!(window.abnormal(&conditions));
    window.push(&[false, true]);
    assert!(!window.abnormal(&conditions));

    let cycle = vec![condition("transfer_in_cycle", 100)];
    let mut window = Samples::new(&cycle);
    window.push(&[true]);
    assert!(window.abnormal(&cycle));
    window.push(&[false]);
    assert!(!window.abnormal(&cycle));
    let huge = Samples::new(&[condition("cpu", u32::MAX)]);
    assert!(huge.rows.is_empty());
    assert_eq!(huge.rows.capacity(), 0);
}

#[test]
fn p5_alert_samples_map_metrics_and_treat_offline_missing_or_uncovered_as_passing() {
    let mut sample = sample();
    for (kind, expected) in [
        ("cpu", 90.0),
        ("memory", 50.0),
        ("swap", 25.0),
        ("disk", 25.0),
        ("net_in_speed", 10.0),
        ("net_out_speed", 20.0),
        ("net_all_speed", 30.0),
        ("transfer_in", 100.0),
        ("transfer_out", 200.0),
        ("transfer_all", 300.0),
        ("load1", 0.5),
        ("load5", 1.0),
        ("load15", 1.5),
        ("tcp_conn_count", 3.0),
        ("udp_conn_count", 4.0),
        ("process_count", 5.0),
        ("temperature_max", 60.0),
    ] {
        assert_eq!(
            metric(&condition(kind, 1), &sample),
            Some(expected),
            "{kind}"
        );
    }
    assert!(failed(&condition("cpu", 1), &sample, None));
    assert!(failed(
        &condition("transfer_all_cycle", 1),
        &sample,
        Some((40.0, 50.0))
    ));
    assert!(!failed(&condition("transfer_all_cycle", 1), &sample, None));
    sample.online = false;
    for kind in ["cpu", "load1", "transfer_all_cycle"] {
        assert!(!failed(
            &condition(kind, 1),
            &sample,
            Some((1000.0, 1000.0))
        ));
    }
    assert!(failed(&condition("offline", 1), &sample, None));
    sample.online = true;
    sample.context.metrics.as_mut().unwrap().temperature = None;
    assert!(!failed(&condition("temperature_max", 1), &sample, None));
    sample.context.host = None;
    assert!(!failed(&condition("memory", 1), &sample, None));
    sample.context.metrics = None;
    assert!(!failed(&condition("cpu", 1), &sample, None));
    let mut ignored = condition("offline", 1);
    ignored.cover = "all".into();
    ignored.ignore.insert(1, true);
    assert!(!ignored.covers(1));
    assert!(ignored.covers(2));
    sample.online = false;
    assert!(!failed(&ignored, &sample, None));
}

struct Fixture {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    hub: AgentHub,
    peer: TaskTestPeer,
    clock: Arc<AtomicI64>,
    engine: AlertEngine,
    stop: CancellationToken,
    notifier_worker: JoinHandle<()>,
    task_worker: JoinHandle<()>,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(dir.path().join("alert-engine.db")).unwrap());
        db.migrate(vec![migrations::core()]).await.unwrap();
        let node = sample().context;
        db.write(move |tx| {
            tx.execute_batch(
                "INSERT INTO users(id,username,password_hash,role,agent_secret) VALUES(1,'admin','fake','admin','fake');
                 INSERT INTO settings(key,value) VALUES('language','\"en\"');
                 INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'one',1,'one'),(2,'two',1,'two');
                 INSERT INTO tasks(id,owner_id,name,type,command,cover,created_at,updated_at)
                 VALUES(1,1,'failure','trigger','fake','alert_node',0,0),(2,1,'recover','trigger','fake','alert_node',0,0);"
            )?;
            tx.execute("UPDATE nodes SET host_info=?1,last_metrics=?2,last_seen_at=?3 WHERE id=1",
                params![serde_json::to_string(&node.host.unwrap())?,serde_json::to_string(&node.metrics.unwrap())?,NOW])?;
            Ok(())
        }).await.unwrap();
        let clock = Arc::new(AtomicI64::new(NOW));
        let hub_clock = clock.clone();
        let hub = AgentHub::with_config(
            db.clone(),
            AgentConfig::default(),
            Arc::new(move || hub_clock.load(Ordering::SeqCst)),
        );
        hub.load_from_db().await.unwrap();
        let peer = TaskTestPeer::connect(&hub, 1);
        let traffic = Arc::new(TrafficRecorder::load_from_db(&db, NOW).await.unwrap());
        hub.register_metrics_sink(traffic.clone());
        let stop = CancellationToken::new();
        let (notifier, notifier_worker) = Notifier::start(
            db.clone(),
            hub.clone(),
            Outbound::new().unwrap(),
            stop.clone(),
        );
        let (runner, task_worker) =
            TaskRunner::start(db.clone(), hub.clone(), notifier.clone(), stop.clone())
                .await
                .unwrap();
        let engine_stop = CancellationToken::new();
        let (engine, worker) = AlertEngine::start(
            db.clone(),
            hub.clone(),
            traffic,
            notifier,
            runner,
            engine_stop.clone(),
        );
        engine_stop.cancel();
        timeout(Duration::from_secs(1), worker)
            .await
            .unwrap()
            .unwrap();
        assert!(engine.memory.0.lock().unwrap().is_empty());
        Self {
            _dir: dir,
            db,
            hub,
            peer,
            clock,
            engine,
            stop,
            notifier_worker,
            task_worker,
        }
    }

    async fn save(&self, id: Option<i64>, config: AlertConfig) -> alert::AlertRule {
        alert::save(
            &self.db,
            self.engine.changes(),
            1,
            id,
            NodeAccess::All,
            config,
            self.clock.load(Ordering::SeqCst),
        )
        .await
        .unwrap()
    }

    fn set(&self, cpu: f64, now: i64) {
        self.clock.store(now, Ordering::SeqCst);
        self.peer.report_metrics(metrics(cpu));
        let state = self.hub.node_state(1).unwrap();
        assert_eq!(state.last_seen_at, Some(now));
        assert_eq!(state.metrics.as_ref().unwrap().cpu, cpu);
        assert!(state.is_online(now));
    }

    async fn close(self) {
        self.stop.cancel();
        timeout(Duration::from_secs(2), self.task_worker)
            .await
            .unwrap()
            .unwrap();
        timeout(Duration::from_secs(2), self.notifier_worker)
            .await
            .unwrap()
            .unwrap();
        self.hub.shutdown().await;
    }
}

fn config(duration: u32) -> AlertConfig {
    AlertConfig {
        name: "cpu".into(),
        rules: vec![condition("cpu", duration)],
        failure_task_ids: vec![1],
        recover_task_ids: vec![2],
        ..AlertConfig::default()
    }
}

#[tokio::test]
async fn p5_alert_engine_persists_transitions_and_tasks_run_only_on_changes() {
    let f = Fixture::new().await;
    let rule = f.save(None, config(3)).await;
    assert!(f.engine.collect(NOW).await.unwrap().is_empty());
    assert!(f.engine.collect(NOW + 3000).await.unwrap().is_empty());
    let actions = f.engine.collect(NOW + 6000).await.unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].task_ids, vec![1]);
    assert!(matches!(
        actions[0].message.body,
        MessageBody::Alert {
            recovered: false,
            ..
        }
    ));
    assert!(f.engine.collect(NOW + 9000).await.unwrap().is_empty());
    f.set(90.0, NOW + 906_000);
    let actions = f.engine.collect(NOW + 906_000).await.unwrap();
    assert_eq!(actions.len(), 1);
    assert!(actions[0].task_ids.is_empty());
    f.set(0.0, NOW + 909_000);
    let actions = f.engine.collect(NOW + 909_000).await.unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].task_ids, vec![2]);
    assert!(matches!(
        actions[0].message.body,
        MessageBody::Alert {
            recovered: true,
            ..
        }
    ));
    assert!(f.engine.collect(NOW + 912_000).await.unwrap().is_empty());

    let mut once = config(1);
    once.trigger_mode = "once".into();
    f.save(Some(rule.id), once).await;
    assert!(f.engine.collect(NOW + 912_000).await.unwrap().is_empty());
    f.set(90.0, NOW + 915_000);
    assert_eq!(
        f.engine.collect(NOW + 915_000).await.unwrap()[0].task_ids,
        vec![1]
    );
    f.set(90.0, NOW + 100_000_000);
    assert!(f
        .engine
        .collect(NOW + 100_000_000)
        .await
        .unwrap()
        .is_empty());
    f.set(0.0, NOW + 100_003_000);
    assert_eq!(
        f.engine.collect(NOW + 100_003_000).await.unwrap()[0].task_ids,
        vec![2]
    );
    assert!(f
        .engine
        .collect(NOW + 100_006_000)
        .await
        .unwrap()
        .is_empty());

    f.save(Some(rule.id), config(1)).await;
    f.set(90.0, NOW + 100_009_000);
    assert_eq!(
        f.engine.collect(NOW + 100_009_000).await.unwrap()[0].task_ids,
        vec![1]
    );
    let mut restarted = f.engine.clone();
    restarted.memory = Arc::default();
    assert!(restarted
        .collect(NOW + 100_010_000)
        .await
        .unwrap()
        .is_empty());
    let id = rule.id;
    let persisted =
        f.db.read(move |connection| alert::read_state(connection, id, 1))
            .await
            .unwrap();
    assert_eq!(persisted.silence.seconds, 900);
    assert_eq!(persisted.silence.last_notified_at, Some(NOW + 100_009_000));
    drop(restarted);
    f.close().await;
}

#[tokio::test]
async fn p5_alert_cycle_uses_indexed_range_plus_pending_without_flush_double_counting() {
    let f = Fixture::new().await;
    let start = hour_bucket_start(NOW);
    f.db.write(move |tx| {
        tx.execute(
            "INSERT INTO transfer_records(node_id,ts,rx_bytes,tx_bytes)
            VALUES(1,?1-3600000,999,999),(1,?1,5,10),(2,?1,999,999)",
            [start],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    for (rx, tx) in [(0, 0), (100, 200)] {
        let mut data = metrics(0.0);
        data.net_down_total = rx;
        data.net_up_total = tx;
        f.engine.traffic.on_metrics(&MetricsSample {
            node_id: 1,
            received_at: NOW,
            metrics: data,
        });
    }
    let mut cycle = condition("transfer_in_cycle", 100);
    cycle.max = 100.0;
    cycle.cycle_start = Some(
        chrono::DateTime::from_timestamp_millis(start)
            .unwrap()
            .to_rfc3339(),
    );
    cycle.cycle_interval = Some(1);
    let mut cfg = config(1);
    cfg.rules = vec![cycle];
    f.save(None, cfg).await;
    assert_eq!(f.engine.collect(NOW).await.unwrap().len(), 1);
    let plans =
        f.db.read(move |connection| {
            let mut query = connection.prepare(&format!("EXPLAIN QUERY PLAN {CYCLE_TOTAL_SQL}"))?;
            let rows = query
                .query_map(params![1, start, NOW], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .await
        .unwrap();
    assert!(plans
        .iter()
        .any(|line| line.contains("SEARCH") && line.contains("transfer_records")));
    assert!(plans.iter().all(|line| !line.contains("SCAN")), "{plans:?}");
    f.hub.flush_on_shutdown().await.unwrap();
    let recorder = f.engine.traffic.clone();
    let sum =
        f.db.write(move |tx| recorder.cycle_total_in_tx(tx, 1, start, NOW))
            .await
            .unwrap();
    assert_eq!(sum, (105.0, 210.0));
    let mut data = metrics(0.0);
    data.net_down_total = 125;
    data.net_up_total = 250;
    f.engine.traffic.on_metrics(&MetricsSample {
        node_id: 1,
        received_at: NOW,
        metrics: data,
    });
    let recorder = f.engine.traffic.clone();
    let rollback: Result<()> =
        f.db.write(move |tx| {
            recorder.flush_in_tx(tx, NOW, FlushReason::Shutdown)?;
            Err("fixture rollback".into())
        })
        .await;
    assert!(rollback.is_err());
    let recorder = f.engine.traffic.clone();
    let sum =
        f.db.write(move |tx| recorder.cycle_total_in_tx(tx, 1, start, NOW))
            .await
            .unwrap();
    assert_eq!(sum, (130.0, 260.0));
    let recorder = f.engine.traffic.clone();
    let excluded =
        f.db.write(move |tx| recorder.cycle_total_in_tx(tx, 1, start + HOUR_MS, NOW + HOUR_MS))
            .await
            .unwrap();
    assert_eq!(excluded, (0.0, 0.0));
    f.close().await;
}

#[tokio::test]
async fn p5_alert_edit_disable_and_node_delete_discard_samples_and_state() {
    let f = Fixture::new().await;
    let rule = f.save(None, config(3)).await;
    f.engine.collect(NOW).await.unwrap();
    assert_eq!(
        f.engine.memory.0.lock().unwrap()[&(rule.id, 1)].rows.len(),
        1
    );
    f.save(Some(rule.id), config(3)).await;
    f.engine.collect(NOW + 3000).await.unwrap();
    assert_eq!(
        f.engine.memory.0.lock().unwrap()[&(rule.id, 1)].rows.len(),
        1
    );
    let mut disabled = config(1);
    disabled.enabled = false;
    f.save(Some(rule.id), disabled).await;
    f.engine.collect(NOW + 6000).await.unwrap();
    assert!(f.engine.memory.0.lock().unwrap().is_empty());
    f.save(Some(rule.id), config(1)).await;
    assert_eq!(f.engine.collect(NOW + 9000).await.unwrap().len(), 1);
    f.hub
        .delete_node_with(1, |tx| {
            tx.execute("DELETE FROM nodes WHERE id=1", [])?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(f.engine.memory.0.lock().unwrap().is_empty());
    let id = rule.id;
    assert_eq!(
        f.db.read(move |connection| alert::read_state(connection, id, 1))
            .await
            .unwrap(),
        AlertState::default()
    );
    assert!(f.engine.collect(NOW + 12000).await.unwrap().is_empty());
    f.close().await;
}

#[tokio::test]
async fn p5_alert_restart_preserves_abnormal_and_silence_until_window_is_ready() {
    let f = Fixture::new().await;
    let rule = f.save(None, config(3)).await;
    f.engine.collect(NOW).await.unwrap();
    f.engine.collect(NOW + 3000).await.unwrap();
    assert_eq!(
        f.engine.collect(NOW + 6000).await.unwrap()[0].task_ids,
        vec![1]
    );
    let read_state = |db: Arc<Database>| async move {
        db.read(move |connection| alert::read_state(connection, rule.id, 1))
            .await
            .unwrap()
    };
    let before = read_state(f.db.clone()).await;
    let mut restarted = f.engine.clone();
    restarted.memory = Arc::default();
    for at in [NOW + 9000, NOW + 12_000, NOW + 15_000] {
        assert!(restarted.collect(at).await.unwrap().is_empty());
        assert_eq!(read_state(f.db.clone()).await, before);
    }

    f.set(0.0, NOW + 18_000);
    restarted.memory = Arc::default();
    for at in [NOW + 18_000, NOW + 21_000] {
        assert!(restarted.collect(at).await.unwrap().is_empty());
        assert_eq!(read_state(f.db.clone()).await, before);
    }
    let actions = restarted.collect(NOW + 24_000).await.unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].task_ids, vec![2]);
    assert!(matches!(
        actions[0].message.body,
        MessageBody::Alert {
            recovered: true,
            ..
        }
    ));
    assert!(!read_state(f.db.clone()).await.abnormal);
    assert!(restarted.collect(NOW + 27_000).await.unwrap().is_empty());
    drop(restarted);
    f.close().await;
}

#[tokio::test]
async fn p5_alert_offline_overrides_failed_history_and_restart_warmup_once() {
    let f = Fixture::new().await;
    let rule = f.save(None, config(10)).await;
    for index in 0..9 {
        assert!(f
            .engine
            .collect(NOW + index * 3000)
            .await
            .unwrap()
            .is_empty());
    }
    assert_eq!(
        f.engine.collect(NOW + 27_000).await.unwrap()[0].task_ids,
        vec![1]
    );
    let recovered = f.engine.collect(NOW + 31_000).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].task_ids, vec![2]);
    assert!(matches!(
        recovered[0].message.body,
        MessageBody::Alert {
            recovered: true,
            ..
        }
    ));
    assert!(f.engine.collect(NOW + 34_000).await.unwrap().is_empty());

    f.db.write(move |tx| {
        alert::save_state(
            tx,
            rule.id,
            1,
            AlertState {
                abnormal: true,
                silence: alert::Silence {
                    last_notified_at: Some(NOW + 27_000),
                    seconds: 900,
                },
            },
        )
    })
    .await
    .unwrap();
    let mut restarted = f.engine.clone();
    restarted.memory = Arc::default();
    let recovered = restarted.collect(NOW + 40_000).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].task_ids, vec![2]);
    assert!(matches!(
        recovered[0].message.body,
        MessageBody::Alert {
            recovered: true,
            ..
        }
    ));
    assert!(restarted.collect(NOW + 43_000).await.unwrap().is_empty());
    drop(restarted);
    f.close().await;
}

#[tokio::test]
async fn p5_alert_offline_mixed_rule_passes_while_offline_only_still_waits_for_all_samples() {
    let f = Fixture::new().await;
    let mut mixed = config(10);
    mixed.rules.push(condition("offline", 1));
    f.save(None, mixed).await;
    for index in 0..10 {
        assert!(f
            .engine
            .collect(NOW + index * 3000)
            .await
            .unwrap()
            .is_empty());
    }
    assert!(f.engine.collect(NOW + 31_000).await.unwrap().is_empty());
    let mut offline = config(3);
    offline.name = "offline".into();
    offline.rules = vec![condition("offline", 3)];
    f.save(None, offline).await;
    assert!(f.engine.collect(NOW + 34_000).await.unwrap().is_empty());
    assert!(f.engine.collect(NOW + 37_000).await.unwrap().is_empty());
    let failed = f.engine.collect(NOW + 40_000).await.unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].task_ids, vec![1]);
    f.set(90.0, NOW + 43_000);
    let recovered = f.engine.collect(NOW + 43_000).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].task_ids, vec![2]);
    assert!(f.engine.collect(NOW + 46_000).await.unwrap().is_empty());
    f.close().await;
}
