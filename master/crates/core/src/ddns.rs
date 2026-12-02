use crate::{
    node_management::NodePatch,
    notification::NotificationConfig,
    settings::p5::normalize_hostname,
    storage::{Database, Result, Transaction},
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct DdnsConfig {
    pub name: String,
    pub provider: String,
    pub domains: Vec<String>,
    pub access_id: Option<String>,
    pub max_retries: i64,
    pub enable_ipv4: bool,
    pub enable_ipv6: bool,
    pub webhook_url: Option<String>,
    pub webhook_method: Option<String>,
    pub webhook_content_type: Option<String>,
    pub webhook_headers: Option<String>,
    pub webhook_body: Option<String>,
}

impl Default for DdnsConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            provider: "dummy".into(),
            domains: Vec::new(),
            access_id: None,
            max_retries: 3,
            enable_ipv4: true,
            enable_ipv6: false,
            webhook_url: None,
            webhook_method: None,
            webhook_content_type: None,
            webhook_headers: None,
            webhook_body: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct DdnsProfile {
    pub id: i64,
    pub owner_id: i64,
    #[serde(flatten)]
    pub config: DdnsConfig,
    pub has_access_secret: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct StoredProfile {
    pub profile: DdnsProfile,
    pub access_secret: Option<String>,
}

#[derive(Debug)]
pub enum DdnsError {
    NotFound,
    Validation(BTreeMap<String, String>),
}

impl fmt::Display for DdnsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("DDNS 配置不存在"),
            Self::Validation(_) => f.write_str("DDNS 字段无效"),
        }
    }
}
impl std::error::Error for DdnsError {}

fn validation(fields: BTreeMap<String, String>) -> Result<()> {
    if fields.is_empty() {
        Ok(())
    } else {
        Err(DdnsError::Validation(fields).into())
    }
}

pub fn normalize_domains(domains: &mut [String]) -> bool {
    for domain in domains {
        let Some(normalized) = normalize_hostname(domain) else {
            return false;
        };
        *domain = normalized;
    }
    true
}

impl DdnsConfig {
    pub fn webhook(&self) -> NotificationConfig {
        NotificationConfig {
            name: self.name.clone(),
            url: self.webhook_url.clone().unwrap_or_default(),
            method: self.webhook_method.clone().unwrap_or_else(|| "GET".into()),
            content_type: self
                .webhook_content_type
                .clone()
                .unwrap_or_else(|| "json".into()),
            headers: self.webhook_headers.clone().unwrap_or_else(|| "{}".into()),
            body: self.webhook_body.clone().unwrap_or_else(|| "{}".into()),
            verify_tls: true,
            format_units: false,
        }
    }

    fn validate(&mut self, secret: Option<&str>) -> Result<()> {
        let mut fields = BTreeMap::new();
        if self.name.trim().is_empty() {
            fields.insert("name".into(), "required".into());
        }
        if !matches!(
            self.provider.as_str(),
            "dummy" | "webhook" | "cloudflare" | "tencentcloud" | "he"
        ) {
            fields.insert("provider".into(), "invalid".into());
        }
        if self.domains.is_empty() || !normalize_domains(&mut self.domains) {
            fields.insert("domains".into(), "invalid".into());
        }
        if self.max_retries < 1 {
            fields.insert("max_retries".into(), "invalid".into());
        }
        if matches!(self.provider.as_str(), "cloudflare" | "tencentcloud" | "he")
            && secret.is_none_or(|value| value.trim().is_empty())
        {
            fields.insert("access_secret".into(), "required".into());
        }
        if self.provider == "tencentcloud"
            && self
                .access_id
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
        {
            fields.insert("access_id".into(), "required".into());
        }
        let webhook = self.webhook();
        if let Err(error) = webhook.validate() {
            if let Some(crate::notification::NotificationError::Validation(errors)) =
                error.downcast_ref()
            {
                for (key, value) in errors {
                    if key != "name" && (key != "url" || self.provider == "webhook") {
                        fields.insert(format!("webhook_{key}"), value.clone());
                    }
                }
            }
        }
        validation(fields)
    }
}

const SELECT: &str = "SELECT id, owner_id, name, provider, domains, access_id, access_secret,
    max_retries, enable_ipv4, enable_ipv6, webhook_url, webhook_method, webhook_content_type,
    webhook_headers, webhook_body, created_at, updated_at FROM ddns_profiles";

