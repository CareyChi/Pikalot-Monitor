use super::*;
use crate::service::agent::AgentConfig;
use axum::{extract::Extension, routing::any, Router};
use pikalot_core::{notification::GroupConfig, storage::migrations};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::{
    net::TcpListener,
    sync::Semaphore,
    time::{timeout, Duration},
};

fn message() -> Message {
    Message {
        body: MessageBody::Task { task: "backup".into(), node: "node".into(), success: false,
            output: "quote \" line\n& #SERVER.ID#".into(), error: Some("fake error".into()) },
        node: Some(NodeContext {
            id: 7, name: "node \"&\n".into(), ipv4: Some("192.0.2.1".into()), ipv6: Some("2001:db8::1".into()),
            host: Some(serde_json::from_value(json!({
                "platform":"linux","platform_version":"fixture","arch":"x86_64","cpu_model":"fixture","cpu_cores":1,
                "mem_total":1024,"swap_total":0,"disk_total":4096,"boot_time":1
            })).unwrap()),
            metrics: Some(serde_json::from_value(json!({
                "cpu":12.345,"mem_used":512,"swap_used":0,"disk_used":1024,
                "net_up_speed":2048.5,"net_down_speed":1024,"net_up_total":42,
                "net_down_total":u64::MAX,"uptime":1,"boot_time":1,
                "load1":0.5,"tcp_count":3
            })).unwrap()),
        }),
    }
}

#[test]
fn variables_keep_raw_values_and_apply_defined_units() {
    let message = message();
    let raw = variables(&message, "en", false, 1_700_000_000_000);
    assert_eq!(raw["SERVER.IP"], "192.0.2.1 2001:db8::1");
    assert_eq!(raw["SERVER.MEMUSED"], "512");
    assert_eq!(raw["SERVER.NETINTRANSFER"], u64::MAX.to_string());
    assert_eq!(raw["SERVER.LOAD5"], "");
    assert_eq!(raw["SERVER.UDPCONNCOUNT"], "");
    assert!(chrono::DateTime::parse_from_rfc3339(&raw["DATETIME"]).is_ok());
    let formatted = variables(&message, "zh-CN", true, 1_700_000_000_000);
    assert_eq!(formatted["SERVER.CPUUSED"], "12.35%");
    assert_eq!(formatted["SERVER.MEMUSED"], "50.00%");
    assert_eq!(formatted["SERVER.SWAPUSED"], "");
    assert_eq!(formatted["SERVER.DISKUSED"], "25.00%");
    assert_eq!(formatted["SERVER.MEMTOTAL"], "1.00 KB");
    assert_eq!(formatted["SERVER.NETINSPEED"], "1.00 KB/s");
    let test = variables(
        &Message {
            body: MessageBody::Test,
            node: None,
        },
        "en",
        false,
        1000,
    );
    assert_eq!(test["PIKALOT"], "[Pikalot] Test message");
    assert!(NODE_VARIABLES
        .iter()
        .filter(|key| key.starts_with("SERVER."))
        .all(|key| test[*key].is_empty()));
}

#[test]
fn request_templates_encode_json_url_and_form_without_recursive_substitution() {
    let vars = variables(&message(), "en", false, 1000);
    let mut config = NotificationConfig {
        name: "fixture".into(),
        url: "http://127.0.0.1/send?text=#PIKALOT#&name=#SERVER.NAME#".into(),
        method: "POST".into(),
        headers: "{\"X-Fixture\":\"#SERVER.ID#\"}".into(),
        body: "{\"text\":\"#PIKALOT#\",\"name\":\"#SERVER.NAME#\",\"nested\":[\"#SERVER.IP#\"]}"
            .into(),
        ..NotificationConfig::default()
    };
    validate(&config).unwrap();
    let request = request(&config, &vars).unwrap();
    let query: BTreeMap<_, _> = request.url().query_pairs().into_owned().collect();
    assert_eq!(query["text"], vars["PIKALOT"]);
    assert_eq!(query["name"], vars["SERVER.NAME"]);
    assert_eq!(request.headers()["x-fixture"], "7");
    let body: Value = serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
    assert_eq!(body["text"], vars["PIKALOT"]);
    assert!(body["text"].as_str().unwrap().contains("#SERVER.ID#"));
    assert_eq!(body["name"], vars["SERVER.NAME"]);
    assert_eq!(body["nested"][0], vars["SERVER.IP"]);
    config.content_type = "form".into();
    config.body = "{\"text & key\":\"#PIKALOT#\",\"number\":3}".into();
    let form = super::request(&config, &vars).unwrap();
    let body = std::str::from_utf8(form.body().unwrap().as_bytes().unwrap()).unwrap();
    let url = Url::parse(&format!("http://127.0.0.1/?{body}")).unwrap();
    let pairs: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(pairs["text & key"], vars["PIKALOT"]);
    assert_eq!(pairs["number"], "3");
    config.method = "GET".into();
    assert!(super::request(&config, &vars).unwrap().body().is_none());
    config.headers = "{\"X-Fixture\":\"#PIKALOT#\"}".into();
    assert_eq!(super::request(&config, &vars).unwrap_err(), "headers");
    config.url = "file:///tmp/fixture".into();
    assert!(validate(&config).is_err());
}

