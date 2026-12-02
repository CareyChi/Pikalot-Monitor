use super::*;
use axum::{body::Body, http::Method};
use http_body_util::BodyExt;
use pikalot_core::{
    account::{self as core_account, CreatedSession},
    api_token::{self, TokenCreate},
    storage::{initialize, migrations, Database, InitOptions},
};
use serde_json::Value;
use std::{
    convert::Infallible,
    io::{self, Write},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tokio::{net::TcpListener, time::timeout};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;
const IP: &str = "192.0.2.1";
const PASSWORD: &str = "fixture-password";
const LIMIT: Duration = Duration::from_secs(5);
const HOLD_TOKEN: usize = 8;
const HOLD_USERINFO: usize = 9;

struct ExchangeGates {
    entered: Semaphore,
    token: Semaphore,
    userinfo: Semaphore,
}

struct Captured {
    path: String,
    headers: HeaderMap,
    body: Vec<u8>,
}

struct MockProvider {
    address: std::net::SocketAddr,
    mode: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Captured>>>,
    gates: Arc<ExchangeGates>,
    stop: CancellationToken,
    worker: tokio::task::JoinHandle<()>,
}

impl MockProvider {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mode = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let gates = Arc::new(ExchangeGates {
            entered: Semaphore::new(0),
            token: Semaphore::new(0),
            userinfo: Semaphore::new(0),
        });
        let stop = CancellationToken::new();
        let worker = {
            let mode = mode.clone();
            let requests = requests.clone();
            let gates = gates.clone();
            let stop = stop.clone();
            tokio::spawn(async move {
                let tasks = TaskTracker::new();
                loop {
                    let stream = tokio::select! {
                        () = stop.cancelled() => break,
                        accepted = listener.accept() => accepted.unwrap().0,
                    };
                    let mode = mode.clone();
                    let requests = requests.clone();
                    let gates = gates.clone();
                    let stopped = stop.clone();
                    tasks.spawn(async move {
                        let service = hyper::service::service_fn(move |request: Request<hyper::body::Incoming>| {
                            let mode = mode.clone();
                            let requests = requests.clone();
                            let gates = gates.clone();
                            async move {
                                let (parts, body) = request.into_parts();
                                let body = body.collect().await.unwrap().to_bytes().to_vec();
                                let path = parts.uri.path().to_owned();
                                requests.lock().unwrap().push(Captured { path: path.clone(), headers: parts.headers, body });
                                let mode = mode.load(Ordering::SeqCst);
                                let gate = match (path.as_str(), mode) {
                                    ("/token", HOLD_TOKEN) => Some(&gates.token),
                                    ("/user", HOLD_USERINFO) => Some(&gates.userinfo),
                                    _ => None,
                                };
                                if let Some(gate) = gate {
                                    gates.entered.add_permits(1);
                                    gate.acquire().await.unwrap().forget();
                                }
                                let (status, value) = match (path.as_str(), mode) {
                                    ("/token", 1) => (400, json!({"error":"fixture-client-secret fixture-access-token"})),
                                    ("/token", _) => (200, json!({"access_token":"fixture-access-token", "token_type":"bearer", "expires_in":3600})),
                                    ("/user", 2) => (200, json!({"data":{"id":true}})),
                                    ("/user", 3) => (200, json!({"data":{"id":42}})),
                                    ("/user", 4) => (302, json!({"private":"fixture-access-token"})),
                                    ("/user", 5) => (200, json!({"data":{"id":"external-two"}})),
                                    ("/user", 6) => (200, json!({"data":{"id":""}})),
                                    ("/user", 7) => (200, json!({"data":{"id":1.5}})),
                                    ("/user", _) => (200, json!({"data":{"id":"external-one"}})),
                                    _ => (404, Value::Null),
                                };
                                Ok::<_, Infallible>(Response::builder()
                                    .status(status)
                                    .header(header::CONTENT_TYPE, "application/json")
                                    .header(header::CONNECTION, "close")
                                    .header(header::LOCATION, "/must-not-follow")
                                    .body(Body::from(value.to_string())).unwrap())
                            }
                        });
                        let connection = hyper::server::conn::http1::Builder::new()
                            .serve_connection(hyper_util::rt::TokioIo::new(stream), service);
                        tokio::select! {
                            _ = connection => {}
                            () = stopped.cancelled() => {}
                        }
                    });
                }
                tasks.close();
                tasks.wait().await;
            })
        };
        Self {
            address,
            mode,
            requests,
            gates,
            stop,
            worker,
        }
    }

    fn definitions(&self) -> BTreeMap<String, toml::Table> {
        let table = toml::toml! {
            client_id = "fixture-client"
            client_secret = "fixture-client-secret"
            auth_url = "http://127.0.0.1/authorize"
            token_url = "http://127.0.0.1/token"
            scopes = ["profile", "email"]
            user_info_url = "http://127.0.0.1/user"
            user_id_path = "data.id"
        };
        let mut table = table;
        for (key, path) in [
            ("auth_url", "authorize"),
            ("token_url", "token"),
            ("user_info_url", "user"),
        ] {
            table.insert(
                key.into(),
                toml::Value::String(format!("http://{}/{path}", self.address)),
            );
        }
        BTreeMap::from([
            ("custom provider".into(), table.clone()),
            ("fixture".into(), table),
        ])
    }

    async fn shutdown(self) {
        self.stop.cancel();
        timeout(LIMIT, self.worker).await.unwrap().unwrap();
    }
}

