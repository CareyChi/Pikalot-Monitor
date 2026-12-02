use super::*;
use crate::service::agent::PublicIpChangedEvent;
use axum::{
    body::{to_bytes, Body},
    extract::Extension,
    http::{HeaderMap, Request as HttpRequest, StatusCode, Uri},
    routing::any,
    Router,
};
use pikalot_core::{
    ddns::{DdnsConfig, DdnsProfile},
    node_management::{self, NodePatch},
    storage::{initialize, migrations, InitOptions},
};
use serde_json::json;
use std::{collections::VecDeque, sync::Mutex};
use tokio::{
    net::TcpListener,
    sync::mpsc,
    time::{timeout, Duration},
};

mod api_tests;
mod dns_tests;

pub(super) async fn database() -> (tempfile::TempDir, Arc<Database>) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("ddns-server.db");
    initialize(
        &path,
        &[migrations::core()],
        InitOptions {
            panel_port: 8008,
            agent_address: "localhost:8008",
            agent_tls: false,
            site_name: "DDNS fixture",
            admin_user: "admin",
            password: Some("fixture-password"),
        },
    )
    .unwrap();
    let database = Arc::new(Database::open(path).unwrap());
    database
        .write(|tx| {
            for id in 1..=9 {
                tx.execute(
                    "INSERT INTO nodes(id,uuid,owner_id,name) VALUES(?1,?2,1,'fixture')",
                    (id, format!("ddns-{id}")),
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
    (directory, database)
}

pub(super) fn service(database: Arc<Database>, endpoint: &str) -> DdnsService {
    DdnsService {
        database,
        outbound: Outbound::new().unwrap(),
        endpoints: Endpoints {
            cloudflare: endpoint.parse().unwrap(),
            tencentcloud: endpoint.parse().unwrap(),
            he: endpoint.parse().unwrap(),
        },
    }
}

pub(super) fn profile(provider: &str) -> StoredProfile {
    StoredProfile {
        profile: DdnsProfile {
            id: 1,
            owner_id: 1,
            has_access_secret: true,
            created_at: 0,
            updated_at: 0,
            config: DdnsConfig {
                name: "fixture".into(),
                provider: provider.into(),
                domains: vec!["app.example.com".into()],
                access_id: Some("fake-id".into()),
                ..Default::default()
            },
        },
        access_secret: Some("fake-secret".into()),
    }
}

pub(super) struct Reply {
    status: StatusCode,
    body: String,
    release: Option<CancellationToken>,
}

impl Reply {
    pub(super) fn json(body: Value) -> Self {
        Self::text(200, body.to_string())
    }

    pub(super) fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap(),
            body: body.into(),
            release: None,
        }
    }

    fn waiting(release: &CancellationToken) -> Self {
        Self {
            status: StatusCode::OK,
            body: String::new(),
            release: Some(release.clone()),
        }
    }
}

pub(super) struct Captured {
    pub(super) method: String,
    pub(super) uri: Uri,
    pub(super) headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

impl Captured {
    pub(super) fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    pub(super) fn query(&self) -> HashMap<String, String> {
        Url::parse(&format!("http://localhost{}", self.uri))
            .unwrap()
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect()
    }
}

#[derive(Clone)]
struct Handler {
    replies: Arc<Mutex<VecDeque<Reply>>>,
    sent: mpsc::UnboundedSender<Captured>,
}

async fn capture(
    Extension(handler): Extension<Handler>,
    request: HttpRequest<Body>,
) -> (StatusCode, String) {
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, 1024 * 1024).await.unwrap().to_vec();
    let reply = handler
        .replies
        .lock()
        .unwrap()
        .pop_front()
        .expect("unexpected DDNS request");
    handler
        .sent
        .send(Captured {
            method: parts.method.to_string(),
            uri: parts.uri,
            headers: parts.headers,
            body,
        })
        .unwrap();
    if let Some(release) = reply.release {
        release.cancelled().await;
    }
    (reply.status, reply.body)
}

pub(super) struct Mock {
    pub(super) url: String,
    pub(super) received: mpsc::UnboundedReceiver<Captured>,
    replies: Arc<Mutex<VecDeque<Reply>>>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl Mock {
    pub(super) async fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let (sent, received) = mpsc::unbounded_channel();
        let replies = Arc::new(Mutex::new(replies.into()));
        let handler = Handler {
            replies: replies.clone(),
            sent,
        };
        let stop = CancellationToken::new();
        let stopping = stop.clone();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new()
                    .fallback(any(capture))
                    .layer(Extension(handler)),
            )
            .with_graceful_shutdown(stopping.cancelled_owned())
            .await
            .unwrap();
        });
        Self {
            url,
            received,
            replies,
            stop,
            task,
        }
    }

    pub(super) async fn next(&mut self) -> Captured {
        timeout(Duration::from_secs(5), self.received.recv())
            .await
            .unwrap()
            .unwrap()
    }

    pub(super) async fn shutdown(self) {
        assert!(
            self.replies.lock().unwrap().is_empty(),
            "unconsumed mock replies"
        );
        self.stop.cancel();
        timeout(Duration::from_secs(5), self.task)
            .await
            .unwrap()
            .unwrap();
    }
}