fn row(row: &Row<'_>) -> rusqlite::Result<StoredProfile> {
    let domains: String = row.get(4)?;
    let secret: Option<String> = row.get(6)?;
    Ok(StoredProfile {
        profile: DdnsProfile {
            id: row.get(0)?,
            owner_id: row.get(1)?,
            config: DdnsConfig {
                name: row.get(2)?,
                provider: row.get(3)?,
                domains: serde_json::from_str(&domains).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        4,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?,
                access_id: row.get(5)?,
                max_retries: row.get(7)?,
                enable_ipv4: row.get(8)?,
                enable_ipv6: row.get(9)?,
                webhook_url: row.get(10)?,
                webhook_method: row.get(11)?,
                webhook_content_type: row.get(12)?,
                webhook_headers: row.get(13)?,
                webhook_body: row.get(14)?,
            },
            has_access_secret: secret.as_ref().is_some_and(|value| !value.is_empty()),
            created_at: row.get(15)?,
            updated_at: row.get(16)?,
        },
        access_secret: secret,
    })
}

fn find(connection: &Connection, id: i64) -> Result<Option<StoredProfile>> {
    Ok(connection
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id], row)
        .optional()?)
}

pub async fn list(database: &Database) -> Result<Vec<DdnsProfile>> {
    database
        .read(|connection| {
            Ok(connection
                .prepare(&format!("{SELECT} ORDER BY id"))?
                .query_map([], |row_data| Ok(row(row_data)?.profile))?
                .collect::<rusqlite::Result<_>>()?)
        })
        .await
}

pub async fn get(database: &Database, id: i64) -> Result<Option<DdnsProfile>> {
    database
        .read(move |connection| Ok(find(connection, id)?.map(|stored| stored.profile)))
        .await
}

pub async fn save(
    database: &Database,
    id: Option<i64>,
    owner_id: i64,
    config: DdnsConfig,
    secret: Option<String>,
    now: i64,
) -> Result<DdnsProfile> {
    save_with_validation(database, id, owner_id, config, secret, now, |_, _| Ok(())).await
}

pub async fn save_with_validation(
    database: &Database,
    id: Option<i64>,
    owner_id: i64,
    mut config: DdnsConfig,
    secret: Option<String>,
    now: i64,
    validate: impl FnOnce(&DdnsConfig, Option<&str>) -> Result<()> + Send + 'static,
) -> Result<DdnsProfile> {
    database
        .write(move |tx| {
            let previous = match id {
                Some(id) => Some(find(tx, id)?.ok_or(DdnsError::NotFound)?),
                None => None,
            };
            let secret = secret.or_else(|| previous.and_then(|stored| stored.access_secret));
            config.validate(secret.as_deref())?;
            validate(&config, secret.as_deref())?;
            let domains = serde_json::to_string(&config.domains)?;
            let values = params![
                config.name,
                config.provider,
                domains,
                config.access_id,
                secret,
                config.max_retries,
                config.enable_ipv4,
                config.enable_ipv6,
                config.webhook_url,
                config.webhook_method,
                config.webhook_content_type,
                config.webhook_headers,
                config.webhook_body,
                now,
                id.unwrap_or(owner_id),
            ];
            let id = match id {
                Some(id) => {
                    tx.execute(
                        "UPDATE ddns_profiles SET name=?1, provider=?2, domains=?3,
                         access_id=?4, access_secret=?5, max_retries=?6, enable_ipv4=?7,
                         enable_ipv6=?8, webhook_url=?9, webhook_method=?10,
                         webhook_content_type=?11, webhook_headers=?12, webhook_body=?13,
                         updated_at=?14 WHERE id=?15",
                        values,
                    )?;
                    id
                }
                None => {
                    tx.execute(
                        "INSERT INTO ddns_profiles(name,provider,domains,access_id,access_secret,
                         max_retries,enable_ipv4,enable_ipv6,webhook_url,webhook_method,
                         webhook_content_type,webhook_headers,webhook_body,created_at,updated_at,owner_id)
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?14,?15)",
                        values,
                    )?;
                    tx.last_insert_rowid()
                }
            };
            Ok(find(tx, id)?.unwrap().profile)
        })
        .await
}

