use super::*;
use http_body_util::BodyExt;

async fn no_nat_sessions(app: &App) {
    timeout(LIMIT, async {
        while !app.hub.relays().registry.lock().unwrap().nats.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("NAT 会话未回收");
}

#[tokio::test]
async fn nat_proxy_errors_hide_details_and_expired_data_tokens_are_rejected() {
    let app = App::start_nat(Relays {
        nat_wait: Duration::from_millis(150),
        ..Relays::default()
    })
    .await;
    assert_eq!(Relays::default().nat_wait, Duration::from_secs(30));
    let (node, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (_, mut other) = app
        .register("member", agent::master_protocol_version(), true)
        .await;
    app.nat_rule(node, "app.example").await;
    for code in [
        StreamErrorCode::StreamErrorDisabled,
        StreamErrorCode::StreamErrorUnsupported,
        StreamErrorCode::StreamErrorFailed,
    ] {
        let (mut sender, driver) = visitor(&app).await;
        let mut pending = tokio::spawn(async move {
            sender
                .send_request(visitor_request(
                    "GET",
                    "app.example",
                    "/",
                    axum::body::Body::empty(),
                ))
                .await
                .unwrap()
        });
        let open = recv_open(&mut control).await;
        let error = StreamError {
            token: open.token.clone(),
            code: code as i32,
            detail: "private-local-host:1234 secret fixture".into(),
        };
        if code == StreamErrorCode::StreamErrorDisabled {
            send_control(&mut other, Payload::StreamError(error.clone())).await;
            assert!(timeout(Duration::from_millis(25), &mut pending)
                .await
                .is_err());
        }
        send_control(&mut control, Payload::StreamError(error)).await;
        let response = timeout(LIMIT, pending).await.unwrap().unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "Bad Gateway\n"
        );
        assert_eq!(
            app.data(&open.token).await.unwrap_err(),
            StatusCode::NOT_FOUND
        );
        timeout(LIMIT, driver).await.unwrap().unwrap();
    }
    let (mut sender, driver) = visitor(&app).await;
    let pending = tokio::spawn(async move {
        sender
            .send_request(visitor_request(
                "GET",
                "app.example",
                "/",
                axum::body::Body::empty(),
            ))
            .await
            .unwrap()
    });
    let open = recv_open(&mut control).await;
    let response = timeout(LIMIT, pending).await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "Gateway Timeout\n"
    );
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    timeout(LIMIT, driver).await.unwrap().unwrap();
    app.hub.remove_node(node);
    let (mut sender, driver) = visitor(&app).await;
    let response = sender
        .send_request(visitor_request(
            "GET",
            "app.example",
            "/",
            axum::body::Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "Bad Gateway\n"
    );
    drop(sender);
    timeout(LIMIT, driver).await.unwrap().unwrap();
    no_nat_sessions(&app).await;
    app.shutdown().await;

    let app = App::start_nat(Relays::default()).await;
    let (node, _control) = app
        .register("owner", agent::master_protocol_version() + 1, true)
        .await;
    app.nat_rule(node, "app.example").await;
    let (mut sender, driver) = visitor(&app).await;
    let response = sender
        .send_request(visitor_request(
            "GET",
            "app.example",
            "/",
            axum::body::Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "Bad Gateway\n"
    );
    drop(sender);
    timeout(LIMIT, driver).await.unwrap().unwrap();
    no_nat_sessions(&app).await;
    app.shutdown().await;
}

#[tokio::test]
async fn nat_proxy_rejects_text_and_oversized_node_messages() {
    let app = App::start_nat(Relays::default()).await;
    let (node, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    app.nat_rule(node, "app.example").await;
    for frame in [
        Wire::Text("not a NAT byte stream".into()),
        Wire::Binary(vec![0; FRAME_LIMIT + 1].into()),
    ] {
        let (mut sender, driver) = visitor(&app).await;
        let pending = tokio::spawn(async move {
            sender
                .send_request(visitor_request(
                    "GET",
                    "app.example",
                    "/",
                    axum::body::Body::empty(),
                ))
                .await
                .unwrap()
        });
        let open = recv_open(&mut control).await;
        let mut data = app.data(&open.token).await.unwrap();
        data.send(frame).await.unwrap();
        let response = timeout(LIMIT, pending).await.unwrap().unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "Bad Gateway\n"
        );
        timeout(LIMIT, async {
            while let Some(Ok(frame)) = data.next().await {
                if matches!(frame, Wire::Close(_)) {
                    break;
                }
            }
        })
        .await
        .unwrap();
        timeout(LIMIT, driver).await.unwrap().unwrap();
        no_nat_sessions(&app).await;
    }
    app.shutdown().await;
}

#[tokio::test]
async fn nat_proxy_checks_visitor_waf_for_agent_and_data_paths_before_opening_a_stream() {
    let app = App::start_nat(Relays::default()).await;
    let (node, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    app.nat_rule(node, "app.example").await;
    pikalot_core::waf::block_ips(&app.database, vec![WEB_IP.parse().unwrap()], NOW)
        .await
        .unwrap();
    for path in ["/", "/api/v1/health", "/agent/v1/ws", "/data/v1/live"] {
        let (mut sender, driver) = visitor(&app).await;
        let response = sender
            .send_request(visitor_request(
                "GET",
                "app.example",
                path,
                axum::body::Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        let body: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(body["error"]["code"], "BLOCKED");
        drop(sender);
        timeout(LIMIT, driver).await.unwrap().unwrap();
    }
    assert!(timeout(Duration::from_millis(25), control.next())
        .await
        .is_err());
    assert!(app.hub.relays().registry.lock().unwrap().nats.is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn nat_proxy_releases_both_ends_on_rule_node_visitor_and_listener_changes() {
    for operation in [
        "disable",
        "delete",
        "reroute",
        "node-delete",
        "visitor",
        "disconnect",
        "replace",
        "port",
        "shutdown",
        "block",
    ] {
        let app = App::start_nat(Relays::default()).await;
        let (node, mut control) = app
            .register("owner", agent::master_protocol_version(), true)
            .await;
        let (chunks, receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(2);
        let (address, upstream) = http_upstream(move |_| async move {
            let body = axum::body::Body::from_stream(futures_util::stream::unfold(
                receiver,
                |mut receiver| async move {
                    receiver
                        .recv()
                        .await
                        .map(|chunk| (Ok::<_, std::io::Error>(chunk), receiver))
                },
            ));
            axum::response::Response::new(body)
        })
        .await;
        let rule = configure_upstream(&app, node, "app.example", address).await;
        let (mut sender, driver) = visitor(&app).await;
        let pending = tokio::spawn(async move {
            sender
                .send_request(visitor_request(
                    "GET",
                    "app.example",
                    "/",
                    axum::body::Body::empty(),
                ))
                .await
                .unwrap()
        });
        let (_, node_job) = mock_node(&app, &mut control).await;
        chunks.send(b"start".to_vec()).await.unwrap();
        let response = timeout(LIMIT, pending).await.unwrap().unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body();
        let first = timeout(LIMIT, body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap();
        assert_eq!(first, "start");

        let mut config = serde_json::to_value(&rule.config).unwrap();
        config["name"] = json!("renamed");
        assert_eq!(
            app.nat_api(
                "PUT",
                &format!("/api/v1/nat/{}", rule.id),
                None,
                config.clone()
            )
            .await
            .0,
            200
        );
        chunks.send(b"after-name".to_vec()).await.unwrap();
        let continued = timeout(LIMIT, body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data()
            .unwrap();
        assert_eq!(continued, "after-name");

        let mut replacement = None;
        match operation {
            "disable" | "reroute" => {
                if operation == "disable" {
                    config["enabled"] = json!(false);
                } else {
                    config["local_address"] = json!("127.0.0.1:9");
                }
                assert_eq!(
                    app.nat_api("PUT", &format!("/api/v1/nat/{}", rule.id), None, config)
                        .await
                        .0,
                    200
                );
            }
            "delete" => {
                assert_eq!(
                    app.nat_api(
                        "POST",
                        "/api/v1/nat/batch-delete",
                        None,
                        json!({"ids":[rule.id]})
                    )
                    .await
                    .0,
                    204
                );
            }
            "node-delete" => {
                assert_eq!(
                    app.request(
                        "POST",
                        "/api/v1/servers/batch-delete",
                        json!({"ids":[node],"uninstall":false}),
                        &app.owner
                    )
                    .await
                    .0,
                    204
                );
                let rules = nat::list(&app.database, api_token::NodeAccess::All)
                    .await
                    .unwrap();
                assert_eq!(rules.len(), 1);
                assert!(!rules[0].config.enabled);
            }
            "visitor" => {
                driver.abort();
            }
            "disconnect" => {
                drop(control);
            }
            "replace" => {
                replacement = Some(
                    app.register("owner", agent::master_protocol_version(), true)
                        .await
                        .1,
                );
            }
            "port" => {
                timeout(LIMIT, app.listeners.close_port(app.port))
                    .await
                    .unwrap()
                    .unwrap();
            }
            "shutdown" => {
                app.hub.relays().stop();
            }
            "block" => {
                assert_eq!(
                    app.request(
                        "POST",
                        "/api/v1/online-users/batch-block",
                        json!({"ips":[WEB_IP]}),
                        &app.other
                    )
                    .await
                    .0,
                    204
                );
            }
            _ => unreachable!(),
        }
        let ended = timeout(LIMIT, body.frame()).await.expect(operation);
        assert!(
            ended.is_none_or(|frame| frame.is_err()),
            "{operation}: expected closed response"
        );
        drop(body);
        complete_node(node_job).await;
        no_nat_sessions(&app).await;
        drop(chunks);
        let _ = timeout(LIMIT, upstream).await.unwrap().unwrap();
        if operation == "visitor" {
            assert!(driver.await.unwrap_err().is_cancelled());
        } else {
            timeout(LIMIT, driver).await.unwrap().unwrap();
        }
        drop(replacement);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn nat_proxy_websocket_upgrade_forwards_frames_and_closes_either_direction() {
    for upstream_closes in [false, true] {
        let app = App::start_nat(Relays::default()).await;
        let (node, mut control) = app
            .register("owner", agent::master_protocol_version(), true)
            .await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        configure_upstream(&app, node, "app.example", address).await;
        let upstream = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            for expected in [
                Wire::Text("hello".into()),
                Wire::Binary(vec![7; 70_000].into()),
            ] {
                let message = timeout(LIMIT, socket.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                assert_eq!(message, expected);
                socket.send(message).await.unwrap();
            }
            if upstream_closes {
                socket.close(None).await.unwrap();
            } else {
                assert!(matches!(
                    timeout(LIMIT, socket.next()).await.unwrap(),
                    Some(Ok(Wire::Close(_))) | None
                ));
            }
        });
        let mut request = format!("ws://127.0.0.1:{}/socket?x=1", app.port)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert(header::HOST, "App.Example.:8443".parse().unwrap());
        request
            .headers_mut()
            .insert("x-real-ip", WEB_IP.parse().unwrap());
        let visitor = tokio::spawn(async move { connect_async(request).await.unwrap().0 });
        let (_, node_job) = mock_node(&app, &mut control).await;
        let mut socket = timeout(LIMIT, visitor).await.unwrap().unwrap();
        for message in [
            Wire::Text("hello".into()),
            Wire::Binary(vec![7; 70_000].into()),
        ] {
            socket.send(message.clone()).await.unwrap();
            assert_eq!(frame(&mut socket).await, message);
        }
        if upstream_closes {
            closed(&mut socket).await;
        } else {
            socket.close(None).await.unwrap();
        }
        timeout(LIMIT, upstream).await.unwrap().unwrap();
        complete_node(node_job).await;
        no_nat_sessions(&app).await;
        app.shutdown().await;
    }
}