fn addresses() -> Addresses {
    Addresses {
        ipv4: Some("192.0.2.1".into()),
        ipv6: Some("2001:db8::1".into()),
    }
}

fn webhook_profile(url: &str) -> StoredProfile {
    let mut profile = profile("webhook");
    profile.profile.config.webhook_url = Some(url.into());
    profile.profile.config.webhook_method = Some("POST".into());
    profile.profile.config.webhook_body = Some(
        json!({
            "domain":"#DOMAIN#", "type":"#TYPE#", "ip":"#IP#",
            "id":"#ACCESS_ID#", "secret":"#ACCESS_SECRET#",
        })
        .to_string(),
    );
    profile
}

#[tokio::test]
async fn webhook_expands_all_variables_with_url_json_and_form_encoding() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![Reply::text(200, ""), Reply::text(200, "")]).await;
    let service = service(db, &mock.url);
    let mut profile = webhook_profile(&format!("{}?key=#ACCESS_SECRET#&type=#TYPE#", mock.url));
    profile.access_secret = Some("fixture \"&/?#IP#".into());
    profile.profile.config.access_id = Some("id #IP#".into());
    profile.profile.config.webhook_headers = Some(json!({"x-fixture":"#ACCESS_ID#"}).to_string());
    service
        .update_profile(&profile, &addresses(), None)
        .await
        .unwrap();
    let sent = mock.next().await;
    assert_eq!(sent.method, "POST");
    assert_eq!(sent.headers["x-fixture"], "id #IP#");
    assert_eq!(sent.query()["key"], "fixture \"&/?#IP#");
    assert_eq!(
        sent.json(),
        json!({
            "domain":"app.example.com", "type":"A", "ip":"192.0.2.1",
            "id":"id #IP#", "secret":"fixture \"&/?#IP#",
        })
    );
    profile.profile.config.webhook_content_type = Some("form".into());
    service
        .update_profile(&profile, &addresses(), None)
        .await
        .unwrap();
    let sent = mock.next().await;
    assert_eq!(
        sent.headers["content-type"],
        "application/x-www-form-urlencoded"
    );
    let mut url = Url::parse("http://localhost/").unwrap();
    url.set_query(Some(std::str::from_utf8(&sent.body).unwrap()));
    let fields: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(fields["secret"], "fixture \"&/?#IP#");
    assert_eq!(fields["domain"], "app.example.com");
    assert_eq!(fields["type"], "A");
    mock.shutdown().await;
}

#[tokio::test]
async fn retries_resume_at_the_failed_item_and_finish_all_a_before_aaaa() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![
        Reply::text(200, ""),
        Reply::text(500, "private"),
        Reply::text(200, ""),
        Reply::text(500, "private"),
        Reply::text(200, ""),
        Reply::text(200, ""),
    ])
    .await;
    let service = service(db, &mock.url);
    let mut profile = webhook_profile(&mock.url);
    profile.profile.config.domains = vec!["one.example.com".into(), "two.example.com".into()];
    profile.profile.config.enable_ipv6 = true;
    service
        .update_profile(&profile, &addresses(), None)
        .await
        .unwrap();
    let mut sent = Vec::new();
    for _ in 0..6 {
        let value = mock.next().await.json();
        sent.push((
            value["domain"].as_str().unwrap().to_owned(),
            value["type"].as_str().unwrap().to_owned(),
        ));
    }
    assert_eq!(
        sent,
        [
            ("one.example.com".into(), "A".into()),
            ("two.example.com".into(), "A".into()),
            ("two.example.com".into(), "A".into()),
            ("one.example.com".into(), "AAAA".into()),
            ("one.example.com".into(), "AAAA".into()),
            ("two.example.com".into(), "AAAA".into()),
        ]
    );
    mock.shutdown().await;
}