#[test]
fn templates_follow_both_languages_and_keep_output_on_separate_lines() {
    let task = message().body;
    assert_eq!(
        task.render("en"),
        "[Task] \"backup\" on node \"node\" failed\nquote \" line\n& #SERVER.ID#\nfake error"
    );
    assert!(task
        .render("zh-CN")
        .starts_with("[任务] “backup”在节点“node”执行失败\n"));
    let cases = [
        MessageBody::Alert {
            node: "n".into(),
            rule: "r".into(),
            recovered: false,
        },
        MessageBody::Alert {
            node: "n".into(),
            rule: "r".into(),
            recovered: true,
        },
        MessageBody::Monitor {
            service: "s".into(),
            node: "n".into(),
            state: MonitorState::Healthy,
            availability: 99.123,
            error: Some("detail".into()),
        },
        MessageBody::Monitor {
            service: "s".into(),
            node: "n".into(),
            state: MonitorState::LowAvailability,
            availability: 85.0,
            error: None,
        },
        MessageBody::Monitor {
            service: "s".into(),
            node: "n".into(),
            state: MonitorState::Failed,
            availability: 50.0,
            error: None,
        },
        MessageBody::Latency {
            service: "s".into(),
            node: "n".into(),
            value: 50.0,
            threshold: 40.0,
            direction: LatencyDirection::AboveMaximum,
        },
        MessageBody::Latency {
            service: "s".into(),
            node: "n".into(),
            value: 10.0,
            threshold: 20.0,
            direction: LatencyDirection::BelowMinimum,
        },
        MessageBody::CertificateExpiry {
            service: "s".into(),
            node: "n".into(),
            not_after: 1_700_000_000,
        },
        MessageBody::CertificateChange {
            service: "s".into(),
            node: "n".into(),
            old_issuer: "old".into(),
            issuer: "new".into(),
            old_not_after: 1_700_000_000,
            not_after: 1_800_000_000,
        },
        MessageBody::IpChange {
            node: "n".into(),
            old: "192.0.*.*".into(),
            new: "198.51.*.*".into(),
        },
    ];
    for body in cases {
        assert_ne!(body.render("en"), body.render("zh-CN"));
        assert!(!body.render("en").is_empty());
    }
}

async fn database() -> (tempfile::TempDir, Arc<Database>, AgentHub) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open(dir.path().join("notify.db")).unwrap());
    db.migrate(vec![migrations::core()]).await.unwrap();
    db.write(|tx| {
        tx.execute_batch("INSERT INTO users(id,username,password_hash,role,agent_secret) VALUES (1,'admin','fake','admin','fake-secret');
            INSERT INTO settings(key,value) VALUES ('language','\"en\"');
            INSERT INTO nodes(id,uuid,owner_id,name,ipv4) VALUES (1,'fixture-node',1,'captured','192.0.2.1');")?;
        Ok(())
    }).await.unwrap();
    let hub = AgentHub::with_config(
        db.clone(),
        AgentConfig::default(),
        Arc::new(|| 1_700_000_000_000),
    );
    (dir, db, hub)
}

