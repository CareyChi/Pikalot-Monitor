use super::*;
use tokio::task::JoinSet;

async fn callback_request(router: Router, state: String) -> Response {
    let mut request = Request::builder()
        .uri(format!(
            "/api/v1/oauth2/callback?state={state}&code=fixture-code"
        ))
        .header(header::HOST, "panel.example")
        .header(header::COOKIE, format!("{COOKIE_NAME}={state}"))
        .body(Body::empty())
        .unwrap();
    request.extensions_mut().insert(IsHttps(false));
    router.oneshot(request).await.unwrap()
}

async fn entered(app: &App, count: usize) {
    app.provider
        .gates
        .entered
        .acquire_many(count as u32)
        .await
        .unwrap()
        .forget();
}

async fn full_response(app: &App, flow: &str, session: Option<&CreatedSession>) {
    let state = app.begin(flow, session).await;
    let response = app
        .callback(&state, Some(&state), Some("fixture-code"), None)
        .await;
    let target = if flow == "bind" {
        "/admin/profile?oauth_error=exchange_failed"
    } else {
        "/login?oauth_error=exchange_failed"
    };
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), target);
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with(&format!("{COOKIE_NAME}=;")));
    assert!(cookie.contains("Max-Age=0"));
    let replay = app
        .callback(&state, Some(&state), Some("fixture-code"), None)
        .await;
    assert_eq!(location(&replay), "/login?oauth_error=invalid_state");
}

#[tokio::test]
async fn oauth_exchange_capacity_covers_both_stages_without_queueing_or_waf_failures() {
    timeout(Duration::from_secs(15), async {
        let app = App::start().await;
        oauth::bind(&app.database, 1, "fixture".into(), "external-one".into())
            .await
            .unwrap();
        assert_eq!(EXCHANGE_LIMIT, 8);
        app.provider.mode.store(HOLD_TOKEN, Ordering::SeqCst);
        let mut callbacks = JoinSet::new();
        for _ in 0..EXCHANGE_LIMIT {
            let state = app.begin("login", None).await;
            callbacks.spawn(callback_request(app.router.clone(), state));
        }
        entered(&app, EXCHANGE_LIMIT).await;
        assert_eq!(app.oauth.exchanges.available_permits(), 0);
        full_response(&app, "login", None).await;
        full_response(&app, "bind", Some(&app.owner)).await;
        assert_eq!(app.provider.requests.lock().unwrap().len(), EXCHANGE_LIMIT);

        app.provider.mode.store(HOLD_USERINFO, Ordering::SeqCst);
        app.provider.gates.token.add_permits(EXCHANGE_LIMIT);
        entered(&app, EXCHANGE_LIMIT).await;
        assert_eq!(app.oauth.exchanges.available_permits(), 0);
        full_response(&app, "login", None).await;
        {
            let requests = app.provider.requests.lock().unwrap();
            assert_eq!(
                requests
                    .iter()
                    .filter(|request| request.path == "/token")
                    .count(),
                EXCHANGE_LIMIT
            );
            assert_eq!(
                requests
                    .iter()
                    .filter(|request| request.path == "/user")
                    .count(),
                EXCHANGE_LIMIT
            );
        }
        assert_eq!(
            app.database
                .read(|connection| Ok(connection.query_row(
                    "SELECT count(*) FROM waf_records",
                    [],
                    |row| row.get::<_, i64>(0),
                )?))
                .await
                .unwrap(),
            0
        );

        app.provider.mode.store(0, Ordering::SeqCst);
        app.provider.gates.userinfo.add_permits(EXCHANGE_LIMIT);
        let mut finished = 0;
        while let Some(result) = callbacks.join_next().await {
            let response = result.unwrap();
            assert_eq!(location(&response), "/admin/servers");
            finished += 1;
        }
        assert_eq!(finished, EXCHANGE_LIMIT);
        assert_eq!(app.oauth.exchanges.available_permits(), EXCHANGE_LIMIT);
        assert_eq!(app.oauth_login().await.session.user.id, 1);
        app.shutdown().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn oauth_exchange_permit_is_released_on_failure_and_cancellation() {
    timeout(Duration::from_secs(15), async {
        let app = App::start().await;
        oauth::bind(&app.database, 1, "fixture".into(), "external-one".into())
            .await
            .unwrap();
        for mode in [HOLD_TOKEN, HOLD_USERINFO] {
            app.provider.mode.store(mode, Ordering::SeqCst);
            let state = app.begin("login", None).await;
            let callback = tokio::spawn(callback_request(app.router.clone(), state));
            entered(&app, 1).await;
            assert_eq!(app.oauth.exchanges.available_permits(), EXCHANGE_LIMIT - 1);
            callback.abort();
            assert!(callback.await.unwrap_err().is_cancelled());
            assert_eq!(app.oauth.exchanges.available_permits(), EXCHANGE_LIMIT);
            if mode == HOLD_TOKEN {
                app.provider.gates.token.add_permits(1);
            } else {
                app.provider.gates.userinfo.add_permits(1);
            }
        }
        for mode in [1, 2] {
            app.provider.mode.store(mode, Ordering::SeqCst);
            let state = app.begin("login", None).await;
            let response = app
                .callback(&state, Some(&state), Some("fixture-code"), None)
                .await;
            assert_eq!(location(&response), "/login?oauth_error=exchange_failed");
            assert_eq!(app.oauth.exchanges.available_permits(), EXCHANGE_LIMIT);
        }
        app.provider.mode.store(0, Ordering::SeqCst);
        assert_eq!(app.oauth_login().await.session.user.id, 1);
        assert_eq!(app.oauth.exchanges.available_permits(), EXCHANGE_LIMIT);
        app.shutdown().await;
    })
    .await
    .unwrap();
}