#[tokio::test]
async fn failed_a_uses_exact_attempt_limit_and_never_sends_aaaa() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start((0..3).map(|_| Reply::text(503, "private secret")).collect()).await;
    let service = service(db, &mock.url);
    let mut profile = webhook_profile(&mock.url);
    profile.profile.config.enable_ipv6 = true;
    let error = service
        .update_profile(&profile, &addresses(), None)
        .await
        .unwrap_err();
    assert_eq!(error, Failure::Http(OutboundError::Status(503)));
    assert!(!error.to_string().contains("secret"));
    for _ in 0..3 {
        assert_eq!(mock.next().await.json()["type"], "A");
    }
    mock.shutdown().await;
}

#[tokio::test]
async fn absent_or_disabled_families_and_dummy_never_send_requests() {
    let (_directory, db) = database().await;
    let mock = Mock::start(vec![]).await;
    let service = service(db, &mock.url);
    let mut profile = webhook_profile(&mock.url);
    service
        .update_profile(
            &profile,
            &Addresses {
                ipv4: None,
                ipv6: Some("2001:db8::1".into()),
            },
            None,
        )
        .await
        .unwrap();
    profile.profile.config.enable_ipv4 = false;
    service
        .update_profile(&profile, &addresses(), None)
        .await
        .unwrap();
    service
        .update_profile(&self::profile("dummy"), &addresses(), None)
        .await
        .unwrap();
    mock.shutdown().await;
}

fn event(node_id: i64, ip: &str) -> NodeEvent {
    NodeEvent::PublicIpChanged(PublicIpChangedEvent {
        node_id,
        old_ipv4: None,
        old_ipv6: None,
        old_use_ipv6_for_region: false,
        ipv4: Some(ip.into()),
        ipv6: None,
        use_ipv6_for_region: false,
        at_ms: 1,
    })
}

