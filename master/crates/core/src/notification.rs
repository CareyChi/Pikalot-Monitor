use crate::storage::{Database, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationConfig {
    pub name: String,
    pub url: String,
    pub method: String,
    pub content_type: String,
    pub headers: String,
    pub body: String,
    pub verify_tls: bool,
    pub format_units: bool,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            url: String::new(),
            method: "GET".into(),
            content_type: "json".into(),
            headers: "{}".into(),
            body: "{}".into(),
            verify_tls: true,
            format_units: false,
        }
    }
}

impl NotificationConfig {
    pub fn validate(&self) -> Result<()> {
        let mut errors = BTreeMap::new();
        if self.name.trim().is_empty() {
            errors.insert("name".into(), "required".into());
        }
        if self.url.is_empty() {
            errors.insert("url".into(), "required".into());
        }
        if !matches!(
            self.method.as_str(),
            "GET" | "POST" | "PATCH" | "DELETE" | "PUT"
        ) {
            errors.insert("method".into(), "invalid".into());
        }
        if !matches!(self.content_type.as_str(), "json" | "form") {
            errors.insert("content_type".into(), "invalid".into());
        }
        if !serde_json::from_str::<Value>(&self.headers)
            .ok()
            .is_some_and(|value| {
                value
                    .as_object()
                    .is_some_and(|object| object.values().all(Value::is_string))
            })
        {
            errors.insert("headers".into(), "invalid".into());
        }
        if !serde_json::from_str::<Value>(&self.body)
            .ok()
            .is_some_and(|value| value.is_object())
        {
            errors.insert("body".into(), "invalid".into());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(NotificationError::Validation(errors).into())
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Notification {
    pub id: i64,
    pub owner_id: i64,
    #[serde(flatten)]
    pub config: NotificationConfig,
    pub group_ids: Vec<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct GroupConfig {
    pub name: String,
    #[serde(default)]
    pub notification_ids: Vec<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NotificationGroup {
    pub id: i64,
    pub owner_id: i64,
    #[serde(flatten)]
    pub config: GroupConfig,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug)]
pub enum NotificationError {
    NotFound,
    Referenced,
    Validation(BTreeMap<String, String>),
}

impl fmt::Display for NotificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("通知或通知组不存在"),
            Self::Referenced => f.write_str("通知组仍被引用"),
            Self::Validation(_) => f.write_str("请检查通知字段"),
        }
    }
}

impl std::error::Error for NotificationError {}

const SELECT_NOTIFICATION: &str =
    "SELECT n.id, n.owner_id, n.name, n.url, n.method, n.content_type, n.headers, n.body,
        n.verify_tls, n.format_units, n.created_at, n.updated_at,
        (SELECT json_group_array(group_id) FROM
            (SELECT group_id FROM notification_group_members WHERE notification_id = n.id ORDER BY group_id))
     FROM notifications n";

fn notification_row(row: &Row<'_>) -> rusqlite::Result<Notification> {
    let groups: String = row.get(12)?;
    let group_ids = serde_json::from_str(&groups).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(12, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(Notification {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        config: NotificationConfig {
            name: row.get(2)?,
            url: row.get(3)?,
            method: row.get(4)?,
            content_type: row.get(5)?,
            headers: row.get(6)?,
            body: row.get(7)?,
            verify_tls: row.get(8)?,
            format_units: row.get(9)?,
        },
        group_ids,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn find_notification(connection: &Connection, id: i64) -> Result<Option<Notification>> {
    Ok(connection
        .query_row(
            &format!("{SELECT_NOTIFICATION} WHERE n.id = ?1"),
            [id],
            notification_row,
        )
        .optional()?)
}

pub async fn get_notification(database: &Database, id: i64) -> Result<Option<Notification>> {
    database
        .read(move |connection| find_notification(connection, id))
        .await
}

pub async fn list_notifications(database: &Database) -> Result<Vec<Notification>> {
    database
        .read(|connection| {
            Ok(connection
                .prepare(&format!("{SELECT_NOTIFICATION} ORDER BY n.id"))?
                .query_map([], notification_row)?
                .collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await
}

pub async fn save_notification(
    database: &Database,
    id: Option<i64>,
    owner_id: i64,
    config: NotificationConfig,
    now: i64,
) -> Result<Notification> {
    config.validate()?;
    database
        .write(move |tx| {
            let id = if let Some(id) = id {
                if find_notification(tx, id)?.is_none() {
                    return Err(NotificationError::NotFound.into());
                }
                tx.execute(
                    "UPDATE notifications SET name=?2,url=?3,method=?4,content_type=?5,
                headers=?6,body=?7,verify_tls=?8,format_units=?9,updated_at=?10 WHERE id=?1",
                    params![
                        id,
                        config.name,
                        config.url,
                        config.method,
                        config.content_type,
                        config.headers,
                        config.body,
                        config.verify_tls,
                        config.format_units,
                        now
                    ],
                )?;
                id
            } else {
                tx.execute(
                    "INSERT INTO notifications(owner_id,name,url,method,content_type,
                headers,body,verify_tls,format_units,created_at,updated_at)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)",
                    params![
                        owner_id,
                        config.name,
                        config.url,
                        config.method,
                        config.content_type,
                        config.headers,
                        config.body,
                        config.verify_tls,
                        config.format_units,
                        now
                    ],
                )?;
                tx.last_insert_rowid()
            };
            find_notification(tx, id)?.ok_or_else(|| NotificationError::NotFound.into())
        })
        .await
}

pub async fn delete_notifications(database: &Database, ids: Vec<i64>) -> Result<()> {
    database
        .write(move |tx| {
            let mut delete = tx.prepare("DELETE FROM notifications WHERE id = ?1")?;
            for id in ids {
                if delete.execute([id])? == 0 {
                    return Err(NotificationError::NotFound.into());
                }
            }
            Ok(())
        })
        .await
}

const SELECT_GROUP: &str =
    "SELECT g.id,g.owner_id,g.name,g.created_at,g.updated_at,
        (SELECT json_group_array(notification_id) FROM
            (SELECT notification_id FROM notification_group_members WHERE group_id = g.id ORDER BY notification_id))
     FROM notification_groups g";

fn group_row(row: &Row<'_>) -> rusqlite::Result<NotificationGroup> {
    let ids: String = row.get(5)?;
    let notification_ids = serde_json::from_str(&ids).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(NotificationGroup {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        config: GroupConfig {
            name: row.get(2)?,
            notification_ids,
        },
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

fn find_group(connection: &Connection, id: i64) -> Result<Option<NotificationGroup>> {
    Ok(connection
        .query_row(&format!("{SELECT_GROUP} WHERE g.id = ?1"), [id], group_row)
        .optional()?)
}

pub fn group_exists(connection: &Connection, id: i64) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM notification_groups WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?)
}

pub async fn list_groups(database: &Database) -> Result<Vec<NotificationGroup>> {
    database
        .read(|connection| {
            Ok(connection
                .prepare(&format!("{SELECT_GROUP} ORDER BY g.id"))?
                .query_map([], group_row)?
                .collect::<std::result::Result<Vec<_>, _>>()?)
        })
        .await
}

pub async fn save_group(
    database: &Database,
    id: Option<i64>,
    owner_id: i64,
    mut config: GroupConfig,
    now: i64,
) -> Result<NotificationGroup> {
    let mut errors = BTreeMap::new();
    if config.name.trim().is_empty() {
        errors.insert("name".into(), "required".into());
    }
    if config.notification_ids.iter().any(|id| *id <= 0) {
        errors.insert("notification_ids".into(), "invalid".into());
    }
    if !errors.is_empty() {
        return Err(NotificationError::Validation(errors).into());
    }
    config.notification_ids.sort_unstable();
    config.notification_ids.dedup();
    database.write(move |tx| {
        if let Some(id) = id {
            if !group_exists(tx, id)? {
                return Err(NotificationError::NotFound.into());
            }
        }
        let mut exists = tx.prepare("SELECT EXISTS(SELECT 1 FROM notifications WHERE id = ?1)")?;
        for notification_id in &config.notification_ids {
            if !exists.query_row([notification_id], |row| row.get::<_,bool>(0))? {
                return Err(NotificationError::Validation(BTreeMap::from([
                    ("notification_ids".into(), "not_found".into())
                ])).into());
            }
        }
        let id = if let Some(id) = id {
            tx.execute("UPDATE notification_groups SET name=?2,updated_at=?3 WHERE id=?1", params![id,config.name,now])?;
            tx.execute("DELETE FROM notification_group_members WHERE group_id = ?1", [id])?;
            id
        } else {
            tx.execute("INSERT INTO notification_groups(owner_id,name,created_at,updated_at) VALUES (?1,?2,?3,?3)", params![owner_id,config.name,now])?;
            tx.last_insert_rowid()
        };
        let mut insert = tx.prepare("INSERT INTO notification_group_members(group_id,notification_id) VALUES (?1,?2)")?;
        for notification_id in config.notification_ids {
            insert.execute((id, notification_id))?;
        }
        find_group(tx, id)?.ok_or_else(|| NotificationError::NotFound.into())
    }).await
}

pub async fn delete_groups(database: &Database, ids: Vec<i64>) -> Result<()> {
    database
        .write(move |tx| {
            for id in ids {
                if !group_exists(tx, id)? {
                    return Err(NotificationError::NotFound.into());
                }
                let referenced: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM services WHERE notification_group_id = ?1)
                 OR EXISTS(SELECT 1 FROM tasks WHERE notification_group_id = ?1)
                 OR EXISTS(SELECT 1 FROM alert_rules WHERE notification_group_id = ?1)
                 OR coalesce((SELECT json_extract(value, '$.notification_group_id') = ?1
                    FROM settings WHERE key = 'ip_change_notify'), 0)",
                    [id],
                    |row| row.get(0),
                )?;
                if referenced {
                    return Err(NotificationError::Referenced.into());
                }
                tx.execute("DELETE FROM notification_groups WHERE id = ?1", [id])?;
            }
            Ok(())
        })
        .await
}

pub async fn delivery(database: &Database, group_id: i64) -> Result<Option<(String, Vec<i64>)>> {
    database
        .read(move |connection| {
            let tx = connection.unchecked_transaction()?;
            if !group_exists(&tx, group_id)? {
                return Ok(None);
            }
            let language = tx.query_row(
                "SELECT value FROM settings WHERE key = 'language'",
                [],
                |row| row.get::<_, String>(0),
            )?;
            let language: String = serde_json::from_str(&language)?;
            let notifications = tx
                .prepare(
                    "SELECT notification_id FROM notification_group_members
            WHERE group_id = ?1 ORDER BY notification_id",
                )?
                .query_map([group_id], |row| row.get(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(Some((language, notifications)))
        })
        .await
}

pub async fn delivery_notification(
    database: &Database,
    group_id: i64,
    id: i64,
) -> Result<Option<Notification>> {
    database.read(move |connection| {
        Ok(connection.query_row(&format!("{SELECT_NOTIFICATION} WHERE n.id = ?1 AND EXISTS(
            SELECT 1 FROM notification_group_members m JOIN notification_groups g ON g.id = m.group_id
            WHERE m.group_id = ?2 AND m.notification_id = n.id)"), (id, group_id), notification_row).optional()?)
    }).await
}

#[cfg(test)]
mod tests;
