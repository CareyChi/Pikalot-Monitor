use crate::storage::{Database, Result, Transaction};
use rusqlite::{params, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;

type DomainOverrides = BTreeMap<String, Vec<String>>;

#[derive(Serialize)]
pub struct Owner {
    pub id: i64,
    username: String,
}

#[derive(Deserialize, Serialize)]
struct NodeError {
    code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Serialize)]
pub struct ManagementNode {
    pub id: i64,
    uuid: String,
    name: String,
    weight: i64,
    owner: Owner,
    pub online: bool,
    ipv4: Option<String>,
    ipv6: Option<String>,
    connected_address: Option<String>,
    connected_tls: Option<bool>,
    agent_version: Option<String>,
    pub update_channel: String,
    pub auto_update_mode: String,
    pub default_update_channel: String,
    pub default_auto_update: bool,
    pub reported_update_channel: Option<String>,
    pub reported_auto_update: Option<bool>,
    protocol_state: &'static str,
    update_error: Option<NodeError>,
    force_update_disabled: bool,
    remote_uninstall_disabled: bool,
    uninstall_pending: bool,
    uninstall_error: Option<NodeError>,
    supports_terminal: bool,
    supports_large_packet: bool,
    enable_ddns: bool,
    ddns_profile_ids: Vec<i64>,
    ddns_domain_override: Option<DomainOverrides>,
    hidden_for_guest: bool,
    private_note: String,
    public_note: String,
    region_manual: Option<String>,
    region_detected: Option<String>,
    region_ip: Option<String>,
    region_checked_at: Option<i64>,
}

const SELECT: &str = "SELECT n.id, n.uuid, n.name, n.weight, u.id, u.username,
    n.ipv4, n.ipv6, n.connected_address, n.connected_tls, n.agent_version,
    n.update_error, n.force_update_disabled, n.remote_uninstall_disabled,
    n.uninstall_pending, n.uninstall_error, n.supports_terminal, n.supports_large_packet,
    n.enable_ddns, n.ddns_profile_ids, n.ddns_domain_override, n.hidden_for_guest,
    n.private_note, n.public_note, n.region_manual, g.region, g.ip, g.checked_at,
    n.update_channel, n.auto_update_mode,
    COALESCE((SELECT json_extract(value, '$') FROM settings WHERE key='default_agent_update_channel'), 'stable'),
    COALESCE((SELECT json_extract(value, '$') FROM settings WHERE key='default_agent_automatic'), 1)
    FROM nodes n JOIN users u ON u.id = n.owner_id LEFT JOIN node_geo g ON g.node_id = n.id";

fn json_column<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>> {
    row.get::<_, Option<String>>(index)?
        .map(|text| {
            serde_json::from_str(&text).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })
        })
        .transpose()
}

fn read_row(row: &Row<'_>) -> rusqlite::Result<ManagementNode> {
    Ok(ManagementNode {
        id: row.get(0)?,
        uuid: row.get(1)?,
        name: row.get(2)?,
        weight: row.get(3)?,
        owner: Owner {
            id: row.get(4)?,
            username: row.get(5)?,
        },
        online: false,
        ipv4: row.get(6)?,
        ipv6: row.get(7)?,
        connected_address: row.get(8)?,
        connected_tls: row.get(9)?,
        agent_version: row.get(10)?,
        update_channel: row.get(28)?,
        auto_update_mode: row.get(29)?,
        default_update_channel: row.get(30)?,
        default_auto_update: row.get(31)?,
        reported_update_channel: None,
        reported_auto_update: None,
        protocol_state: "current",
        update_error: json_column(row, 11)?,
        force_update_disabled: row.get(12)?,
        remote_uninstall_disabled: row.get(13)?,
        uninstall_pending: row.get(14)?,
        uninstall_error: json_column(row, 15)?,
        supports_terminal: row.get(16)?,
        supports_large_packet: row.get(17)?,
        enable_ddns: row.get(18)?,
        ddns_profile_ids: json_column(row, 19)?.ok_or(rusqlite::Error::InvalidQuery)?,
        ddns_domain_override: json_column(row, 20)?,
        hidden_for_guest: row.get(21)?,
        private_note: row.get(22)?,
        public_note: row.get(23)?,
        region_manual: row.get(24)?,
        region_detected: row.get(25)?,
        region_ip: row.get(26)?,
        region_checked_at: row.get(27)?,
    })
}

