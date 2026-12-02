use super::*;

impl App {
    pub(super) async fn oauth_login(&self) -> CreatedSession {
        let state = self.begin("login", None).await;
        let response = self
            .callback(&state, Some(&state), Some("fixture-code"), None)
            .await;
        assert_eq!(location(&response), "/admin/servers");
        let cookie = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find(|value| value.starts_with("pikalot_session="))
            .unwrap();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Strict"));
        let token = cookie
            .split(';')
            .next()
            .unwrap()
            .split_once('=')
            .unwrap()
            .1
            .to_owned();
        let lookup = core_account::authenticate_session(&self.database, &token, IP, NOW)
            .await
            .unwrap();
        let core_account::SessionLookup::Valid(session) = lookup else {
            panic!("OAuth 未建立有效会话");
        };
        CreatedSession { token, session }
    }
}

#[tokio::test]
async fn oauth_provider_names_start_hosts_cookie_flags_and_bind_authentication_follow_the_contract()
{
    let app = App::start().await;
    let list = app
        .request(
            Method::GET,
            "/api/v1/oauth2",
            "panel.example",
            false,
            HeaderMap::new(),
            None,
        )
        .await;
    assert_eq!(
        json_body(list).await,
        json!({"data":{"providers":["custom provider", "fixture"]}})
    );
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/missing",
            "panel.example",
            false,
            HeaderMap::new(),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/fixture?type=invalid",
            "panel.example",
            false,
            HeaderMap::new(),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json_body(response).await["error"]["fields"]["type"],
        "invalid"
    );
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/fixture?type=bind",
            "panel.example",
            false,
            HeaderMap::new(),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/fixture",
            "panel.example:9443",
            true,
            HeaderMap::new(),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert!(response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .contains("; Secure"));
    let url = reqwest::Url::parse(location(&response)).unwrap();
    let pairs: BTreeMap<_, _> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    assert_eq!(
        pairs["redirect_uri"],
        "https://panel.example:9443/api/v1/oauth2/callback"
    );
    assert_eq!(pairs["scope"], "profile email");

    app.database.write(|tx| {
        tx.execute("UPDATE settings SET value = '\"login.example:9443\"' WHERE key = 'oauth2_callback_host'", [])?;
        Ok(())
    }).await.unwrap();
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/fixture?type=bind",
            "panel.example",
            true,
            session_headers(Some(&app.owner)),
            None,
        )
        .await;
    assert_eq!(
        location(&response),
        "https://login.example:9443/api/v1/oauth2/fixture?type=bind"
    );
    assert!(!response.headers().contains_key(header::SET_COOKIE));
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/fixture?type=bind",
            "login.example:9443",
            true,
            HeaderMap::new(),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/fixture?type=bind",
            "Login.Example:8080",
            true,
            session_headers(Some(&app.owner)),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::FOUND);
    let url = reqwest::Url::parse(location(&response)).unwrap();
    assert_eq!(
        url.query_pairs()
            .find(|(key, _)| key == "redirect_uri")
            .unwrap()
            .1,
        "https://login.example:9443/api/v1/oauth2/callback"
    );
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/custom%20provider?type=login",
            "login.example.:8080",
            true,
            HeaderMap::new(),
            None,
        )
        .await;
    assert_eq!(
        location(&response),
        "https://login.example:9443/api/v1/oauth2/custom%20provider?type=login"
    );
    assert!(!response.headers().contains_key(header::SET_COOKIE));
    let mut duplicate_host = HeaderMap::new();
    duplicate_host.insert(header::HOST, "other.example".parse().unwrap());
    let response = app
        .request(
            Method::GET,
            "/api/v1/oauth2/fixture",
            "panel.example",
            false,
            duplicate_host,
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(app.provider.requests.lock().unwrap().is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn oauth_binding_uses_the_initiator_then_login_creates_a_session_and_replay_is_rejected() {
    let app = App::start().await;
    let state = app.begin("bind", Some(&app.owner)).await;
    app.database
        .write(|tx| {
            tx.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'oauth2_callback_host'",
                [serde_json::to_string("changed.example:9443")?],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let response = app
        .callback(&state, Some(&state), Some("fixture-code"), Some(&app.other))
        .await;
    assert_eq!(location(&response), "/admin/profile");
    assert!(response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
    let profile = app
        .request(
            Method::GET,
            "/api/v1/profile",
            "panel.example",
            false,
            session_headers(Some(&app.owner)),
            None,
        )
        .await;
    assert_eq!(
        json_body(profile).await["data"]["oauth_bindings"],
        json!(["fixture"])
    );
    assert!(
        core_account::get_profile(&app.database, app.other.session.user.id)
            .await
            .unwrap()
            .unwrap()
            .oauth_bindings
            .is_empty()
    );
    let response = app
        .callback(&state, Some(&state), Some("fixture-code"), None)
        .await;
    assert_eq!(location(&response), "/login?oauth_error=invalid_state");
    {
        let requests = app.provider.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let token_form = reqwest::Url::parse(&format!(
            "http://fixture/?{}",
            String::from_utf8(requests[0].body.clone()).unwrap()
        ))
        .unwrap();
        assert_eq!(
            token_form
                .query_pairs()
                .find(|(key, _)| key == "redirect_uri")
                .unwrap()
                .1,
            "http://panel.example/api/v1/oauth2/callback"
        );
    }
    app.database
        .write(|tx| {
            tx.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'oauth2_callback_host'",
                [serde_json::to_string("")?],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let session = app.oauth_login().await;
    assert_eq!(session.session.user.id, app.owner.session.user.id);
    let response = app
        .request(
            Method::GET,
            "/api/v1/session",
            "panel.example",
            false,
            session_headers(Some(&session)),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        json_body(response).await["data"]["user"]["id"],
        app.owner.session.user.id
    );
    app.shutdown().await;
}

#[tokio::test]
async fn oauth_unbound_login_and_repeated_or_foreign_bindings_do_not_create_or_replace_accounts() {
    let app = App::start().await;
    oauth::bind(&app.database, 1, "fixture".into(), "external-one".into())
        .await
        .unwrap();
    app.provider.mode.store(5, Ordering::SeqCst);
    let state = app.begin("login", None).await;
    let response = app
        .callback(&state, Some(&state), Some("fixture-code"), None)
        .await;
    assert_eq!(location(&response), "/login?oauth_error=not_bound");
    assert!(response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .all(|value| !value.to_str().unwrap().starts_with("pikalot_session=")));
    for (mode, user) in [(0, &app.other), (5, &app.owner)] {
        app.provider.mode.store(mode, Ordering::SeqCst);
        let state = app.begin("bind", Some(user)).await;
        let response = app
            .callback(&state, Some(&state), Some("fixture-code"), None)
            .await;
        assert_eq!(
            location(&response),
            "/admin/profile?oauth_error=already_bound"
        );
    }
    app.database
        .read(|connection| {
            assert_eq!(
                connection
                    .query_row("SELECT count(*) FROM users", [], |row| row.get::<_, i64>(0))?,
                2
            );
            assert_eq!(
                connection.query_row("SELECT count(*) FROM oauth_bindings", [], |row| row
                    .get::<_, i64>(0))?,
                1
            );
            assert_eq!(
                connection.query_row(
                    "SELECT external_id FROM oauth_bindings WHERE user_id = 1",
                    [],
                    |row| row.get::<_, String>(0)
                )?,
                "external-one"
            );
            assert_eq!(
                connection.query_row("SELECT count(*) FROM sessions", [], |row| row
                    .get::<_, i64>(0))?,
                2
            );
            assert_eq!(
                connection.query_row("SELECT count(*) FROM waf_records", [], |row| row
                    .get::<_, i64>(0))?,
                0
            );
            Ok(())
        })
        .await
        .unwrap();
    app.shutdown().await;
}

#[tokio::test]
async fn oauth_missing_mismatched_duplicate_or_expired_state_cookies_never_exchange_a_code() {
    let app = App::start().await;
    let state = app.begin("login", None).await;
    for cookie in [None, Some("wrong-cookie")] {
        let response = app
            .callback(&state, cookie, Some("fixture-code"), None)
            .await;
        assert_eq!(location(&response), "/login?oauth_error=invalid_state");
    }
    let mut headers = HeaderMap::new();
    let cookie: HeaderValue = format!("{COOKIE_NAME}={state}").parse().unwrap();
    headers.append(header::COOKIE, cookie.clone());
    headers.append(header::COOKIE, cookie);
    let response = app
        .request(
            Method::GET,
            &format!("/api/v1/oauth2/callback?state={state}&code=fixture-code"),
            "panel.example",
            false,
            headers,
            None,
        )
        .await;
    assert_eq!(location(&response), "/login?oauth_error=invalid_state");
    assert!(app.provider.requests.lock().unwrap().is_empty());
    assert!(app
        .oauth
        .states
        .lock()
        .unwrap()
        .take(&state, Instant::now() + Duration::from_secs(300))
        .is_none());
    let response = app
        .callback(&state, Some(&state), Some("fixture-code"), None)
        .await;
    assert_eq!(location(&response), "/login?oauth_error=invalid_state");
    assert!(app.provider.requests.lock().unwrap().is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn oauth_profile_password_switch_and_unbind_enforce_the_last_binding_and_reject_bearer() {
    let app = App::start().await;
    let response = app
        .request(
            Method::PATCH,
            "/api/v1/profile",
            "panel.example",
            false,
            session_headers(Some(&app.owner)),
            Some(json!({"old_password":PASSWORD,"reject_password":true})),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let response = app
        .request(
            Method::POST,
            "/api/v1/oauth2/fixture/unbind",
            "panel.example",
            false,
            session_headers(Some(&app.owner)),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    oauth::bind(&app.database, 1, "fixture".into(), "external-one".into())
        .await
        .unwrap();
    let token = api_token::create(
        &app.database,
        1,
        TokenCreate {
            name: "fixture".into(),
            scopes: vec!["pikalot:*".into()],
            server_ids: Vec::new(),
            expires_in_days: 1,
        },
        NOW,
    )
    .await
    .unwrap()
    .token;
    let mut bearer = session_headers(Some(&app.owner));
    bearer.insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    let response = app
        .request(
            Method::POST,
            "/api/v1/oauth2/fixture/unbind",
            "panel.example",
            false,
            bearer,
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = app
        .request(
            Method::PATCH,
            "/api/v1/profile",
            "panel.example",
            false,
            session_headers(Some(&app.owner)),
            Some(json!({"old_password":PASSWORD,"reject_password":true})),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(matches!(
        core_account::authenticate_session(&app.database, &app.owner.token, IP, NOW)
            .await
            .unwrap(),
        core_account::SessionLookup::InvalidOrExpired
    ));
    let session = app.oauth_login().await;
    let profile = app
        .request(
            Method::GET,
            "/api/v1/profile",
            "panel.example",
            false,
            session_headers(Some(&session)),
            None,
        )
        .await;
    let profile = json_body(profile).await;
    assert_eq!(profile["data"]["reject_password"], true);
    assert_eq!(profile["data"]["oauth_bindings"], json!(["fixture"]));
    let response = app
        .request(
            Method::POST,
            "/api/v1/oauth2/fixture/unbind",
            "panel.example",
            false,
            session_headers(Some(&session)),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let response = app
        .request(
            Method::PATCH,
            "/api/v1/profile",
            "panel.example",
            false,
            session_headers(Some(&session)),
            Some(json!({"old_password":PASSWORD,"reject_password":false})),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let session = core_account::login(&app.database, "admin", PASSWORD, IP, NOW)
        .await
        .unwrap();
    for provider in ["fixture", "removed"] {
        if provider == "removed" {
            oauth::bind(&app.database, 1, provider.into(), "legacy".into())
                .await
                .unwrap();
        }
        let response = app
            .request(
                Method::POST,
                &format!("/api/v1/oauth2/{provider}/unbind"),
                "panel.example",
                false,
                session_headers(Some(&session)),
                None,
            )
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }
    app.shutdown().await;
}

#[tokio::test]
async fn oauth_callback_failures_use_existing_waf_identifiers_and_never_log_provider_credentials() {
    let app = App::start().await;
    let logs = LogBuffer(Arc::default());
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(logs.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let state = app.begin("login", None).await;
    let response = app.callback(&state, Some(&state), None, None).await;
    assert_eq!(location(&response), "/login?oauth_error=exchange_failed");
    assert!(app.provider.requests.lock().unwrap().is_empty());
    for mode in [1, 2] {
        app.provider.mode.store(mode, Ordering::SeqCst);
        let state = app.begin("login", None).await;
        let response = app
            .callback(&state, Some(&state), Some("fixture-code"), None)
            .await;
        assert_eq!(location(&response), "/login?oauth_error=exchange_failed");
        assert!(response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0"));
    }
    let state = app.begin("bind", Some(&app.owner)).await;
    let response = app.callback(&state, Some(&state), None, None).await;
    assert_eq!(
        location(&response),
        "/admin/profile?oauth_error=exchange_failed"
    );
    app.database.read(|connection| {
        for (identifier, count) in [("unknown_user", 3), ("user:1", 1)] {
            let (actual, reason) = connection.query_row(
                "SELECT count, last_reason FROM waf_records WHERE ip = ?1 AND block_identifier = ?2",
                [IP, identifier], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            )?;
            assert_eq!(actual, count);
            assert_eq!(reason, "oauth2_failed");
        }
        Ok(())
    }).await.unwrap();
    assert!(waf::is_blocked(&app.database, IP, NOW).await.unwrap());
    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("OAuth2 提供方请求失败"));
    for secret in [
        "fixture-client-secret",
        "fixture-access-token",
        "fixture-code",
    ] {
        assert!(!logs.contains(secret));
    }
    app.shutdown().await;
}
