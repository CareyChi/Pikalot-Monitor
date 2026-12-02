use super::*;
use pikalot_core::api_token::{self, CreatedToken, TokenCreate};

async fn token(app: &App, scopes: &[&str], nodes: &[i64], days: i64) -> CreatedToken {
    api_token::create(
        &app.database,
        app.owner.session.user.id,
        TokenCreate {
            name: "relay".into(),
            scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
            server_ids: nodes.to_vec(),
            expires_in_days: days,
        },
        NOW,
    )
    .await
    .unwrap()
}

async fn bearer_request(app: &App, node: i64, kind: &str, token: &str) -> TcpStream {
    let body = if kind == "terminal" {
        json!({"cols":80,"rows":24}).to_string()
    } else {
        String::new()
    };
    let mut stream = TcpStream::connect(("127.0.0.1", app.port)).await.unwrap();
    stream.write_all(format!(
        "POST /api/v1/servers/{node}/{kind} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Real-IP: {WEB_IP}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        app.port, body.len()
    ).as_bytes()).await.unwrap();
    stream
}

async fn bearer_browser(
    app: &App,
    session: &str,
    kind: &str,
    token: &str,
) -> Result<Socket, StatusCode> {
    let mut req = format!(
        "ws://127.0.0.1:{}/api/v1/{kind}/{session}/ws",
        app.extra_port
    )
    .into_client_request()
    .unwrap();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    req.headers_mut().insert(
        header::ORIGIN,
        format!("http://127.0.0.1:{}", app.extra_port)
            .parse()
            .unwrap(),
    );
    req.headers_mut()
        .insert("x-real-ip", WEB_IP.parse().unwrap());
    match timeout(LIMIT, connect_async(req)).await.unwrap() {
        Ok((socket, _)) => Ok(socket),
        Err(Error::Http(response)) => Err(response.status()),
        Err(error) => panic!("握手未返回 HTTP 响应: {error}"),
    }
}

async fn provision(
    app: &App,
    node: i64,
    control: &mut Socket,
    kind: &str,
    token: &str,
) -> (String, Socket) {
    let pending = bearer_request(app, node, kind, token).await;
    let open = recv_open(control).await;
    let socket = app.data(&open.token).await.unwrap();
    (session_id(pending).await, socket)
}