#[tokio::test]
async fn bounded_queue_drops_the_extra_message_and_captures_node_values() {
    let (_dir, db, hub) = database().await;
    let (sender, mut receiver) = mpsc::channel(QUEUE_CAPACITY);
    let notifier = Notifier {
        database: db.clone(),
        hub: hub.clone(),
        delivery: Delivery {
            outbound: Outbound::new().unwrap(),
            permits: Arc::new(Semaphore::new(SEND_CONCURRENCY)),
            stop: CancellationToken::new(),
        },
        sender,
    };
    for _ in 0..QUEUE_CAPACITY + 1 {
        notifier.enqueue(
            Some(1),
            Message {
                body: MessageBody::Test,
                node: None,
            },
        );
    }
    assert_eq!(receiver.len(), QUEUE_CAPACITY);
    while receiver.try_recv().is_ok() {}
    notifier.enqueue(
        None,
        Message {
            body: MessageBody::Test,
            node: None,
        },
    );
    assert!(receiver.try_recv().is_err());
    let node = notifier.capture_node(1).await.unwrap().unwrap();
    db.write(|tx| {
        tx.execute("DELETE FROM nodes WHERE id=1", [])?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(node.name, "captured");
    assert_eq!(node.ipv4.as_deref(), Some("192.0.2.1"));
    assert!(notifier.capture_node(1).await.unwrap().is_none());
    hub.shutdown().await;
}

#[derive(Clone)]
struct Gate {
    entered: mpsc::UnboundedSender<()>,
    permits: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
    max: Arc<AtomicUsize>,
}

async fn hold(Extension(gate): Extension<Gate>) -> &'static str {
    let active = gate.active.fetch_add(1, Ordering::SeqCst) + 1;
    gate.max.fetch_max(active, Ordering::SeqCst);
    gate.entered.send(()).unwrap();
    gate.permits.acquire().await.unwrap().forget();
    gate.active.fetch_sub(1, Ordering::SeqCst);
    "ok"
}

#[tokio::test]
async fn worker_limits_active_sends_to_eight_and_stops_cleanly() {
    let (_dir, db, hub) = database().await;
    let (entered, mut events) = mpsc::unbounded_channel();
    let gate = Gate {
        entered,
        permits: Arc::new(Semaphore::new(0)),
        active: Arc::new(AtomicUsize::new(0)),
        max: Arc::new(AtomicUsize::new(0)),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/notify", listener.local_addr().unwrap());
    let stop_http = CancellationToken::new();
    let serve_stop = stop_http.clone();
    let http_gate = gate.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/notify", any(hold))
                .layer(Extension(http_gate)),
        )
        .with_graceful_shutdown(serve_stop.cancelled_owned())
        .await
        .unwrap();
    });
    let notification = notification::save_notification(
        &db,
        None,
        1,
        NotificationConfig {
            name: "fixture".into(),
            url,
            ..NotificationConfig::default()
        },
        0,
    )
    .await
    .unwrap();
    let group = notification::save_group(
        &db,
        None,
        1,
        GroupConfig {
            name: "group".into(),
            notification_ids: vec![notification.id],
        },
        0,
    )
    .await
    .unwrap();
    let stop = CancellationToken::new();
    let (notifier, worker) =
        Notifier::start(db, hub.clone(), Outbound::new().unwrap(), stop.clone());
    for _ in 0..10 {
        notifier.enqueue(
            Some(group.id),
            Message {
                body: MessageBody::Test,
                node: None,
            },
        );
    }
    for _ in 0..8 {
        timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
    }
    assert!(timeout(Duration::from_millis(100), events.recv())
        .await
        .is_err());
    assert_eq!(gate.active.load(Ordering::SeqCst), 8);
    assert_eq!(gate.max.load(Ordering::SeqCst), 8);
    stop.cancel();
    timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    gate.permits.add_permits(8);
    stop_http.cancel();
    timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    hub.shutdown().await;
}

