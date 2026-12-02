use super::*;
use crate::service::{agent::AgentConfig, outbound::Outbound};
use axum::{extract::Json, http::StatusCode, routing::post, Router};
use pikalot_core::storage::{initialize, migrations, InitOptions};
use serde_json::{json, Value};
use tokio::{
    net::TcpListener,
    sync::mpsc,
    time::{timeout, Duration},
};

fn config() -> IpChangeNotify {
    IpChangeNotify {
        enabled: true,
        cover: "include".into(),
        server_ids: vec![1],
        notification_group_id: Some(1),
        show_full_ip: false,
    }
}

fn event() -> PublicIpChangedEvent {
    PublicIpChangedEvent {
        node_id: 1,
        old_ipv4: Some("192.0.2.1".into()),
        old_ipv6: Some("2001:db8:0:1::1".into()),
        old_use_ipv6_for_region: false,
        ipv4: Some("198.51.100.2".into()),
        ipv6: Some("2001:db8:2:3::2".into()),
        use_ipv6_for_region: false,
        at_ms: 1_700_000_000_000,
    }
}

#[test]
fn p5_ip_notify_masks_addresses_and_combines_both_changed_families_once() {
    assert_eq!(display("192.0.2.1", false), "192.0.*.*");
    assert_eq!(display("2001:db8::1", false), "2001:0db8:0000:0000:*:*:*:*");
    assert_eq!(display("::1", false), "0000:0000:0000:0000:*:*:*:*");
    assert_eq!(display("2001:db8::1", true), "2001:db8::1");
    let mut cfg = config();
    assert_eq!(
        change_text(&cfg, &event()),
        Some((
            "192.0.*.* 2001:0db8:0000:0001:*:*:*:*".into(),
            "198.51.*.* 2001:0db8:0002:0003:*:*:*:*".into(),
        ))
    );
    cfg.show_full_ip = true;
    assert_eq!(
        change_text(&cfg, &event()),
        Some((
            "192.0.2.1 2001:db8:0:1::1".into(),
            "198.51.100.2 2001:db8:2:3::2".into(),
        ))
    );
}

#[test]
fn p5_ip_notify_ignores_first_reports_new_families_and_region_only_changes() {
    let cfg = config();
    let first = PublicIpChangedEvent {
        old_ipv4: None,
        old_ipv6: None,
        ..event()
    };
    assert_eq!(change_text(&cfg, &first), None);
    let new_family = PublicIpChangedEvent {
        old_ipv6: None,
        ..event()
    };
    assert_eq!(
        change_text(&cfg, &new_family),
        Some(("192.0.*.*".into(), "198.51.*.*".into()))
    );
    let ipv6_only = PublicIpChangedEvent {
        ipv4: event().old_ipv4,
        ..event()
    };
    assert_eq!(
        change_text(&cfg, &ipv6_only),
        Some((
            "2001:0db8:0000:0001:*:*:*:*".into(),
            "2001:0db8:0002:0003:*:*:*:*".into(),
        ))
    );
    let region = PublicIpChangedEvent {
        ipv4: event().old_ipv4,
        ipv6: event().old_ipv6,
        use_ipv6_for_region: true,
        ..event()
    };
    assert_eq!(change_text(&cfg, &region), None);
    let removed = PublicIpChangedEvent {
        ipv4: None,
        old_ipv6: None,
        ipv6: None,
        ..event()
    };
    assert_eq!(
        change_text(&cfg, &removed),
        Some(("192.0.*.*".into(), "-".into()))
    );
}

#[test]
fn p5_ip_notify_obeys_enabled_include_and_exclude_coverage() {
    let mut cfg = config();
    cfg.enabled = false;
    assert_eq!(change_text(&cfg, &event()), None);
    cfg.enabled = true;
    cfg.server_ids.clear();
    assert_eq!(change_text(&cfg, &event()), None);
    cfg.server_ids = vec![2];
    assert_eq!(change_text(&cfg, &event()), None);
    cfg.server_ids = vec![1];
    assert!(change_text(&cfg, &event()).is_some());
    cfg.cover = "exclude".into();
    assert_eq!(change_text(&cfg, &event()), None);
    cfg.server_ids = vec![2];
    assert!(change_text(&cfg, &event()).is_some());
    cfg.server_ids.clear();
    assert!(change_text(&cfg, &event()).is_some());
}

