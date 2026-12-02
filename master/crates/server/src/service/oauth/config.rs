use oauth2::{
    basic::BasicClient, AuthUrl, ClientId, ClientSecret, EndpointNotSet, EndpointSet, Scope,
    TokenUrl,
};
use reqwest::Url;
use serde::Deserialize;
use std::{collections::BTreeMap, error::Error, fmt};

pub(super) type Client =
    BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

pub(super) struct Provider {
    pub client: Client,
    pub scopes: Vec<Scope>,
    pub user_info_url: Url,
    pub user_id_path: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    client_id: String,
    client_secret: String,
    auth_url: String,
    token_url: String,
    scopes: Vec<String>,
    user_info_url: String,
    user_id_path: String,
}

#[derive(Debug)]
pub(crate) struct ConfigError;

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("OAuth2 提供方配置无效")
    }
}

impl Error for ConfigError {}

fn endpoint(value: String) -> Result<Url, ConfigError> {
    let url = Url::parse(&value).map_err(|_| ConfigError)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(ConfigError);
    }
    Ok(url)
}

pub(super) fn providers(
    definitions: &BTreeMap<String, toml::Table>,
) -> Result<BTreeMap<String, Provider>, ConfigError> {
    definitions
        .iter()
        .map(|(name, table)| {
            if name.trim().is_empty()
                || matches!(name.as_str(), "callback" | "." | "..")
                || name.contains(['/', '\\'])
            {
                return Err(ConfigError);
            }
            let definition: Definition = toml::Value::Table(table.clone())
                .try_into()
                .map_err(|_| ConfigError)?;
            if definition.client_id.is_empty()
                || definition.client_secret.is_empty()
                || definition.user_id_path.split('.').any(str::is_empty)
            {
                return Err(ConfigError);
            }
            let auth_url = endpoint(definition.auth_url)?;
            let token_url = endpoint(definition.token_url)?;
            let user_info_url = endpoint(definition.user_info_url)?;
            let client = BasicClient::new(ClientId::new(definition.client_id))
                .set_client_secret(ClientSecret::new(definition.client_secret))
                .set_auth_uri(AuthUrl::from_url(auth_url))
                .set_token_uri(TokenUrl::from_url(token_url));
            Ok((
                name.clone(),
                Provider {
                    client,
                    scopes: definition.scopes.into_iter().map(Scope::new).collect(),
                    user_info_url,
                    user_id_path: definition
                        .user_id_path
                        .split('.')
                        .map(str::to_owned)
                        .collect(),
                },
            ))
        })
        .collect()
}