#[test]
fn expansion_budget_is_shared_and_checked_during_json_form_and_url_encoding() {
    let mut vars = Variables::from([("PIKALOT", String::new())]);
    let mut config = NotificationConfig {
        name: "budget".into(),
        url: "http://127.0.0.1/notify".into(),
        method: "POST".into(),
        body: "{\"text\":\"#PIKALOT#\"}".into(),
        ..NotificationConfig::default()
    };
    let size = |request: &Request| {
        request.url().as_str().len()
            + request
                .headers()
                .iter()
                .map(|(key, value)| key.as_str().len() + value.as_bytes().len())
                .sum::<usize>()
            + request
                .body()
                .and_then(|body| body.as_bytes())
                .map_or(0, <[u8]>::len)
    };
    let base = size(&request(&config, &vars).unwrap());
    vars.insert("PIKALOT", "v".repeat(REQUEST_LIMIT - base));
    assert_eq!(size(&request(&config, &vars).unwrap()), REQUEST_LIMIT);
    vars.get_mut("PIKALOT").unwrap().push('v');
    assert_eq!(request(&config, &vars).unwrap_err(), "request_size");

    vars.insert("PIKALOT", "v".repeat(1024 * 1024));
    assert!(request(&config, &vars).is_ok());
    config.body = json!({"text":"#PIKALOT#".repeat(9)}).to_string();
    assert_eq!(request(&config, &vars).unwrap_err(), "request_size");
    config.body = json!({"text":"#PIKALOT#".repeat(4)}).to_string();
    config.headers = json!({"X-Fixture":"#PIKALOT#".repeat(4)}).to_string();
    assert_eq!(request(&config, &vars).unwrap_err(), "request_size");

    config.headers = "{}".into();
    vars.insert("PIKALOT", "\n".repeat(1024 * 1024));
    assert_eq!(request(&config, &vars).unwrap_err(), "request_size");
    config.content_type = "form".into();
    config.body = json!({"text":"#PIKALOT#".repeat(3)}).to_string();
    assert_eq!(request(&config, &vars).unwrap_err(), "request_size");
    config.body = json!({"nested":["#PIKALOT#".repeat(2)]}).to_string();
    assert_eq!(request(&config, &vars).unwrap_err(), "request_size");

    config.method = "GET".into();
    config.url = format!("http://127.0.0.1/?text={}", "#PIKALOT#".repeat(3));
    assert_eq!(request(&config, &vars).unwrap_err(), "request_size");
    let mut output = Vec::new();
    let mut remaining = 2;
    assert_eq!(
        append(&mut output, &mut remaining, b"\n", Encoding::Form),
        Err("request_size")
    );
    assert!(output.is_empty());
    assert_eq!(remaining, 2);
}

#[tokio::test]
async fn queued_and_save_test_requests_share_all_eight_permits_and_cancel_waiters() {
    let (_dir, db, hub) = database().await;
    let (entered, mut events) = mpsc::unbounded_channel();
    let gate = Gate {
        entered,
        permits: Arc::new(Semaphore::new(0)),
        active: Arc::new(AtomicUsize::new(0)),
        max: Arc::new(AtomicUsize::new(0)),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = NotificationConfig {
        name: "shared".into(),
        url: format!("http://{}/notify", listener.local_addr().unwrap()),
        ..NotificationConfig::default()
    };
    let stop_http = CancellationToken::new();
    let serve_stop = stop_http.clone();
    let http_gate = gate.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/notify", any(hold))
                .layer(Extension(http_gate)),
        )
        .with_graceful_shutdown(serve_stop.cancelled_owned())
        .await
        .unwrap();
    });
    let notification = notification::save_notification(&db, None, 1, config.clone(), 0)
        .await
        .unwrap();
    let group = notification::save_group(
        &db,
        None,
        1,
        GroupConfig {
            name: "shared".into(),
            notification_ids: vec![notification.id],
        },
        0,
    )
    .await
    .unwrap();
    let stop = CancellationToken::new();
    let (notifier, worker) =
        Notifier::start(db, hub.clone(), Outbound::new().unwrap(), stop.clone());
    for _ in 0..8 {
        notifier.enqueue(
            Some(group.id),
            Message {
                body: MessageBody::Test,
                node: None,
            },
        );
    }
    for _ in 0..8 {
        timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
    }
    let test_notifier = notifier.clone();
    let test_config = config.clone();
    let test = tokio::spawn(async move { test_notifier.test(&test_config).await });
    assert!(timeout(Duration::from_millis(100), events.recv())
        .await
        .is_err());
    assert_eq!(gate.active.load(Ordering::SeqCst), 8);
    gate.permits.add_permits(8);
    timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    gate.permits.add_permits(1);
    assert!(timeout(Duration::from_secs(5), test)
        .await
        .unwrap()
        .unwrap()
        .is_ok());
    assert_eq!(gate.max.load(Ordering::SeqCst), 8);

    let permit = timeout(
        Duration::from_secs(5),
        notifier.delivery.permits.acquire_many(8),
    )
    .await
    .unwrap()
    .unwrap();
    let waiting_notifier = notifier.clone();
    let waiting = tokio::spawn(async move { waiting_notifier.test(&config).await });
    tokio::task::yield_now().await;
    stop.cancel();
    assert!(timeout(Duration::from_secs(1), waiting)
        .await
        .unwrap()
        .unwrap()
        .is_err());
    drop(permit);
    timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(notifier.delivery.permits.available_permits(), 8);
    assert!(events.try_recv().is_err());
    stop_http.cancel();
    timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    hub.shutdown().await;
}
