use crate::node::NodeReport;
use crate::storage::{Database, Result, Transaction};
use rusqlite::{params, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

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
    #[serde(flatten)]
    pub report: NodeReport,
    pub update_channel: String,
    pub auto_update_mode: String,
    pub default_update_channel: String,
    pub default_auto_update: bool,
    update_error: Option<NodeError>,
    uninstall_pending: bool,
    uninstall_error: Option<NodeError>,
    hidden_for_guest: bool,
    private_note: String,
    public_note: String,
    region_manual: Option<String>,
    region_detected: Option<String>,
    region_ip: Option<String>,
    region_checked_at: Option<i64>,
}

const SELECT: &str = "SELECT n.id, n.uuid, n.name, n.weight, u.id, u.username,
    n.update_error, n.uninstall_pending, n.uninstall_error,
    n.hidden_for_guest,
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
        report: NodeReport::default(),
        update_channel: row.get(16)?,
        auto_update_mode: row.get(17)?,
        default_update_channel: row.get(18)?,
        default_auto_update: row.get(19)?,
        update_error: json_column(row, 6)?,
        uninstall_pending: row.get(7)?,
        uninstall_error: json_column(row, 8)?,
        hidden_for_guest: row.get(9)?,
        private_note: row.get(10)?,
        public_note: row.get(11)?,
        region_manual: row.get(12)?,
        region_detected: row.get(13)?,
        region_ip: row.get(14)?,
        region_checked_at: row.get(15)?,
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
    patch: NodePatch,
) -> Result<Option<ManagementNode>> {
    let updated = tx.execute(
                "UPDATE nodes SET name = COALESCE(?3, name), weight = COALESCE(?4, weight),
                 region_manual = CASE WHEN ?5 THEN ?6 ELSE region_manual END,
                 hidden_for_guest = COALESCE(?7, hidden_for_guest),
                 private_note = COALESCE(?8, private_note), public_note = COALESCE(?9, public_note),
                 update_channel = COALESCE(?10, update_channel), auto_update_mode = COALESCE(?11, auto_update_mode)
                 WHERE id = ?1 AND (?2 IS NULL OR owner_id = ?2)",
                params![
                    node_id, owner_id, patch.name, patch.weight, patch.region_manual.is_some(),
                    patch.region_manual.flatten(), patch.hidden_for_guest, patch.private_note, patch.public_note,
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
    }
    Ok(true)
}
