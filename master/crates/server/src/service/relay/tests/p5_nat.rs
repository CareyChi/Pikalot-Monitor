use super::*;
use pikalot_core::{
    api_token::{self, TokenCreate},
    nat::{self, NatConfig, NatRule, NatWrite},
};

impl App {
    async fn nat_rule(&self, node: i64, domain: &str) -> NatRule {
        nat::save(
            &self.database,
            NatWrite::Create {
                owner_id: self.owner.session.user.id,
            },
            api_token::NodeAccess::All,
            NatConfig {
                name: "fixture".into(),
                server_id: node,
                local_address: "127.0.0.1:8080".into(),
                domain: domain.into(),
                enabled: true,
            },
            Some("panel.example".into()),
            NOW,
            |_| {},
        )
        .await
        .unwrap()
    }

    async fn nat_token(&self, scopes: &[&str], nodes: &[i64]) -> String {
        api_token::create(
            &self.database,
            self.owner.session.user.id,
            TokenCreate {
                name: "nat fixture".into(),
                scopes: scopes.iter().map(|scope| (*scope).into()).collect(),
                server_ids: nodes.to_vec(),
                expires_in_days: 1,
            },
            NOW,
        )
        .await
        .unwrap()
        .token
    }

    async fn nat_api(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (u16, Value) {
        let auth = match token {
            Some(token) => format!("Authorization: Bearer {token}\r\n"),
            None => format!(
                "Cookie: pikalot_session={}\r\nX-CSRF-Token: {}\r\n",
                self.owner.token, self.owner.session.csrf_token
            ),
        };
        let body = body.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        stream.write_all(format!(
            "{method} {path} HTTP/1.1\r\nHost: panel.example\r\nX-Real-IP: {WEB_IP}\r\n{auth}Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ).as_bytes()).await.unwrap();
        response(stream).await
    }
}

fn rule_body(node: i64, domain: &str) -> Value {
    json!({
        "name":"fixture",
        "server_id":node,
        "local_address":"localhost:8080",
        "domain":domain
    })
}

#[tokio::test]
async fn nat_api_crud_defaults_fields_and_atomic_batch_delete() {
    let app = App::start_nat(Relays::default()).await;
    let (node, _control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (status, body) = app
        .nat_api("POST", "/api/v1/nat", None, rule_body(node, "App.Example."))
        .await;
    assert_eq!(status, 201, "{body}");
    let rule = &body["data"];
    let id = rule["id"].as_i64().unwrap();
    assert_eq!(rule["domain"], "app.example");
    assert_eq!(rule["enabled"], true);
    assert_eq!(rule["owner_id"], app.owner.session.user.id);
    assert_eq!(rule["created_at"], NOW);
    assert_eq!(rule["updated_at"], NOW);
    let (status, body) = app.nat_api("GET", "/api/v1/nat", None, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    let mut update = rule_body(node, "app.example");
    update["name"] = json!("renamed");
    assert_eq!(
        app.nat_api("PUT", &format!("/api/v1/nat/{id}"), None, update)
            .await
            .0,
        200
    );
    assert_eq!(
        app.nat_api(
            "POST",
            "/api/v1/nat/batch-delete",
            None,
            json!({"ids":[id,999]})
        )
        .await
        .0,
        404
    );
    assert_eq!(
        nat::list(&app.database, api_token::NodeAccess::All)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        app.nat_api(
            "POST",
            "/api/v1/nat/batch-delete",
            None,
            json!({"ids":[id,id]})
        )
        .await
        .0,
        204
    );
    assert!(nat::list(&app.database, api_token::NodeAccess::All)
        .await
        .unwrap()
        .is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn nat_api_validation_and_conflicts_return_contract_codes() {
    let app = App::start_nat(Relays::default()).await;
    let (node, _control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    app.database.write(|tx| {
        tx.execute_batch(
            "UPDATE settings SET value = '[\"reserved.example\"]' WHERE key = 'reserved_hosts';
             UPDATE settings SET value = '\"login.example:443\"' WHERE key = 'oauth2_callback_host';"
        )?;
        Ok(())
    }).await.unwrap();
    for domain in [
        "example.com",
        "reserved.example",
        "login.example",
        "panel.example",
    ] {
        let (status, body) = app
            .nat_api("POST", "/api/v1/nat", None, rule_body(node, domain))
            .await;
        assert_eq!(status, 409, "{domain}: {body}");
        assert_eq!(body["error"]["code"], "CONFLICT");
    }
    let (_, created) = app
        .nat_api("POST", "/api/v1/nat", None, rule_body(node, "app.example"))
        .await;
    let id = created["data"]["id"].as_i64().unwrap();
    assert_eq!(
        app.nat_api("POST", "/api/v1/nat", None, rule_body(node, "APP.EXAMPLE."))
            .await
            .0,
        409
    );
    for (key, value) in [
        ("name", json!("")),
        ("server_id", json!(999)),
        ("local_address", json!("https://localhost:80")),
        ("domain", json!("localhost")),
        ("enabled", json!("yes")),
    ] {
        let mut invalid = rule_body(node, "new.example");
        invalid[key] = value;
        let (status, body) = app.nat_api("POST", "/api/v1/nat", None, invalid).await;
        assert_eq!(status, 422, "{key}: {body}");
        assert!(body["error"]["fields"].get(key).is_some(), "{body}");
    }
    assert_eq!(
        app.nat_api("POST", "/api/v1/nat", None, json!(null))
            .await
            .0,
        400
    );
    assert_eq!(
        app.nat_api("POST", "/api/v1/nat", None, json!({})).await.0,
        422
    );
    assert_eq!(
        app.nat_api("PUT", "/api/v1/nat/999", None, json!({}))
            .await
            .0,
        404
    );
    assert_eq!(
        app.nat_api("PUT", &format!("/api/v1/nat/{id}"), None, json!({}))
            .await
            .0,
        422
    );
    assert_eq!(
        app.nat_api("POST", "/api/v1/nat/batch-delete", None, json!({"ids":[]}))
            .await
            .0,
        422
    );
    app.shutdown().await;
}

#[tokio::test]
async fn nat_api_token_scopes_and_resource_node_boundaries_are_enforced() {
    let app = App::start_nat(Relays::default()).await;
    let (one, _control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (two, _other) = app
        .register("member", agent::master_protocol_version(), true)
        .await;
    let first = app.nat_rule(one, "one.example").await;
    let second = app.nat_rule(two, "two.example").await;
    let wrong = app.nat_token(&["pikalot:cron:read"], &[]).await;
    for (method, path, body) in [
        ("GET", "/api/v1/nat".into(), Value::Null),
        ("POST", "/api/v1/nat".into(), rule_body(one, "new.example")),
        (
            "PUT",
            format!("/api/v1/nat/{}", first.id),
            rule_body(one, "new.example"),
        ),
        (
            "POST",
            "/api/v1/nat/batch-delete".into(),
            json!({"ids":[first.id]}),
        ),
    ] {
        assert_eq!(app.nat_api(method, &path, Some(&wrong), body).await.0, 403);
    }
    let limited = app.nat_token(&["pikalot:nat:*"], &[one]).await;
    let (status, list) = app
        .nat_api("GET", "/api/v1/nat", Some(&limited), Value::Null)
        .await;
    assert_eq!(status, 200);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"][0]["id"], first.id);
    assert_eq!(
        app.nat_api(
            "POST",
            "/api/v1/nat",
            Some(&limited),
            rule_body(two, "new.example")
        )
        .await
        .0,
        403
    );
    for body in [rule_body(one, "new.example"), json!({})] {
        assert_eq!(
            app.nat_api(
                "PUT",
                &format!("/api/v1/nat/{}", second.id),
                Some(&limited),
                body
            )
            .await
            .0,
            404
        );
    }
    assert_eq!(
        app.nat_api(
            "POST",
            "/api/v1/nat/batch-delete",
            Some(&limited),
            json!({"ids":[first.id,second.id]})
        )
        .await
        .0,
        404
    );
    assert_eq!(
        nat::list(&app.database, api_token::NodeAccess::All)
            .await
            .unwrap()
            .len(),
        2
    );
    let read = app.nat_token(&["pikalot:nat:read"], &[one]).await;
    assert_eq!(
        app.nat_api("GET", "/api/v1/nat", Some(&read), Value::Null)
            .await
            .0,
        200
    );
    assert_eq!(
        app.nat_api(
            "POST",
            "/api/v1/nat",
            Some(&read),
            rule_body(one, "new.example")
        )
        .await
        .0,
        403
    );
    let write = app.nat_token(&["pikalot:nat:write"], &[one]).await;
    assert_eq!(
        app.nat_api(
            "POST",
            "/api/v1/nat",
            Some(&write),
            rule_body(one, "new.example")
        )
        .await
        .0,
        201
    );
    assert_eq!(
        app.nat_api("GET", "/api/v1/nat", Some(&write), Value::Null)
            .await
            .0,
        403
    );
    let delete = app.nat_token(&["pikalot:nat:delete"], &[one]).await;
    assert_eq!(
        app.nat_api(
            "POST",
            "/api/v1/nat/batch-delete",
            Some(&delete),
            json!({"ids":[first.id]})
        )
        .await
        .0,
        204
    );
    app.shutdown().await;
}

async fn http_upstream<F, Fut>(
    handler: F,
) -> (
    std::net::SocketAddr,
    tokio::task::JoinHandle<Result<(), hyper::Error>>,
)
where
    F: FnOnce(axum::extract::Request<hyper::body::Incoming>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = axum::response::Response> + Send + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handler = Arc::new(Mutex::new(Some(handler)));
    let job = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        hyper::server::conn::http1::Builder::new()
            .serve_connection(
                hyper_util::rt::TokioIo::new(stream),
                hyper::service::service_fn(move |request| {
                    let handler = handler
                        .lock()
                        .unwrap()
                        .take()
                        .expect("每条隧道只有一个请求");
                    async move { Ok::<_, std::convert::Infallible>(handler(request).await) }
                }),
            )
            .with_upgrades()
            .await
    });
    (address, job)
}

async fn configure_upstream(
    app: &App,
    node: i64,
    domain: &str,
    address: std::net::SocketAddr,
) -> NatRule {
    let mut rule = app.nat_rule(node, domain).await;
    rule.config.local_address = address.to_string();
    nat::save(
        &app.database,
        NatWrite::Replace { id: rule.id },
        api_token::NodeAccess::All,
        rule.config,
        None,
        NOW,
        |_| {},
    )
    .await
    .unwrap()
}

async fn mock_node(app: &App, control: &mut Socket) -> (String, tokio::task::JoinHandle<()>) {
    let open = recv_open(control).await;
    assert_eq!(open.kind, StreamKind::Nat as i32);
    assert_eq!(open.cols, None);
    assert_eq!(open.rows, None);
    let local = TcpStream::connect(open.local_address.as_ref().unwrap())
        .await
        .unwrap();
    let mut socket = app.data(&open.token).await.unwrap();
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    let job = tokio::spawn(async move {
        {
            let (mut outgoing, mut incoming) = (&mut socket).split();
            let (mut local_in, mut local_out) = tokio::io::split(local);
            let from_local = async {
                let mut buffer = vec![0; 64 * 1024];
                loop {
                    let count = local_in.read(&mut buffer).await.unwrap_or(0);
                    if count == 0 {
                        return;
                    }
                    if outgoing
                        .send(Wire::Binary(buffer[..count].to_vec().into()))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            };
            let from_master = async {
                while let Some(Ok(message)) = incoming.next().await {
                    match message {
                        Wire::Binary(bytes) => {
                            assert!(bytes.len() <= 64 * 1024);
                            if local_out.write_all(&bytes).await.is_err() {
                                return;
                            }
                        }
                        Wire::Close(_) => return,
                        Wire::Ping(_) | Wire::Pong(_) => {}
                        other => panic!("NAT 应只传二进制: {other:?}"),
                    }
                }
            };
            tokio::select! {
                () = from_local => {}
                () = from_master => {}
            }
        }
        let _ = timeout(Duration::from_millis(100), socket.close(None)).await;
    });
    (open.token, job)
}

async fn visitor(
    app: &App,
) -> (
    hyper::client::conn::http1::SendRequest<axum::body::Body>,
    tokio::task::JoinHandle<()>,
) {
    let stream = TcpStream::connect(("127.0.0.1", app.port)).await.unwrap();
    let (sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    let driver = tokio::spawn(async move {
        let _ = connection.with_upgrades().await;
    });
    (sender, driver)
}

fn visitor_request(
    method: &str,
    host: &str,
    path: &str,
    body: axum::body::Body,
) -> axum::extract::Request {
    axum::extract::Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, host)
        .header("x-real-ip", WEB_IP)
        .body(body)
        .unwrap()
}

async fn complete_node(job: tokio::task::JoinHandle<()>) {
    timeout(LIMIT, job)
        .await
        .expect("节点数据连接没有回收")
        .unwrap();
}

#[tokio::test]
async fn nat_proxy_streams_large_chunked_bodies_and_preserves_http_headers() {
    use http_body_util::BodyExt;
    let app = App::start_nat(Relays::default()).await;
    let (node, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (request_progress, request_seen) = oneshot::channel();
    let (release_response, response_gate) = oneshot::channel();
    let (address, upstream) = http_upstream(move |mut request| async move {
        assert_eq!(request.method(), "POST");
        assert_eq!(request.uri(), "/api/v1/upstream?x=one%20two");
        assert_eq!(request.headers()[header::HOST], "App.Example.:9123");
        assert_eq!(request.headers()["x-test-header"], "unchanged");
        assert_eq!(request.headers()["x-forwarded-for"], "198.51.100.99");
        assert!(!request.headers().contains_key("x-forwarded-proto"));
        let first = request
            .body_mut()
            .frame()
            .await
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap();
        assert_eq!(first, "first");
        request_progress.send(()).unwrap();
        let remaining = request.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(remaining.len(), 2 * 1024 * 1024);
        assert!(remaining.iter().all(|byte| *byte == b'q'));
        let body = axum::body::Body::from_stream(futures_util::stream::unfold(
            (0, Some(response_gate)),
            |(stage, mut gate)| async move {
                match stage {
                    0 => Some((
                        Ok::<_, std::io::Error>(hyper::body::Bytes::from_static(b"start")),
                        (1, gate),
                    )),
                    1 => {
                        gate.take().unwrap().await.unwrap();
                        Some((
                            Ok(hyper::body::Bytes::from(vec![b'r'; 2 * 1024 * 1024])),
                            (2, None),
                        ))
                    }
                    _ => None,
                }
            },
        ));
        axum::response::Response::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CACHE_CONTROL, "public, max-age=123")
            .header(header::ETAG, "\"upstream\"")
            .body(body)
            .unwrap()
    })
    .await;
    configure_upstream(&app, node, "app.example", address).await;
    let (chunks, receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
    let body = axum::body::Body::from_stream(futures_util::stream::unfold(
        receiver,
        |mut receiver| async move {
            receiver
                .recv()
                .await
                .map(|chunk| (Ok::<_, std::io::Error>(chunk), receiver))
        },
    ));
    let (mut sender, driver) = visitor(&app).await;
    let mut request = visitor_request(
        "POST",
        "App.Example.:9123",
        "/api/v1/upstream?x=one%20two",
        body,
    );
    request
        .headers_mut()
        .insert(header::ACCEPT_ENCODING, "gzip, br".parse().unwrap());
    request
        .headers_mut()
        .insert("x-test-header", "unchanged".parse().unwrap());
    request
        .headers_mut()
        .insert("x-forwarded-for", "198.51.100.99".parse().unwrap());
    let pending = tokio::spawn(async move { sender.send_request(request).await.unwrap() });
    chunks.send(b"first".to_vec()).await.unwrap();
    let (_, node_job) = mock_node(&app, &mut control).await;
    timeout(LIMIT, request_seen).await.unwrap().unwrap();
    chunks.send(vec![b'q'; 2 * 1024 * 1024]).await.unwrap();
    drop(chunks);
    let mut response = timeout(LIMIT, pending).await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=123"
    );
    assert_eq!(response.headers()[header::ETAG], "\"upstream\"");
    assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
    let first = timeout(LIMIT, response.body_mut().frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_data()
        .unwrap();
    assert_eq!(first, "start");
    release_response.send(()).unwrap();
    let remaining = timeout(LIMIT, response.into_body().collect())
        .await
        .unwrap()
        .unwrap()
        .to_bytes();
    assert_eq!(remaining.len(), 2 * 1024 * 1024);
    assert!(remaining.iter().all(|byte| *byte == b'r'));
    complete_node(node_job).await;
    timeout(LIMIT, upstream).await.unwrap().unwrap().unwrap();
    timeout(LIMIT, driver).await.unwrap().unwrap();
    assert!(app.hub.relays().registry.lock().unwrap().nats.is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn nat_proxy_routes_paths_by_host_and_protects_current_panel_hosts() {
    use http_body_util::BodyExt;
    let app = App::start_nat(Relays::default()).await;
    let (node, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    for host in [
        "reserved.example",
        "future-agent.example",
        "login.example",
        "disabled.example",
    ] {
        let mut rule = app.nat_rule(node, host).await;
        if host == "disabled.example" {
            rule.config.enabled = false;
            nat::save(
                &app.database,
                NatWrite::Replace { id: rule.id },
                api_token::NodeAccess::All,
                rule.config,
                None,
                NOW,
                |_| {},
            )
            .await
            .unwrap();
        }
    }
    app.database.write(|tx| {
        tx.execute_batch(
            "UPDATE settings SET value = '[\"reserved.example\"]' WHERE key = 'reserved_hosts';
             UPDATE settings SET value = '\"future-agent.example:443\"' WHERE key = 'agent_address';
             UPDATE settings SET value = '\"login.example:443\"' WHERE key = 'oauth2_callback_host';"
        )?;
        Ok(())
    }).await.unwrap();
    for host in [
        "Reserved.Example.:5432",
        "future-agent.example",
        "login.example",
        "unknown.example",
        "disabled.example",
    ] {
        let (mut sender, driver) = visitor(&app).await;
        let response = sender
            .send_request(visitor_request(
                "GET",
                host,
                "/api/v1/health",
                axum::body::Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{host}");
        let value: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(value["data"]["status"], "ok");
        drop(sender);
        timeout(LIMIT, driver).await.unwrap().unwrap();
    }
    let mut previous = None;
    for path in ["/api/v1/health", "/agent/v1/ws", "/data/v1/live"] {
        let (address, upstream) = http_upstream(move |request| async move {
            assert_eq!(request.uri(), path);
            axum::response::Response::builder()
                .status(201)
                .header(header::CONNECTION, "close")
                .header(header::CACHE_CONTROL, "private, max-age=19")
                .body(axum::body::Body::from("upstream"))
                .unwrap()
        })
        .await;
        let rule = if let Some(rule) = nat::matching_rule(&app.database, "app.example".into())
            .await
            .unwrap()
        {
            let mut config = rule.config;
            config.local_address = address.to_string();
            nat::save(
                &app.database,
                NatWrite::Replace { id: rule.id },
                api_token::NodeAccess::All,
                config,
                None,
                NOW,
                |_| {},
            )
            .await
            .unwrap()
        } else {
            configure_upstream(&app, node, "app.example", address).await
        };
        assert_eq!(rule.config.local_address, address.to_string());
        let (mut sender, driver) = visitor(&app).await;
        let pending = tokio::spawn(async move {
            sender
                .send_request(visitor_request(
                    "GET",
                    "app.example",
                    path,
                    axum::body::Body::empty(),
                ))
                .await
                .unwrap()
        });
        let (token, node_job) = mock_node(&app, &mut control).await;
        assert_ne!(previous.as_deref(), Some(token.as_str()));
        previous = Some(token);
        let response = timeout(LIMIT, pending).await.unwrap().unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, max-age=19"
        );
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "upstream"
        );
        complete_node(node_job).await;
        timeout(LIMIT, upstream).await.unwrap().unwrap().unwrap();
        timeout(LIMIT, driver).await.unwrap().unwrap();
    }
    app.shutdown().await;
}

mod lifecycle;