async fn assigned(database: &Database, config: DdnsConfig, ids: &[i64]) {
    let saved = ddns::save(database, None, 1, config, None, 0)
        .await
        .unwrap();
    for id in ids {
        node_management::update(
            database,
            *id,
            None,
            NodePatch {
                enable_ddns: Some(true),
                ddns_profile_ids: Some(vec![saved.id]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
}

async fn drained(sender: &broadcast::Sender<NodeEvent>) {
    timeout(Duration::from_secs(5), async {
        while !sender.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn worker_serializes_each_node_and_coalesces_to_latest_ip() {
    let (_directory, db) = database().await;
    let first = CancellationToken::new();
    let last = CancellationToken::new();
    let mut mock = Mock::start(vec![Reply::waiting(&first), Reply::waiting(&last)]).await;
    assigned(&db, webhook_profile(&mock.url).profile.config, &[1]).await;
    let service = service(db, &mock.url);
    let (events, receiver) = broadcast::channel(16);
    let stop = CancellationToken::new();
    let worker = tokio::spawn(service.run(receiver, stop.clone()));
    events.send(event(1, "192.0.2.1")).unwrap();
    assert_eq!(mock.next().await.json()["ip"], "192.0.2.1");
    events.send(event(1, "192.0.2.2")).unwrap();
    events.send(event(1, "192.0.2.3")).unwrap();
    drained(&events).await;
    assert!(mock.received.try_recv().is_err());
    first.cancel();
    assert_eq!(mock.next().await.json()["ip"], "192.0.2.3");
    stop.cancel();
    timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap();
    last.cancel();
    mock.shutdown().await;
}

#[tokio::test]
async fn worker_limits_cross_node_concurrency_and_cancels_inflight_on_stop() {
    let (_directory, db) = database().await;
    let release = CancellationToken::new();
    let mut mock = Mock::start((0..8).map(|_| Reply::waiting(&release)).collect()).await;
    assigned(
        &db,
        webhook_profile(&mock.url).profile.config,
        &(1..=9).collect::<Vec<_>>(),
    )
    .await;
    let service = service(db, &mock.url);
    let (events, receiver) = broadcast::channel(16);
    let stop = CancellationToken::new();
    let worker = tokio::spawn(service.run(receiver, stop.clone()));
    for node in 1..=9 {
        events
            .send(event(node, &format!("192.0.2.{node}")))
            .unwrap();
    }
    for _ in 0..8 {
        mock.next().await;
    }
    drained(&events).await;
    assert!(mock.received.try_recv().is_err());
    stop.cancel();
    timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(mock.received.try_recv().is_err());
    release.cancel();
    mock.shutdown().await;
}

fn cf_result(result: Value, pages: u64) -> Reply {
    Reply::json(json!({"success":true, "result":result, "result_info":{"total_pages":pages}}))
}

#[tokio::test]
async fn cloudflare_updates_all_pages_without_overwriting_proxy_or_notes() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![
        cf_result(json!([{"id":"zone","name":"example.com"}]), 1),
        cf_result(json!([{"id":"one","name":"app.example.com","type":"A","proxied":true,"comment":"keep"}]), 2),
        cf_result(json!({"id":"one"}), 1),
        cf_result(json!([{"id":"two","name":"app.example.com","type":"A","proxied":false,"comment":"keep two"}]), 2),
        cf_result(json!({"id":"two"}), 1),
    ]).await;
    cloudflare::update(
        &service(db, &mock.url),
        &profile("cloudflare"),
        "app.example.com",
        "example.com",
        "A",
        "192.0.2.1",
    )
    .await
    .unwrap();
    let zone = mock.next().await;
    assert_eq!(zone.headers["authorization"], "Bearer fake-secret");
    assert_eq!(zone.query()["name"], "example.com");
    for (page, record) in [("1", "one"), ("2", "two")] {
        let list = mock.next().await;
        assert_eq!(list.query()["page"], page);
        assert_eq!(list.query()["name.exact"], "app.example.com");
        assert_eq!(list.query()["type"], "A");
        assert_eq!(list.query()["order"], "created_on");
        let update = mock.next().await;
        assert_eq!(update.method, "PATCH");
        assert_eq!(
            update.uri.path(),
            format!("/zones/zone/dns_records/{record}")
        );
        assert_eq!(update.json(), json!({"content":"192.0.2.1","ttl":60}));
    }
    mock.shutdown().await;
}

#[tokio::test]
async fn cloudflare_creates_missing_records_as_dns_only_and_rejects_api_errors() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![
        cf_result(json!([{"id":"zone","name":"example.com"}]), 1),
        cf_result(json!([]), 1),
        cf_result(json!({"id":"new"}), 1),
        Reply::json(json!({"success":false,"errors":[{"message":"private-secret"}]})),
    ])
    .await;
    let service = service(db, &mock.url);
    let profile = profile("cloudflare");
    cloudflare::update(
        &service,
        &profile,
        "example.com",
        "example.com",
        "AAAA",
        "2001:db8::1",
    )
    .await
    .unwrap();
    mock.next().await;
    mock.next().await;
    let created = mock.next().await;
    assert_eq!(created.method, "POST");
    assert_eq!(
        created.json(),
        json!({
            "name":"example.com","type":"AAAA","content":"2001:db8::1","ttl":60,"proxied":false,
        })
    );
    let error = cloudflare::update(
        &service,
        &profile,
        "example.com",
        "example.com",
        "A",
        "192.0.2.1",
    )
    .await
    .unwrap_err();
    assert_eq!(error, Failure::Upstream);
    assert!(!error.to_string().contains("private-secret"));
    mock.next().await;
    mock.shutdown().await;
}

#[tokio::test]
async fn he_posts_explicit_node_ips_and_never_attempts_record_creation() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![
        Reply::text(200, "good 192.0.2.1"),
        Reply::text(200, "nochg 2001:db8::1"),
        Reply::text(200, "nohost"),
        Reply::text(200, "goodness"),
    ])
    .await;
    let service = service(db, &mock.url);
    let mut profile = profile("he");
    profile.access_secret = Some("secret &+#".into());
    for ip in ["192.0.2.1", "2001:db8::1"] {
        he::update(&service, &profile, "app.example.com", ip)
            .await
            .unwrap();
        let sent = mock.next().await;
        assert_eq!(sent.method, "POST");
        assert!(sent.uri.query().is_none());
        let mut url = Url::parse("http://localhost/").unwrap();
        url.set_query(Some(std::str::from_utf8(&sent.body).unwrap()));
        let fields: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(
            fields,
            HashMap::from([
                ("hostname".into(), "app.example.com".into()),
                ("password".into(), "secret &+#".into()),
                ("myip".into(), ip.into()),
            ])
        );
    }
    for _ in 0..2 {
        assert_eq!(
            he::update(&service, &profile, "app.example.com", "192.0.2.1")
                .await
                .unwrap_err(),
            Failure::Upstream
        );
        mock.next().await;
    }
    mock.shutdown().await;
}
