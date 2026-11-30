use crate::{
    connection_migration::end_migration_in_tx,
    storage::{valid_agent_address, Database, Result},
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::{num::NonZeroU16, path::Path};

pub fn set_connection(
    path: &Path,
    port: Option<u16>,
    address: Option<&str>,
    tls: Option<bool>,
) -> Result<()> {
    if port == Some(0) {
        return Err("端口无效".into());
    }
    if address.is_some_and(|address| !valid_agent_address(address)) {
        return Err("节点对接地址无效".into());
    }
    let mut connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (key, value) in [
        ("panel_port", port.map(|port| json!(port))),
        ("agent_address", address.map(|address| json!(address))),
        ("agent_tls", tls.map(|tls| json!(tls))),
    ] {
        if let Some(value) = value {
            tx.execute(
                "UPDATE settings SET value = ?1 WHERE key = ?2",
                params![value.to_string(), key],
            )?;
        }
    }
    let target = load_connection_settings_in_conn(&tx)?;
    end_migration_in_tx(&tx, &target)?;
    tx.commit()?;
    Ok(())
}

fn load_system_settings_in_conn(connection: &Connection) -> Result<Map<String, Value>> {
    let mut query = connection.prepare(
        "SELECT key, value FROM settings WHERE key IN (
            'site_name', 'language', 'custom_code', 'dashboard_custom_code',
            'dispatch_timeout_secs', 'web_real_ip_header', 'web_use_direct_ip',
            'agent_real_ip_header', 'agent_use_direct_ip', 'oauth2_callback_host',
            'reserved_hosts', 'default_packet_size', 'default_probe_mode',
            'ddns_dns_servers', 'ip_change_notify', 'mcp_enabled'
        )",
    )?;
    let mut rows = query.query([])?;
    let mut settings = Map::new();
    while let Some(row) = rows.next()? {
        let value: String = row.get(1)?;
        settings.insert(row.get(0)?, serde_json::from_str(&value)?);
    }
    Ok(settings)
}

pub async fn load_system_settings(database: &Database) -> Result<Map<String, Value>> {
    database.read(load_system_settings_in_conn).await
}

pub async fn update_system_settings(
    database: &Database,
    updates: Map<String, Value>,
) -> Result<Map<String, Value>> {
    update_system_settings_with_completion(database, updates, |_| Ok(|| {})).await
}

/// 在事务内准备运行时更新，提交成功后在写线程上发布。
pub async fn update_system_settings_with_completion<C>(
    database: &Database,
    updates: Map<String, Value>,
    prepare: impl FnOnce(&Map<String, Value>) -> Result<C> + Send + 'static,
) -> Result<Map<String, Value>>
where
    C: FnOnce(),
{
    database
        .write_with_completion(move |tx| {
            let prepared = (|| {
                let mut update = tx.prepare("UPDATE settings SET value = ?1 WHERE key = ?2")?;
                for (key, value) in updates {
                    update.execute(params![value.to_string(), key])?;
                }
                let settings = load_system_settings_in_conn(tx)?;
                let publish = prepare(&settings)?;
                Ok((settings, publish))
            })();
            let (result, publish) = match prepared {
                Ok((settings, publish)) => (Ok(settings), Some(publish)),
                Err(error) => (Err(error), None),
            };
            (result, move |committed| {
                if let (true, Some(publish)) = (committed, publish) {
                    publish();
                }
            })
        })
        .await
}

pub struct AgentInstallSettings {
    pub address: String,
    pub tls: bool,
    pub secret: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionSettings {
    pub panel_port: u16,
    pub agent_address: String,
    pub agent_tls: bool,
    pub dispatch_timeout_secs: u64,
}

pub(crate) fn load_connection_settings_in_conn(
    connection: &Connection,
) -> Result<ConnectionSettings> {
    let mut query = connection.prepare("SELECT value FROM settings WHERE key = ?1")?;
    let mut setting =
        |key: &str| -> Result<String> { Ok(query.query_row([key], |row| row.get(0))?) };
    let panel_port = serde_json::from_str::<NonZeroU16>(&setting("panel_port")?)?.get();
    let agent_address = serde_json::from_str::<String>(&setting("agent_address")?)?;
    let agent_tls = serde_json::from_str::<bool>(&setting("agent_tls")?)?;
    let dispatch_timeout_secs = serde_json::from_str::<u64>(&setting("dispatch_timeout_secs")?)?;
    Ok(ConnectionSettings {
        panel_port,
        agent_address,
        agent_tls,
        dispatch_timeout_secs,
    })
}

pub async fn load_connection_settings(database: &Database) -> Result<ConnectionSettings> {
    database.read(load_connection_settings_in_conn).await
}

pub async fn agent_install_settings(
    database: &Database,
    user_id: i64,
) -> Result<Option<AgentInstallSettings>> {
    database
        .read(move |connection| {
            let Some((secret, address, tls)) = connection
                .query_row(
                    "SELECT agent_secret,
                       (SELECT value FROM settings WHERE key = 'agent_address'),
                       (SELECT value FROM settings WHERE key = 'agent_tls')
                     FROM users WHERE id = ?1",
                    [user_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?
            else {
                return Ok(None);
            };
            Ok(Some(AgentInstallSettings {
                address: serde_json::from_str(&address)?,
                tls: serde_json::from_str(&tls)?,
                secret,
            }))
        })
        .await
}