pub async fn list(database: &Database, owner_id: Option<i64>) -> Result<Vec<ManagementNode>> {
    database
        .read(move |connection| {
            let (filter, args) = match &owner_id {
                Some(owner) => ("WHERE n.owner_id = ?1", std::slice::from_ref(owner)),
                None => ("", &[][..]),
            };
            let mut query = connection.prepare(&format!(
                "{SELECT} {filter} ORDER BY n.weight DESC, n.id ASC"
            ))?;
            let rows = query.query_map(rusqlite::params_from_iter(args), read_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .await
}

pub async fn get(database: &Database, id: i64) -> Result<Option<ManagementNode>> {
    database
        .read(move |connection| {
            Ok(connection
                .query_row(&format!("{SELECT} WHERE n.id = ?1"), [id], read_row)
                .optional()?)
        })
        .await
}

#[derive(Default)]
pub struct NodePatch {
    pub name: Option<String>,
    pub update_channel: Option<String>,
    pub auto_update_mode: Option<String>,
    pub weight: Option<i64>,
    pub region_manual: Option<Option<String>>,
    pub enable_ddns: Option<bool>,
    pub ddns_profile_ids: Option<Vec<i64>>,
    pub ddns_domain_override: Option<Option<DomainOverrides>>,
    pub hidden_for_guest: Option<bool>,
    pub private_note: Option<String>,
    pub public_note: Option<String>,
}

pub async fn update(
    database: &Database,
    node_id: i64,
    owner_id: Option<i64>,
    patch: NodePatch,
) -> Result<Option<ManagementNode>> {
    update_with_completion(database, node_id, owner_id, patch, || {}).await
}

pub async fn update_with_completion(
    database: &Database,
    node_id: i64,
    owner_id: Option<i64>,
    patch: NodePatch,
    after_commit: impl FnOnce() + Send + 'static,
) -> Result<Option<ManagementNode>> {
    database
        .write_with_completion(move |tx| {
            let result = update_in_tx(tx, node_id, owner_id, patch);
            let updated = matches!(&result, Ok(Some(_)));
            (result, move |committed| {
                if committed && updated {
                    after_commit();
                }
            })
        })
        .await
}

fn update_in_tx(
    tx: &Transaction<'_>,
    node_id: i64,
    owner_id: Option<i64>,
    mut patch: NodePatch,
) -> Result<Option<ManagementNode>> {
    crate::ddns::validate_node_patch(tx, node_id, owner_id, &mut patch)?;
    let profiles = patch
        .ddns_profile_ids
        .map(|ids| serde_json::to_string(&ids))
        .transpose()?;
    let override_set = patch.ddns_domain_override.is_some();
    let domains = patch
        .ddns_domain_override
        .flatten()
        .map(|domains| serde_json::to_string(&domains))
        .transpose()?;
    let updated = tx.execute(
                "UPDATE nodes SET name = COALESCE(?3, name), weight = COALESCE(?4, weight),
                 region_manual = CASE WHEN ?5 THEN ?6 ELSE region_manual END,
                 enable_ddns = COALESCE(?7, enable_ddns),
                 ddns_profile_ids = COALESCE(?8, ddns_profile_ids),
                 ddns_domain_override = CASE WHEN ?9 THEN ?10 ELSE ddns_domain_override END,
                 hidden_for_guest = COALESCE(?11, hidden_for_guest),
                 private_note = COALESCE(?12, private_note), public_note = COALESCE(?13, public_note),
                 update_channel = COALESCE(?14, update_channel), auto_update_mode = COALESCE(?15, auto_update_mode)
                 WHERE id = ?1 AND (?2 IS NULL OR owner_id = ?2)",
                params![
                    node_id, owner_id, patch.name, patch.weight, patch.region_manual.is_some(),
                    patch.region_manual.flatten(), patch.enable_ddns, profiles, override_set,
                    domains, patch.hidden_for_guest, patch.private_note, patch.public_note,
                    patch.update_channel, patch.auto_update_mode
                ],
            )?;
    if updated == 0 {
        return Ok(None);
    }
    Ok(Some(tx.query_row(
        &format!("{SELECT} WHERE n.id = ?1"),
        [node_id],
        read_row,
    )?))
}

pub async fn is_accessible(
    database: &Database,
    node_id: i64,
    owner_id: Option<i64>,
) -> Result<bool> {
    database
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1 AND (?2 IS NULL OR owner_id = ?2))",
                params![node_id, owner_id],
                |row| row.get(0),
            )?)
        })
        .await
}

pub fn delete_in_tx(tx: &Transaction<'_>, ids: &[i64], owner_id: Option<i64>) -> Result<bool> {
    let mut exists =
        tx.prepare("SELECT 1 FROM nodes WHERE id = ?1 AND (?2 IS NULL OR owner_id = ?2)")?;
    for id in ids {
        if exists
            .query_row(params![id, owner_id], |_| Ok(()))
            .optional()?
            .is_none()
        {
            return Ok(false);
        }
    }
    let mut delete = tx.prepare("DELETE FROM nodes WHERE id = ?1")?;
    for id in ids {
        delete.execute([id])?;
        crate::nat::disable_for_node(tx, *id)?;
    }
    Ok(true)
}
