use crate::storage::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const DEFAULT_MANIFEST: &str = include_str!("../../../../web/src/themes/default/theme.json");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub sdk_version: String,
    pub requires: Vec<String>,
    pub optional: Vec<String>,
    #[serde(default)]
    pub settings_schema: Vec<SettingField>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SettingField {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub default: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<SettingField>,
    #[serde(flatten)]
    pub presentation: Map<String, Value>,
}

#[derive(Debug)]
pub struct ThemeRecord {
    pub id: String,
    pub version: String,
    pub revision: String,
    pub manifest: String,
    pub settings: Option<Map<String, Value>>,
    pub builtin: bool,
}

pub fn builtin_theme() -> ThemeRecord {
    let manifest: ThemeManifest =
        serde_json::from_str(DEFAULT_MANIFEST).expect("内置默认主题清单解析失败");
    let digest = Sha256::digest(DEFAULT_MANIFEST.as_bytes());
    let prefix = u32::from_be_bytes(digest[..4].try_into().unwrap());
    ThemeRecord {
        id: manifest.id,
        revision: format!("{}-{prefix:08x}", manifest.version),
        version: manifest.version,
        manifest: DEFAULT_MANIFEST.to_owned(),
        settings: None,
        builtin: true,
    }
}

pub(crate) fn register_builtin(conn: &Connection) -> Result<()> {
    let theme = builtin_theme();
    conn.execute(
        "INSERT INTO themes (id, version, revision, manifest, builtin)
         VALUES (?1, ?2, ?3, ?4, 1)
         ON CONFLICT(id) DO UPDATE SET version = excluded.version, revision = excluded.revision,
             manifest = excluded.manifest, builtin = 1
         WHERE version <> excluded.version OR revision <> excluded.revision
             OR manifest <> excluded.manifest OR builtin <> 1",
        params![theme.id, theme.version, theme.revision, theme.manifest],
    )?;
    Ok(())
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ThemeRecord> {
    let settings: Option<String> = row.get(4)?;
    let settings = settings
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
    Ok(ThemeRecord {
        id: row.get(0)?,
        version: row.get(1)?,
        revision: row.get(2)?,
        manifest: row.get(3)?,
        settings,
        builtin: row.get(5)?,
    })
}

pub fn read_theme(conn: &Connection, id: &str) -> Result<Option<ThemeRecord>> {
    Ok(conn
        .query_row(
            "SELECT id, version, revision, manifest, settings, builtin FROM themes WHERE id = ?1",
            [id],
            read_row,
        )
        .optional()?)
}

pub fn list_themes(conn: &Connection) -> Result<Vec<ThemeRecord>> {
    let mut query = conn.prepare(
        "SELECT id, version, revision, manifest, settings, builtin FROM themes ORDER BY id",
    )?;
    let records = query
        .query_map([], read_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(records)
}

pub fn write_theme_settings(
    conn: &Connection,
    id: &str,
    settings: Option<&Map<String, Value>>,
) -> Result<bool> {
    let settings = settings.map(serde_json::to_string).transpose()?;
    Ok(conn.execute(
        "UPDATE themes SET settings = ?1 WHERE id = ?2",
        params![settings, id],
    )? != 0)
}

pub fn upsert_theme(conn: &Connection, theme: &ThemeRecord) -> Result<()> {
    let settings = theme
        .settings
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    conn.execute(
        "INSERT INTO themes (id, version, revision, manifest, settings, builtin)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET version = excluded.version, revision = excluded.revision,
             manifest = excluded.manifest, settings = excluded.settings, builtin = excluded.builtin",
        params![theme.id, theme.version, theme.revision, theme.manifest, settings, theme.builtin],
    )?;
    Ok(())
}

pub fn delete_theme(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM themes WHERE id = ?1", [id])? != 0)
}

pub fn active_theme_id(conn: &Connection) -> Result<String> {
    let value: String = conn.query_row(
        "SELECT value FROM settings WHERE key = 'active_theme_id'",
        [],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&value)?)
}

pub fn settings_with_defaults(
    schema: &[SettingField],
    settings: Option<&Map<String, Value>>,
) -> Map<String, Value> {
    schema
        .iter()
        .map(|field| {
            let value = settings
                .and_then(|settings| settings.get(&field.key))
                .unwrap_or(&field.default);
            let value = match (field.kind.as_str(), value) {
                ("list", Value::Array(items)) => Value::Array(
                    items
                        .iter()
                        .map(|item| {
                            Value::Object(settings_with_defaults(&field.fields, item.as_object()))
                        })
                        .collect(),
                ),
                _ => value.clone(),
            };
            (field.key.clone(), value)
        })
        .collect()
}
