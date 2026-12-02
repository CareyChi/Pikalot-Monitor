use super::Config;

const PROVIDER: &str = r#"
[oauth2.fixture]
client_id = "fixture-client"
client_secret = "fixture-client-secret"
auth_url = "https://provider.example/authorize"
token_url = "https://provider.example/token"
scopes = ["profile"]
user_info_url = "https://provider.example/user"
user_id_path = "data.id"
"#;

#[test]
fn oauth_config_is_validated_during_cli_config_parse_without_exposing_secrets() {
    let config = Config::parse(PROVIDER).unwrap();
    assert_eq!(config.oauth2.len(), 1);
    assert!(config.oauth2.contains_key("fixture"));
    let invalid = PROVIDER.replace(
        "https://provider.example/token",
        "file:///fixture-client-secret",
    );
    let error = Config::parse(&invalid).err().unwrap();
    assert_eq!(error, "OAuth2 提供方配置无效");
    assert!(!error.contains("fixture-client-secret"));
}