#[tokio::test]
async fn bearer_terminal_and_files_forward_and_check_handshake_scopes() {
    let app = App::start(Relays::default()).await;
    let (node_id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let (other_id, _other) = app
        .register("member", agent::master_protocol_version(), true)
        .await;
    let allowed = token(&app, &["pikalot:server:*"], &[node_id], 0).await;
    let outside = token(&app, &["pikalot:server:*"], &[other_id], 1).await;
    let wrong = token(&app, &["pikalot:inventory:read"], &[node_id], 1).await;
    let principal = api_token::authenticate(&app.database, &allowed.token, NOW)
        .await
        .unwrap()
        .unwrap();
    let context = AuthContext::with_clock(app.database.clone(), Arc::new(|| NOW));
    assert!(matches!(
        verify_login(&context, &ApiAuth::Token(principal)).await,
        Ok(None)
    ));
    for kind in ["terminal", "files"] {
        let (session, mut node) =
            provision(&app, node_id, &mut control, kind, &allowed.token).await;
        assert_eq!(
            bearer_browser(&app, &session, kind, &wrong.token)
                .await
                .unwrap_err(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            bearer_browser(&app, &session, kind, &outside.token)
                .await
                .unwrap_err(),
            StatusCode::FORBIDDEN
        );
        let mut browser = bearer_browser(&app, &session, kind, &allowed.token)
            .await
            .unwrap();
        browser
            .send(Wire::Text("token request".into()))
            .await
            .unwrap();
        assert_eq!(frame(&mut node).await, Wire::Text("token request".into()));
        node.send(Wire::Binary(vec![1, 2, 3].into())).await.unwrap();
        assert_eq!(
            frame(&mut browser).await,
            Wire::Binary(vec![1, 2, 3].into())
        );
        browser.close(None).await.unwrap();
        closed(&mut node).await;
    }
    app.shutdown().await;
}

#[tokio::test]
async fn api_revocation_closes_either_credential_after_commit() {
    let app = App::start(Relays::default()).await;
    let (node_id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    for revoke_creator in [true, false] {
        let creator = token(&app, &["pikalot:server:*"], &[node_id], 1).await;
        let browser_token = token(&app, &["pikalot:server:*"], &[node_id], 1).await;
        let (session, mut node) =
            provision(&app, node_id, &mut control, "files", &creator.token).await;
        let mut browser = bearer_browser(&app, &session, "files", &browser_token.token)
            .await
            .unwrap();
        let revoked = if revoke_creator {
            creator.id
        } else {
            browser_token.id
        };
        assert_eq!(
            app.request(
                "DELETE",
                &format!("/api/v1/api-tokens/{revoked}"),
                Value::Null,
                &app.owner
            )
            .await
            .0,
            204
        );
        assert!(app
            .hub
            .relays()
            .registry
            .lock()
            .unwrap()
            .sessions
            .is_empty());
        tokio::join!(closed(&mut node), closed(&mut browser));
    }
    app.shutdown().await;
}

#[tokio::test]
async fn failed_revocation_keeps_streams_and_pending_revocation_releases_registry() {
    let app = App::start(Relays::default()).await;
    let (node_id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    let credential = token(&app, &["pikalot:server:*"], &[node_id], 1).await;
    let (session, mut node) =
        provision(&app, node_id, &mut control, "terminal", &credential.token).await;
    let mut browser = bearer_browser(&app, &session, "terminal", &credential.token)
        .await
        .unwrap();
    app.database.write(|tx| {
        tx.execute_batch("CREATE TRIGGER deny_token_delete BEFORE DELETE ON api_tokens BEGIN SELECT RAISE(ABORT, 'fixture'); END;")?;
        Ok(())
    }).await.unwrap();
    assert_eq!(
        app.request(
            "DELETE",
            &format!("/api/v1/api-tokens/{}", credential.id),
            Value::Null,
            &app.owner
        )
        .await
        .0,
        500
    );
    browser
        .send(Wire::Text("still active".into()))
        .await
        .unwrap();
    assert_eq!(frame(&mut node).await, Wire::Text("still active".into()));
    app.database
        .write(|tx| {
            tx.execute_batch("DROP TRIGGER deny_token_delete")?;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        app.request(
            "DELETE",
            &format!("/api/v1/api-tokens/{}", credential.id),
            Value::Null,
            &app.owner
        )
        .await
        .0,
        204
    );
    tokio::join!(closed(&mut node), closed(&mut browser));
    let pending_token = token(&app, &["pikalot:server:exec"], &[node_id], 1).await;
    let pending = bearer_request(&app, node_id, "terminal", &pending_token.token).await;
    let open = recv_open(&mut control).await;
    assert_eq!(
        app.request(
            "DELETE",
            &format!("/api/v1/api-tokens/{}", pending_token.id),
            Value::Null,
            &app.owner
        )
        .await
        .0,
        204
    );
    assert_eq!(response(pending).await.0, 401);
    assert!(app
        .hub
        .relays()
        .registry
        .lock()
        .unwrap()
        .sessions
        .is_empty());
    assert_eq!(
        app.data(&open.token).await.unwrap_err(),
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

#[tokio::test]
async fn direct_revocation_and_expiry_close_running_token_streams() {
    let app = App::start(Relays::default()).await;
    let (node_id, mut control) = app
        .register("owner", agent::master_protocol_version(), true)
        .await;
    for operation in ["delete", "expire", "demote"] {
        let credential = token(&app, &["pikalot:server:*"], &[node_id], 1).await;
        let (session, mut node) =
            provision(&app, node_id, &mut control, "files", &credential.token).await;
        let mut browser = bearer_browser(&app, &session, "files", &credential.token)
            .await
            .unwrap();
        let id = credential.id;
        app.database
            .write(move |tx| {
                match operation {
                    "delete" => {
                        tx.execute("DELETE FROM api_tokens WHERE id = ?1", [id])?;
                    }
                    "expire" => {
                        tx.execute(
                            "UPDATE api_tokens SET expires_at = ?1 WHERE id = ?2",
                            (NOW, id),
                        )?;
                    }
                    "demote" => {
                        tx.execute(
                            "UPDATE users SET role = 'member' WHERE username = 'owner'",
                            [],
                        )?;
                    }
                    _ => unreachable!(),
                }
                Ok(())
            })
            .await
            .unwrap();
        tokio::join!(closed(&mut node), closed(&mut browser));
    }
    app.shutdown().await;
}