struct App {
    _dir: tempfile::TempDir,
    database: Arc<Database>,
    router: Router,
    oauth: OAuth,
    provider: MockProvider,
    owner: CreatedSession,
    other: CreatedSession,
}

impl App {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oauth.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "panel.example:8008",
                agent_tls: false,
                site_name: "fixture",
                admin_user: "admin",
                password: Some(PASSWORD),
            },
        )
        .unwrap();
        let database = Arc::new(Database::open(path).unwrap());
        database.write(|tx| {
            tx.execute_batch(
                "INSERT INTO users (username, password_hash, role, agent_secret)
                 SELECT 'other', password_hash, 'admin', 'fixture-other-secret' FROM users WHERE id = 1;"
            )?;
            Ok(())
        }).await.unwrap();
        let owner = core_account::login(&database, "admin", PASSWORD, IP, NOW)
            .await
            .unwrap();
        let other = core_account::login(&database, "other", PASSWORD, IP, NOW)
            .await
            .unwrap();
        let auth = AuthContext::with_clock(database.clone(), Arc::new(|| NOW));
        let provider = MockProvider::start().await;
        let oauth = OAuth::new(provider.definitions(), outbound::Outbound::new().unwrap()).unwrap();
        let router = mount(crate::service::account::mount(Router::new()))
            .layer(Extension(oauth.clone()))
            .layer(Extension(auth))
            .layer(Extension(ClientIp(IP.parse().unwrap())));
        Self {
            _dir: dir,
            database,
            router,
            oauth,
            provider,
            owner,
            other,
        }
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        host: &str,
        https: bool,
        headers: HeaderMap,
        body: Option<Value>,
    ) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, host);
        for (name, value) in &headers {
            request = request.header(name, value);
        }
        let body = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let mut request = request.body(body).unwrap();
        request.extensions_mut().insert(IsHttps(https));
        timeout(LIMIT, self.router.clone().oneshot(request))
            .await
            .unwrap()
            .unwrap()
    }

    async fn begin(&self, kind: &str, session: Option<&CreatedSession>) -> String {
        let response = self
            .request(
                Method::GET,
                &format!("/api/v1/oauth2/fixture?type={kind}"),
                "panel.example",
                false,
                session_headers(session),
                None,
            )
            .await;
        assert_eq!(response.status(), StatusCode::FOUND);
        let url =
            reqwest::Url::parse(response.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .unwrap()
            .1
            .into_owned();
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with(&format!("{COOKIE_NAME}={state};")));
        assert!(cookie.contains("Max-Age=300"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
        assert!(!cookie.contains("Domain="));
        assert!(url.query_pairs().all(|(key, _)| key != "code_challenge"));
        state
    }

    async fn callback(
        &self,
        state: &str,
        cookie: Option<&str>,
        code: Option<&str>,
        session: Option<&CreatedSession>,
    ) -> Response {
        let mut url = reqwest::Url::parse("http://panel.example/api/v1/oauth2/callback").unwrap();
        url.query_pairs_mut().append_pair("state", state);
        if let Some(code) = code {
            url.query_pairs_mut().append_pair("code", code);
        }
        let mut headers = session_headers(session);
        if let Some(cookie) = cookie {
            let extra = format!("{COOKIE_NAME}={cookie}");
            headers.append(header::COOKIE, extra.parse().unwrap());
        }
        self.request(
            Method::GET,
            &format!("{}?{}", url.path(), url.query().unwrap()),
            "panel.example",
            false,
            headers,
            None,
        )
        .await
    }

    async fn shutdown(self) {
        self.provider.shutdown().await;
    }
}

fn session_headers(session: Option<&CreatedSession>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(session) = session {
        headers.insert(
            header::COOKIE,
            format!("pikalot_session={}", session.token)
                .parse()
                .unwrap(),
        );
        headers.insert("x-csrf-token", session.session.csrf_token.parse().unwrap());
    }
    headers
}

fn location(response: &Response) -> &str {
    response.headers()[header::LOCATION].to_str().unwrap()
}

async fn json_body(response: Response) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[derive(Clone)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);
impl Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

mod concurrency;
mod invariants;
mod routes;
