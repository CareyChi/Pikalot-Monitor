use crate::{
    api_token::NodeAccess,
    settings::p5::normalize_hostname,
    storage::{valid_agent_address, Database, Result, Transaction},
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    net::IpAddr,
};

const SELECT: &str = "SELECT id, owner_id, name, server_id, local_address, domain, enabled,
    created_at, updated_at FROM nat_rules";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NatConfig {
    pub name: String,
    pub server_id: i64,
    pub local_address: String,
    pub domain: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NatRule {
    pub id: i64,
    pub owner_id: i64,
    #[serde(flatten)]
    pub config: NatConfig,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug)]
pub enum NatError {
    NotFound,
    Forbidden,
    Conflict,
    Validation(BTreeMap<String, String>),
}

impl fmt::Display for NatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFound => "穿透规则不存在",
            Self::Forbidden => "节点超出 API 令牌范围",
            Self::Conflict => "绑定域名已被使用或保留",
            Self::Validation(_) => "请检查穿透规则字段",
        })
    }
}

impl std::error::Error for NatError {}

#[derive(Clone, Copy)]
pub enum NatWrite {
    Create { owner_id: i64 },
    Replace { id: i64 },
}

fn read_rule(row: &Row<'_>) -> rusqlite::Result<NatRule> {
    Ok(NatRule {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        config: NatConfig {
            name: row.get(2)?,
            server_id: row.get(3)?,
            local_address: row.get(4)?,
            domain: row.get(5)?,
            enabled: row.get(6)?,
        },
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn find(connection: &Connection, id: i64, access: &NodeAccess) -> Result<NatRule> {
    connection
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id], read_rule)
        .optional()?
        .filter(|rule| access.allows(rule.config.server_id))
        .ok_or_else(|| NatError::NotFound.into())
}

pub async fn list(database: &Database, access: NodeAccess) -> Result<Vec<NatRule>> {
    database
        .read(move |connection| {
            let mut query = connection.prepare(&format!("{SELECT} ORDER BY id"))?;
            let rules = query
                .query_map([], read_rule)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rules
                .into_iter()
                .filter(|rule| access.allows(rule.config.server_id))
                .collect())
        })
        .await
}

pub async fn is_accessible(database: &Database, id: i64, access: NodeAccess) -> Result<bool> {
    database
        .read(move |connection| {
            let node = connection
                .query_row(
                    "SELECT server_id FROM nat_rules WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(node.is_some_and(|node| access.allows(node)))
        })
        .await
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

pub async fn matching_rule(database: &Database, authority: String) -> Result<Option<NatRule>> {
    let Some(host) = host_from_authority(&authority) else {
        return Ok(None);
    };
    database
        .read(move |connection| {
            let tx = connection.unchecked_transaction()?;
            if protected_hosts(&tx)?.contains(&host) {
                return Ok(None);
            }
            Ok(tx
                .query_row(
                    &format!("{SELECT} WHERE domain = ?1 AND enabled = 1"),
                    [host],
                    read_rule,
                )
                .optional()?)
        })
        .await
}

pub async fn save(
    database: &Database,
    write: NatWrite,
    access: NodeAccess,
    mut config: NatConfig,
    current_host: Option<String>,
    now: i64,
    changed: impl FnOnce(i64) + Send + 'static,
) -> Result<NatRule> {
    database
        .write_with_completion(move |tx| {
            let result = (|| {
                let previous = match write {
                    NatWrite::Create { .. } => None,
                    NatWrite::Replace { id } => Some(find(tx, id, &access)?),
                };
                let mut fields = BTreeMap::new();
                if config.name.trim().is_empty() {
                    fields.insert("name".into(), "required".into());
                }
                if !valid_agent_address(&config.local_address) {
                    fields.insert("local_address".into(), "invalid".into());
                }
                match normalize_hostname(&config.domain).filter(|host| host != "localhost") {
                    Some(host) => config.domain = host,
                    None => {
                        fields.insert("domain".into(), "invalid".into());
                    }
                }
                if !access.allows(config.server_id) {
                    return Err(NatError::Forbidden.into());
                }
                if !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)",
                    [config.server_id],
                    |row| row.get::<_, bool>(0),
                )? {
                    fields.insert("server_id".into(), "invalid_reference".into());
                }
                if !fields.is_empty() {
                    return Err(NatError::Validation(fields).into());
                }
                let id = previous.as_ref().map(|rule| rule.id);
                if protected_hosts(tx)?.contains(&config.domain)
                    || current_host
                        .as_deref()
                        .and_then(host_from_authority)
                        .is_some_and(|host| host == config.domain)
                    || tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM nat_rules
                         WHERE domain = ?1 AND (?2 IS NULL OR id != ?2))",
                        params![config.domain, id],
                        |row| row.get::<_, bool>(0),
                    )?
                {
                    return Err(NatError::Conflict.into());
                }
                let invalidate = previous.as_ref().is_some_and(|old| {
                    old.config.server_id != config.server_id
                        || old.config.local_address != config.local_address
                        || old.config.domain != config.domain
                        || !config.enabled
                });
                let id = match write {
                    NatWrite::Create { owner_id } => {
                        tx.execute(
                            "INSERT INTO nat_rules(owner_id, name, server_id, local_address,
                             domain, enabled, created_at, updated_at)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                            params![
                                owner_id,
                                config.name,
                                config.server_id,
                                config.local_address,
                                config.domain,
                                config.enabled,
                                now
                            ],
                        )?;
                        tx.last_insert_rowid()
                    }
                    NatWrite::Replace { id } => {
                        tx.execute(
                            "UPDATE nat_rules SET name = ?2, server_id = ?3, local_address = ?4,
                             domain = ?5, enabled = ?6, updated_at = ?7 WHERE id = ?1",
                            params![
                                id,
                                config.name,
                                config.server_id,
                                config.local_address,
                                config.domain,
                                config.enabled,
                                now
                            ],
                        )?;
                        id
                    }
                };
                Ok((find(tx, id, &access)?, invalidate))
            })();
            let invalidation = result
                .as_ref()
                .ok()
                .and_then(|(rule, invalidate)| invalidate.then_some(rule.id));
            (result.map(|(rule, _)| rule), move |committed| {
                if let Some(id) = invalidation.filter(|_| committed) {
                    changed(id);
                }
            })
        })
        .await
}

pub async fn delete(
    database: &Database,
    ids: Vec<i64>,
    access: NodeAccess,
    changed: impl FnOnce(Vec<i64>) + Send + 'static,
) -> Result<()> {
    database
        .write_with_completion(move |tx| {
            let result = (|| {
                for id in &ids {
                    find(tx, *id, &access)?;
                    tx.execute("DELETE FROM nat_rules WHERE id = ?1", [id])?;
                }
                Ok(())
            })();
            (result, move |committed| {
                if committed {
                    changed(ids);
                }
            })
        })
        .await
}

pub(crate) fn disable_for_node(tx: &Transaction<'_>, node_id: i64) -> Result<()> {
    tx.execute(
        "UPDATE nat_rules SET enabled = 0 WHERE server_id = ?1 AND enabled = 1",
        [node_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
