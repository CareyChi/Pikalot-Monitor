use super::load_system_settings_in_conn;
use crate::{
    api_token::NodeAccess,
    monitoring::MonitoringEvents,
    storage::{Database, Result},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    net::IpAddr,
};

#[derive(Debug)]
pub struct ValidationError(pub BTreeMap<String, String>);

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("P5设置字段非法")
    }
}
impl std::error::Error for ValidationError {}

#[derive(Debug)]
pub struct ScopeError;
impl fmt::Display for ScopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IP通知超出API令牌节点范围")
    }
}
impl std::error::Error for ScopeError {}

pub async fn update<C>(
    database: &Database,
    updates: Map<String, Value>,
    nodes: NodeAccess,
    events: MonitoringEvents,
    prepare: impl FnOnce(&Map<String, Value>) -> Result<C> + Send + 'static,
) -> Result<Map<String, Value>>
where
    C: FnOnce(),
{
    super::update_system_settings_inner(database, updates, Some(events), nodes, prepare).await
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IpChangeNotify {
    pub enabled: bool,
    pub cover: String,
    pub server_ids: Vec<i64>,
    pub notification_group_id: Option<i64>,
    pub show_full_ip: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct P5Settings {
    pub oauth2_callback_host: String,
    pub reserved_hosts: Vec<String>,
    pub ip_change_notify: IpChangeNotify,
    pub mcp_enabled: bool,
}

pub async fn load(database: &Database) -> Result<P5Settings> {
    database
        .read(|connection| {
            Ok(serde_json::from_value(Value::Object(
                load_system_settings_in_conn(connection)?,
            ))?)
        })
        .await
}

pub fn is_key(key: &str) -> bool {
    matches!(
        key,
        "oauth2_callback_host" | "reserved_hosts" | "ip_change_notify" | "mcp_enabled"
    )
}

pub fn normalize_hostname(value: &str) -> Option<String> {
    let host = value.strip_suffix('.').unwrap_or(value);
    if host.is_empty()
        || host.len() > 253
        || host.parse::<IpAddr>().is_ok()
        || !host
            .rsplit('.')
            .next()?
            .bytes()
            .any(|byte| byte.is_ascii_alphabetic())
        || !host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn normalize_callback_host(value: &str) -> Option<String> {
    if value.is_empty() {
        return Some(String::new());
    }
    if let Some((host, port)) = value.rsplit_once(':') {
        if port.is_empty()
            || !port.bytes().all(|byte| byte.is_ascii_digit())
            || !matches!(port.parse::<u16>(), Ok(1..=u16::MAX))
        {
            return None;
        }
        return Some(format!("{}:{port}", normalize_hostname(host)?));
    }
    normalize_hostname(value)
}

pub(super) fn normalize_updates(
    connection: &Connection,
    updates: &mut Map<String, Value>,
    nodes: &NodeAccess,
) -> Result<()> {
    let mut errors = BTreeMap::new();
    for (key, value) in &mut *updates {
        match key.as_str() {
            "reserved_hosts" => {
                if let Some(hosts) = value.as_array_mut() {
                    for (index, host) in hosts.iter_mut().enumerate() {
                        match host.as_str().and_then(normalize_hostname) {
                            Some(normalized) => *host = Value::String(normalized),
                            None => {
                                errors.insert(format!("{key}.{index}"), "invalid".into());
                            }
                        }
                    }
                } else {
                    errors.insert(key.clone(), "invalid".into());
                }
            }
            "oauth2_callback_host" => match value.as_str().and_then(normalize_callback_host) {
                Some(normalized) => *value = Value::String(normalized),
                None => {
                    errors.insert(key.clone(), "invalid".into());
                }
            },
            "mcp_enabled" if !value.is_boolean() => {
                errors.insert(key.clone(), "invalid".into());
            }
            "ip_change_notify" => match serde_json::from_value::<IpChangeNotify>(value.clone()) {
                Ok(config) => {
                    if value.get("notification_group_id").is_none() {
                        errors.insert(format!("{key}.notification_group_id"), "required".into());
                    }
                    if !matches!(config.cover.as_str(), "include" | "exclude") {
                        errors.insert(format!("{key}.cover"), "invalid".into());
                    }
                    let mut node =
                        connection.prepare("SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)")?;
                    for (index, id) in config.server_ids.iter().enumerate() {
                        if !node.query_row([id], |row| row.get::<_, bool>(0))? {
                            errors.insert(
                                format!("{key}.server_ids.{index}"),
                                "invalid_reference".into(),
                            );
                        }
                    }
                    if let Some(id) = config.notification_group_id {
                        let exists: bool = connection.query_row(
                            "SELECT EXISTS(SELECT 1 FROM notification_groups WHERE id = ?1)",
                            [id],
                            |row| row.get(0),
                        )?;
                        if !exists {
                            errors.insert(
                                format!("{key}.notification_group_id"),
                                "invalid_reference".into(),
                            );
                        }
                    }
                }
                Err(_) => {
                    errors.insert(key.clone(), "invalid".into());
                }
            },
            _ => {}
        }
    }
    if !errors.is_empty() {
        return Err(Box::new(ValidationError(errors)));
    }
    if let (NodeAccess::Only(_), Some(value)) = (nodes, updates.get("ip_change_notify")) {
        let old: String = connection.query_row(
            "SELECT value FROM settings WHERE key='ip_change_notify'",
            [],
            |row| row.get(0),
        )?;
        let old: IpChangeNotify = serde_json::from_str(&old)?;
        let new: IpChangeNotify = serde_json::from_value(value.clone())?;
        if !nodes.allows_cover(&old.cover, &old.server_ids)
            || !nodes.allows_cover(&new.cover, &new.server_ids)
        {
            return Err(ScopeError.into());
        }
    }
    Ok(())
}

pub fn host_from_authority(value: &str) -> Option<String> {
    let (host, port) = if let Some(rest) = value.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        if !matches!(host.parse::<IpAddr>(), Ok(IpAddr::V6(_))) {
            return None;
        }
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?)
        };
        (host, port)
    } else if let Some((host, port)) = value.rsplit_once(':') {
        (host, Some(port))
    } else {
        (value, None)
    };
    if port.is_some_and(|port| {
        port.is_empty()
            || !port.bytes().all(|byte| byte.is_ascii_digit())
            || !matches!(port.parse::<u16>(), Ok(1..=u16::MAX))
    }) {
        return None;
    }
    let ip_host = host.strip_suffix('.').unwrap_or(host);
    if let Ok(ip) = ip_host.parse::<IpAddr>() {
        return Some(ip.to_string());
    }
    normalize_hostname(host)
}

pub fn protected_hosts(connection: &Connection) -> Result<HashSet<String>> {
    let mut query = connection.prepare(
        "SELECT key, value FROM settings
         WHERE key IN ('reserved_hosts', 'agent_address', 'oauth2_callback_host')",
    )?;
    let mut rows = query.query([])?;
    let mut hosts = HashSet::new();
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let value: String = row.get(1)?;
        if key == "reserved_hosts" {
            for value in serde_json::from_str::<Vec<String>>(&value)? {
                if let Some(host) = host_from_authority(&value) {
                    hosts.insert(host);
                }
            }
        } else if let Some(host) = host_from_authority(&serde_json::from_str::<String>(&value)?) {
            hosts.insert(host);
        }
    }
    Ok(hosts)
}

#[cfg(test)]
mod tests;