struct Fixture {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    notifier: Notifier,
    messages: mpsc::Receiver<Value>,
    stop: CancellationToken,
    workers: Vec<JoinHandle<()>>,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ip-notify.db");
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
        let db = Arc::new(Database::open(path).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/notify", listener.local_addr().unwrap());
        let (sender, messages) = mpsc::channel(16);
        let stop = CancellationToken::new();
        let http_stop = stop.clone();
        let http = tokio::spawn(async move {
            let app = Router::new().route(
                "/notify",
                post(move |Json(value): Json<Value>| {
                    let sender = sender.clone();
                    async move {
                        sender.send(value).await.unwrap();
                        StatusCode::NO_CONTENT
                    }
                }),
            );
            axum::serve(listener, app)
                .with_graceful_shutdown(http_stop.cancelled_owned())
                .await
                .unwrap();
        });
        db.write(move |tx| {
            tx.execute_batch(
                "UPDATE settings SET value='\"en\"' WHERE key='language';
                 INSERT INTO nodes(id,uuid,owner_id,name,ipv4,ipv6)
                 VALUES(1,'node-1',1,'one','203.0.113.99','2001:db8:ffff::1');
                 INSERT INTO notification_groups(id,owner_id,name,created_at,updated_at)
                 VALUES(1,1,'group',0,0);"
            )?;
            let body=json!({"message":"#PIKALOT#","ip":"#SERVER.IP#","ipv4":"#SERVER.IPV4#","ipv6":"#SERVER.IPV6#"}).to_string();
            tx.execute("INSERT INTO notifications(id,owner_id,name,url,method,content_type,body,created_at,updated_at)
                VALUES(1,1,'sink',?1,'POST','json',?2,0,0)",(url,body))?;
            tx.execute("INSERT INTO notification_group_members(group_id,notification_id) VALUES(1,1)",[])?;
            tx.execute("UPDATE settings SET value=?1 WHERE key='ip_change_notify'",
                [serde_json::to_string(&config())?])?;
            Ok(())
        }).await.unwrap();
        let hub = AgentHub::with_config(
            db.clone(),
            AgentConfig::default(),
            Arc::new(|| 1_700_000_000_000),
        );
        let (notifier, worker) = Notifier::start(
            db.clone(),
            hub.clone(),
            Outbound::new().unwrap(),
            stop.clone(),
        );
        let worker_stop = CancellationToken::new();
        let idle = start(db.clone(), &hub, notifier.clone(), worker_stop.clone());
        worker_stop.cancel();
        timeout(Duration::from_secs(1), idle)
            .await
            .unwrap()
            .unwrap();
        Self {
            _dir: dir,
            db,
            notifier,
            messages,
            stop,
            workers: vec![http, worker],
        }
    }

    async fn settings(&self, value: IpChangeNotify) {
        self.db
            .write(move |tx| {
                tx.execute(
                    "UPDATE settings SET value=?1 WHERE key='ip_change_notify'",
                    [serde_json::to_string(&value)?],
                )?;
                Ok(())
            })
            .await
            .unwrap();
    }

    async fn message(&mut self) -> Value {
        timeout(Duration::from_secs(2), self.messages.recv())
            .await
            .unwrap()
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
    }
}

#[tokio::test]
async fn p5_ip_notify_reads_current_settings_and_keeps_event_raw_ip_variables() {
    let mut f = Fixture::new().await;
    notify(&f.db, &f.notifier, event()).await.unwrap();
    let value = f.message().await;
    assert_eq!(value["ipv4"], "198.51.100.2");
    assert_eq!(value["ipv6"], "2001:db8:2:3::2");
    assert_eq!(value["ip"], "198.51.100.2 2001:db8:2:3::2");
    let message = value["message"].as_str().unwrap();
    assert!(message.contains("192.0.*.* 2001:0db8:0000:0001:*:*:*:*"));
    assert!(message.contains("198.51.*.* 2001:0db8:0002:0003:*:*:*:*"));
    assert!(!message.contains("198.51.100.2"));
    f.settings(IpChangeNotify {
        show_full_ip: true,
        ..config()
    })
    .await;
    notify(&f.db, &f.notifier, event()).await.unwrap();
    assert!(f.message().await["message"]
        .as_str()
        .unwrap()
        .contains("198.51.100.2 2001:db8:2:3::2"));
    f.settings(IpChangeNotify {
        enabled: false,
        ..config()
    })
    .await;
    notify(&f.db, &f.notifier, event()).await.unwrap();
    assert!(timeout(Duration::from_millis(100), f.messages.recv())
        .await
        .is_err());
    f.settings(IpChangeNotify {
        notification_group_id: None,
        ..config()
    })
    .await;
    notify(&f.db, &f.notifier, event()).await.unwrap();
    assert!(timeout(Duration::from_millis(100), f.messages.recv())
        .await
        .is_err());
    f.settings(config()).await;
    f.db.write(|tx| {
        tx.execute("DELETE FROM nodes WHERE id=1", [])?;
        Ok(())
    })
    .await
    .unwrap();
    notify(&f.db, &f.notifier, event()).await.unwrap();
    assert!(timeout(Duration::from_millis(100), f.messages.recv())
        .await
        .is_err());
    f.close().await;
}

#[tokio::test]
async fn p5_ip_notify_continues_after_broadcast_lag_and_stops_without_replaying_lost_changes() {
    let mut f = Fixture::new().await;
    let (sender, receiver) = broadcast::channel(1);
    sender.send(NodeEvent::PublicIpChanged(event())).unwrap();
    let last = PublicIpChangedEvent {
        old_ipv4: event().ipv4,
        ipv4: Some("203.0.113.77".into()),
        old_ipv6: None,
        ipv6: None,
        ..event()
    };
    sender.send(NodeEvent::PublicIpChanged(last)).unwrap();
    let worker = tokio::spawn(run(
        f.db.clone(),
        f.notifier.clone(),
        receiver,
        f.stop.clone(),
    ));
    let value = f.message().await;
    assert_eq!(value["ipv4"], "203.0.113.77");
    assert_eq!(value["ipv6"], "");
    assert!(value["message"]
        .as_str()
        .unwrap()
        .contains("198.51.*.* → 203.0.*.*"));
    assert!(timeout(Duration::from_millis(100), f.messages.recv())
        .await
        .is_err());
    f.stop.cancel();
    timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(sender.send(NodeEvent::PublicIpChanged(event())).is_err());
    f.close().await;
}