pub async fn delete(database: &Database, ids: Vec<i64>) -> Result<()> {
    database
        .write(move |tx| {
            for &id in &ids {
                if find(tx, id)?.is_none() {
                    return Err(DdnsError::NotFound.into());
                }
            }
            let removed: HashSet<_> = ids.iter().copied().collect();
            let nodes = tx
                .prepare("SELECT id, ddns_profile_ids, ddns_domain_override FROM nodes")?
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (node, profiles, overrides) in nodes {
                let mut profiles: Vec<i64> = serde_json::from_str(&profiles)?;
                let mut overrides: Option<BTreeMap<String, Vec<String>>> = overrides
                    .map(|value| serde_json::from_str(&value))
                    .transpose()?;
                let old_length = profiles.len();
                profiles.retain(|id| !removed.contains(id));
                let mut changed = profiles.len() != old_length;
                if let Some(overrides) = &mut overrides {
                    let old_length = overrides.len();
                    overrides
                        .retain(|key, _| key.parse().ok().is_none_or(|id| !removed.contains(&id)));
                    changed |= overrides.len() != old_length;
                }
                if changed {
                    tx.execute(
                        "UPDATE nodes SET ddns_profile_ids=?2, ddns_domain_override=?3 WHERE id=?1",
                        params![
                            node,
                            serde_json::to_string(&profiles)?,
                            overrides
                                .map(|value| serde_json::to_string(&value))
                                .transpose()?
                        ],
                    )?;
                }
            }
            for id in ids {
                tx.execute("DELETE FROM ddns_profiles WHERE id=?1", [id])?;
            }
            Ok(())
        })
        .await
}

pub(crate) fn validate_node_patch(
    tx: &Transaction<'_>,
    node_id: i64,
    owner_id: Option<i64>,
    patch: &mut NodePatch,
) -> Result<()> {
    if patch.enable_ddns.is_none()
        && patch.ddns_profile_ids.is_none()
        && patch.ddns_domain_override.is_none()
    {
        return Ok(());
    }
    let current = tx
        .query_row(
            "SELECT ddns_profile_ids,ddns_domain_override FROM nodes
             WHERE id=?1 AND (?2 IS NULL OR owner_id=?2)",
            params![node_id, owner_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
    let Some((profiles, overrides)) = current else {
        return Ok(());
    };
    let profiles = patch
        .ddns_profile_ids
        .clone()
        .unwrap_or(serde_json::from_str::<Vec<i64>>(&profiles)?);
    let mut overrides = match &patch.ddns_domain_override {
        Some(value) => value.clone(),
        None => overrides
            .map(|value| serde_json::from_str(&value))
            .transpose()?,
    };
    let mut fields = BTreeMap::new();
    for &id in &profiles {
        if id <= 0
            || !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM ddns_profiles WHERE id=?1)",
                [id],
                |row| row.get::<_, bool>(0),
            )?
        {
            fields.insert("ddns_profile_ids".into(), "invalid_reference".into());
        }
    }
    if let Some(overrides) = &mut overrides {
        for (key, domains) in overrides {
            let id = key.parse::<i64>().ok().filter(|id| *id > 0);
            match id {
                Some(id) if key == &id.to_string() => {
                    if !profiles.contains(&id) {
                        fields.insert("ddns_domain_override".into(), "invalid_reference".into());
                    } else if !normalize_domains(domains) {
                        fields.insert("ddns_domain_override".into(), "invalid".into());
                    }
                }
                _ => {
                    fields.insert("ddns_domain_override".into(), "invalid".into());
                }
            }
        }
    }
    validation(fields)?;
    if patch.ddns_domain_override.is_some() {
        patch.ddns_domain_override = Some(overrides);
    }
    Ok(())
}

pub async fn for_node(database: &Database, node_id: i64) -> Result<Vec<StoredProfile>> {
    database
        .read(move |connection| {
            let tx = connection.unchecked_transaction()?;
            let node = tx
                .query_row(
                    "SELECT ddns_profile_ids,ddns_domain_override FROM nodes
                     WHERE id=?1 AND enable_ddns=1",
                    [node_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .optional()?;
            let Some((ids, overrides)) = node else {
                return Ok(Vec::new());
            };
            let ids: Vec<i64> = serde_json::from_str(&ids)?;
            let overrides: BTreeMap<String, Vec<String>> = overrides
                .map(|value| serde_json::from_str(&value))
                .transpose()?
                .unwrap_or_default();
            let mut profiles = Vec::new();
            let mut seen = HashSet::new();
            for id in ids {
                if !seen.insert(id) {
                    continue;
                }
                if let Some(mut stored) = find(&tx, id)? {
                    if let Some(domains) = overrides.get(&id.to_string()) {
                        stored.profile.config.domains = domains.clone();
                    }
                    profiles.push(stored);
                }
            }
            Ok(profiles)
        })
        .await
}

#[cfg(test)]
mod tests;
