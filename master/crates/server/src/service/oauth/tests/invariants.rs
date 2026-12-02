use super::*;

#[tokio::test]
async fn oauth_config_validates_names_endpoints_and_required_identity_fields_without_leaking_values(
) {
    let provider = MockProvider::start().await;
    let valid = provider.definitions();
    assert!(validate_config(&valid).is_ok());
    assert!(validate_config(&BTreeMap::new()).is_ok());
    assert!(validate_config(&BTreeMap::from([(
        "provider.example".into(),
        valid["fixture"].clone(),
    )]))
    .is_ok());
    for name in ["", " ", "callback", ".", "..", "bad/name", "bad\\name"] {
        let config = BTreeMap::from([(name.into(), valid["fixture"].clone())]);
        assert_eq!(
            validate_config(&config).unwrap_err().to_string(),
            "OAuth2 提供方配置无效"
        );
    }
    for (key, value) in [
        ("client_id", ""),
        ("client_secret", ""),
        ("user_id_path", ""),
        ("user_id_path", "data..id"),
        ("auth_url", "file:///fixture-secret"),
        (
            "token_url",
            "https://user:fixture-secret@example.test/token",
        ),
        ("user_info_url", "https://example.test/user#fixture-secret"),
    ] {
        let mut config = valid.clone();
        config
            .get_mut("fixture")
            .unwrap()
            .insert(key.into(), toml::Value::String(value.into()));
        let error = validate_config(&config).unwrap_err().to_string();
        assert!(!error.contains("fixture-secret"));
    }
    let mut config = valid.clone();
    config.get_mut("fixture").unwrap().insert(
        "unexpected".into(),
        toml::Value::String("fixture-secret".into()),
    );
    assert!(validate_config(&config).is_err());
    config = valid;
    config.get_mut("fixture").unwrap().remove("scopes");
    assert!(validate_config(&config).is_err());
    provider.shutdown().await;
}

#[test]
fn oauth_state_is_single_use_expires_at_300_seconds_and_evicts_the_oldest_at_capacity() {
    let now = Instant::now();
    let pending = || Pending {
        provider: "fixture".into(),
        flow: Flow::Bind(42),
        callback: "https://panel.example/api/v1/oauth2/callback".into(),
    };
    let mut states = States::default();
    states.insert("live".into(), pending(), now);
    let valid = states.take("live", now + Duration::from_secs(299)).unwrap();
    assert!(matches!(valid.flow, Flow::Bind(42)));
    assert_eq!(
        valid.callback,
        "https://panel.example/api/v1/oauth2/callback"
    );
    assert!(states.take("live", now).is_none());
    states.insert("expires".into(), pending(), now);
    assert!(states
        .take("expires", now + Duration::from_secs(300))
        .is_none());
    for index in 0..=10_000 {
        states.insert(index.to_string(), pending(), now);
    }
    assert!(states.take("0", now).is_none());
    assert!(states.take("1", now).is_some());
    assert!(states.take("10000", now).is_some());
    states.insert("new".into(), pending(), now + Duration::from_secs(300));
    assert!(states.take("2", now + Duration::from_secs(300)).is_none());
    assert!(states.take("new", now + Duration::from_secs(300)).is_some());
}

#[tokio::test]
async fn oauth_exchange_accepts_only_string_or_integer_ids_and_uses_shared_bounded_transport() {
    let provider = MockProvider::start().await;
    let definitions = config::providers(&provider.definitions()).unwrap();
    let definition = &definitions["fixture"];
    let outbound = outbound::Outbound::new().unwrap();
    for (mode, expected) in [
        (0, Some("external-one")),
        (3, Some("42")),
        (2, None),
        (4, None),
        (6, None),
        (7, None),
    ] {
        provider.mode.store(mode, Ordering::SeqCst);
        let result = exchange::external_id(
            definition,
            &outbound,
            "https://panel.example/api/v1/oauth2/callback",
            "fixture-code".into(),
        )
        .await;
        match expected {
            Some(expected) => assert_eq!(result.unwrap(), expected),
            None => assert!(result.is_err()),
        }
    }
    {
        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests.len(), 12);
        assert!(requests
            .iter()
            .all(|request| request.path == "/token" || request.path == "/user"));
        let token = &requests[0];
        use base64::Engine as _;
        assert_eq!(
            token.headers[header::AUTHORIZATION].to_str().unwrap(),
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD
                    .encode("fixture-client:fixture-client-secret")
            )
        );
        let form = reqwest::Url::parse(&format!(
            "http://fixture/?{}",
            String::from_utf8(token.body.clone()).unwrap()
        ))
        .unwrap();
        let fields: BTreeMap<_, _> = form
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        assert_eq!(fields["code"], "fixture-code");
        assert_eq!(fields["grant_type"], "authorization_code");
        assert_eq!(
            fields["redirect_uri"],
            "https://panel.example/api/v1/oauth2/callback"
        );
        assert!(!fields.contains_key("client_secret"));
        assert!(!fields.contains_key("code_verifier"));
        assert_eq!(
            requests[1].headers[header::AUTHORIZATION],
            "Bearer fixture-access-token"
        );
        assert_eq!(requests[1].headers[header::USER_AGENT], "Pikalot-Monitor");
    }
    provider.shutdown().await;
}
