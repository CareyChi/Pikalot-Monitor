use crate::storage::{Database, Result};
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channels {
    pub master: String,
    pub default_agent: String,
    pub default_agent_automatic: bool,
    pub github_mirrors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeChannel {
    pub selection: String,
    pub default_channel: String,
    pub auto_update_mode: String,
    pub default_automatic: bool,
    pub github_mirrors: Vec<String>,
}

impl NodeChannel {
    pub fn automatic(&self) -> bool {
        match self.auto_update_mode.as_str() {
            "enabled" => true,
            "disabled" => false,
            _ => self.default_automatic,
        }
    }

    pub fn effective(&self) -> &str {
        if self.selection == "default" {
            &self.default_channel
        } else {
            &self.selection
        }
    }
}

pub fn valid_channel(channel: &str) -> bool {
    matches!(channel, "stable" | "dev")
}

pub fn valid_selection(channel: &str) -> bool {
    channel == "default" || valid_channel(channel)
}

pub fn valid_auto_update_mode(mode: &str) -> bool {
    matches!(mode, "default" | "enabled" | "disabled")
}

pub fn read_default_automatic(connection: &Connection) -> Result<bool> {
    let raw: Option<String> = connection
        .query_row(
            "SELECT value FROM settings WHERE key='default_agent_automatic'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .map(|value| serde_json::from_str(&value))
        .transpose()?
        .unwrap_or(true))
}

fn read_setting(connection: &Connection, key: &str, fallback: &str) -> Result<String> {
    let value: Option<String> = connection
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    match value {
        Some(value) => Ok(serde_json::from_str(&value)?),
        None => Ok(fallback.into()),
    }
}

pub fn read_mirrors(connection: &Connection) -> Result<Vec<String>> {
    let raw: Option<String> = connection
        .query_row(
            "SELECT value FROM settings WHERE key='github_mirrors'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    match raw {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(vec!["https://gh-proxy.org/".into()]),
    }
}

pub async fn mirrors(database: &Database) -> Result<Vec<String>> {
    database.read(read_mirrors).await
}

pub fn read(connection: &Connection, master_fallback: &str) -> Result<Channels> {
    Ok(Channels {
        master: read_setting(connection, "master_update_channel", master_fallback)?,
        default_agent: read_setting(connection, "default_agent_update_channel", "stable")?,
        default_agent_automatic: read_default_automatic(connection)?,
        github_mirrors: read_mirrors(connection)?,
    })
}

fn write_setting(connection: &Connection, key: &str, value: &str) -> Result<()> {
    if !valid_channel(value) {
        return Err("更新通道须为 stable 或 dev".into());
    }
    connection.execute(
        "INSERT INTO settings(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, serde_json::to_string(value)?],
    )?;
    Ok(())
}

pub fn set_master_channel(connection: &Connection, channel: &str) -> Result<()> {
    write_setting(connection, "master_update_channel", channel)
}

pub async fn load(database: &Database, master_fallback: String) -> Result<Channels> {
    database
        .read(move |connection| read(connection, &master_fallback))
        .await
}

pub async fn save(
    database: &Database,
    master: Option<String>,
    default_agent: Option<String>,
    github_mirrors: Option<Vec<String>>,
    default_agent_automatic: Option<bool>,
) -> Result<()> {
    database.write(move |tx| {
        if let Some(channel) = master { set_master_channel(tx, &channel)?; }
        if let Some(channel) = default_agent { write_setting(tx, "default_agent_update_channel", &channel)?; }
        if let Some(automatic) = default_agent_automatic {
            tx.execute("INSERT INTO settings(key,value) VALUES ('default_agent_automatic',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [serde_json::to_string(&automatic)?])?;
        }
        if let Some(mirrors) = github_mirrors {
            tx.execute("INSERT INTO settings(key,value) VALUES ('github_mirrors',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [serde_json::to_string(&mirrors)?])?;
        }
        Ok(())
    }).await
}

pub async fn load_node(database: &Database, id: i64) -> Result<NodeChannel> {
    database
        .read(move |connection| {
            let (selection, auto_update_mode) = connection.query_row(
                "SELECT update_channel, auto_update_mode FROM nodes WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let default_channel =
                read_setting(connection, "default_agent_update_channel", "stable")?;
            Ok(NodeChannel {
                selection,
                default_channel,
                auto_update_mode,
                default_automatic: read_default_automatic(connection)?,
                github_mirrors: read_mirrors(connection)?,
            })
        })
        .await
}

pub async fn save_node(database: &Database, id: i64, selection: String) -> Result<()> {
    if !valid_selection(&selection) {
        return Err("节点更新通道无效".into());
    }
    database
        .write(move |tx| {
            if tx.execute(
                "UPDATE nodes SET update_channel = ?2 WHERE id = ?1",
                params![id, selection],
            )? != 1
            {
                return Err("节点不存在".into());
            }
            Ok(())
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{migrations, open_writable, MAIN_DB_FILENAME};

    #[tokio::test]
    async fn saves_independent_channels_and_ordered_mirrors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MAIN_DB_FILENAME);
        {
            let mut conn = open_writable(&path).unwrap();
            migrations::apply(&mut conn, &[migrations::core()]).unwrap();
            conn.execute_batch(
                "INSERT INTO users (id, username, password_hash, role, agent_secret) VALUES(1,'fixture','hash','admin','fixture');
                 INSERT INTO nodes (id, uuid, owner_id, name) VALUES(1,'550e8400-e29b-41d4-a716-446655440001',1,'inherit'),
                 (2,'550e8400-e29b-41d4-a716-446655440002',1,'explicit');"
            ).unwrap();
        }
        let db = Database::open(path).unwrap();
        assert_eq!(load_node(&db, 1).await.unwrap().effective(), "stable");
        save_node(&db, 2, "stable".into()).await.unwrap();
        let ordered = vec![
            "https://first.example.com/".into(),
            "https://second.example.com/".into(),
        ];
        save(
            &db,
            Some("stable".into()),
            Some("dev".into()),
            Some(ordered.clone()),
            Some(false),
        )
        .await
        .unwrap();
        let inherited = load_node(&db, 1).await.unwrap();
        assert_eq!(inherited.selection, "default");
        assert_eq!(inherited.effective(), "dev");
        assert!(!inherited.automatic());
        assert_eq!(inherited.github_mirrors, ordered);
        assert_eq!(load_node(&db, 2).await.unwrap().effective(), "stable");
        assert_eq!(
            crate::node::load_upgrade_target(&db, 1)
                .await
                .unwrap()
                .unwrap()
                .effective_update_channel,
            "dev"
        );
        assert_eq!(load(&db, "dev".into()).await.unwrap().master, "stable");
        assert!(save_node(&db, 1, "invalid".into()).await.is_err());
        save(&db, None, Some("stable".into()), Some(vec![]), None)
            .await
            .unwrap();
        assert_eq!(load_node(&db, 1).await.unwrap().effective(), "stable");
        assert!(mirrors(&db).await.unwrap().is_empty());
    }
}
