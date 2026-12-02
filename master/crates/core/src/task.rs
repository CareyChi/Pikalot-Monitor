use crate::{
    api_token::NodeAccess,
    storage::{Database, Result},
};
use croner::{
    parser::{CronParser, Seconds, Year},
    Cron,
};
use rusqlite::{named_params, params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, sync::Arc};
use tokio::sync::Notify;

#[derive(Clone, Default)]
pub struct TaskChanges(Arc<Notify>);
impl TaskChanges {
    pub async fn notified(&self) {
        self.0.notified().await;
    }
    pub fn publish(&self) {
        self.0.notify_one();
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct TaskConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub schedule: Option<String>,
    pub command: String,
    pub cover: String,
    pub server_ids: Vec<i64>,
    pub notification_group_id: Option<i64>,
    pub notify_success: bool,
}
impl Default for TaskConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: "cron".into(),
            schedule: None,
            command: String::new(),
            cover: "include".into(),
            server_ids: vec![],
            notification_group_id: None,
            notify_success: false,
        }
    }
}

pub fn parse_cron(expression: &str) -> std::result::Result<Cron, croner::errors::CronError> {
    CronParser::builder()
        .seconds(Seconds::Required)
        .year(Year::Disallowed)
        .build()
        .parse(expression)
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Task {
    pub id: i64,
    pub owner_id: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_run_at: Option<i64>,
    pub last_success: Option<bool>,
    #[serde(flatten)]
    pub config: TaskConfig,
}

#[derive(Debug)]
pub enum TaskError {
    NotFound,
    Forbidden,
    Conflict,
    Validation(BTreeMap<String, String>),
}
impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFound => "任务不存在",
            Self::Forbidden => "任务超出API令牌节点范围",
            Self::Conflict => "任务仍被引用或不支持此操作",
            Self::Validation(_) => "任务字段非法",
        })
    }
}
impl std::error::Error for TaskError {}

impl TaskConfig {
    fn validate(&mut self, connection: &Connection) -> Result<()> {
        let mut fields = BTreeMap::new();
        for (name, value) in [("name", &self.name), ("command", &self.command)] {
            if value.trim().is_empty() {
                fields.insert(name.into(), "required".into());
            }
        }
        match self.kind.as_str() {
            "cron" => {
                if self
                    .schedule
                    .as_ref()
                    .is_none_or(|value| parse_cron(value).is_err())
                {
                    fields.insert("schedule".into(), "invalid".into());
                }
                if self.cover == "alert_node" {
                    fields.insert("cover".into(), "invalid".into());
                }
            }
            "trigger" => {
                if self.schedule.is_some() {
                    fields.insert("schedule".into(), "not_allowed".into());
                }
            }
            _ => {
                fields.insert("type".into(), "invalid".into());
            }
        }
        if !matches!(self.cover.as_str(), "include" | "exclude" | "alert_node") {
            fields.insert("cover".into(), "invalid".into());
        }
        if self.cover == "alert_node" && !self.server_ids.is_empty() {
            fields.insert("server_ids".into(), "must_be_empty".into());
        }
        for (index, id) in self.server_ids.iter().enumerate() {
            let exists: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if !exists {
                fields.insert(format!("server_ids.{index}"), "invalid_reference".into());
            }
        }
        if let Some(id) = self.notification_group_id {
            let exists: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM notification_groups WHERE id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if !exists {
                fields.insert("notification_group_id".into(), "invalid_reference".into());
            }
        }
        if !fields.is_empty() {
            return Err(TaskError::Validation(fields).into());
        }
        self.server_ids.sort_unstable();
        self.server_ids.dedup();
        Ok(())
    }
    pub fn allowed(&self, access: &NodeAccess) -> bool {
        access.allows_cover(&self.cover, &self.server_ids)
    }
    pub fn covers(&self, id: i64, alert_node: Option<i64>) -> bool {
        match self.cover.as_str() {
            "include" => self.server_ids.contains(&id),
            "exclude" => !self.server_ids.contains(&id),
            "alert_node" => alert_node == Some(id),
            _ => false,
        }
    }
}
const SELECT: &str = "SELECT id,owner_id,name,type,schedule,command,cover,server_ids,
    notification_group_id,notify_success,last_run_at,last_success,created_at,updated_at FROM tasks";
fn from_row(row: &Row<'_>) -> Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        config: TaskConfig {
            name: row.get(2)?,
            kind: row.get(3)?,
            schedule: row.get(4)?,
            command: row.get(5)?,
            cover: row.get(6)?,
            server_ids: serde_json::from_str(&row.get::<_, String>(7)?)?,
            notification_group_id: row.get(8)?,
            notify_success: row.get(9)?,
        },
        last_run_at: row.get(10)?,
        last_success: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}
pub fn find_in_conn(connection: &Connection, id: i64, access: &NodeAccess) -> Result<Task> {
    let mut query = connection.prepare(&format!("{SELECT} WHERE id=?1"))?;
    let mut rows = query.query([id])?;
    let task = from_row(rows.next()?.ok_or(TaskError::NotFound)?)?;
    if !task.config.allowed(access) {
        return Err(TaskError::NotFound.into());
    }
    Ok(task)
}
pub async fn get(database: &Database, id: i64, access: NodeAccess) -> Result<Task> {
    database.read(move |c| find_in_conn(c, id, &access)).await
}
pub async fn list(database: &Database, access: NodeAccess) -> Result<Vec<Task>> {
    database
        .read(move |c| {
            let mut query = c.prepare(&format!("{SELECT} ORDER BY id"))?;
            let mut rows = query.query([])?;
            let mut tasks = Vec::new();
            while let Some(row) = rows.next()? {
                let task = from_row(row)?;
                if task.config.allowed(&access) {
                    tasks.push(task);
                }
            }
            Ok(tasks)
        })
        .await
}
#[allow(clippy::too_many_arguments)]
pub async fn save(
    database: &Database,
    changes: &TaskChanges,
    owner_id: i64,
    id: Option<i64>,
    access: NodeAccess,
    mut config: TaskConfig,
    now: i64,
) -> Result<Task> {
    let changes = changes.clone();
    database.write_with_completion(move|tx|{
        let result=(||{
            let owner_id=match id {Some(id)=>find_in_conn(tx,id,&access)?.owner_id,None=>owner_id};
            config.validate(tx)?;
            if !config.allowed(&access) {return Err(TaskError::Forbidden.into());}
            let values=named_params!{":id":id,":owner":owner_id,":name":config.name,":type":config.kind,
                ":schedule":config.schedule,":command":config.command,":cover":config.cover,
                ":servers":serde_json::to_string(&config.server_ids)?,":group":config.notification_group_id,
                ":success":config.notify_success,":now":now};
            let id=if let Some(id)=id {
                tx.execute("UPDATE tasks SET owner_id=:owner,name=:name,type=:type,schedule=:schedule,
                    command=:command,cover=:cover,server_ids=:servers,notification_group_id=:group,
                    notify_success=:success,updated_at=:now WHERE id=:id",values)?;
                id
            } else {
                tx.execute("INSERT INTO tasks(id,owner_id,name,type,schedule,command,cover,server_ids,
                    notification_group_id,notify_success,created_at,updated_at)
                    VALUES(:id,:owner,:name,:type,:schedule,:command,:cover,:servers,:group,:success,:now,:now)",values)?;
                tx.last_insert_rowid()
            };
            find_in_conn(tx,id,&access)
        })();
        (result,move|committed|if committed {changes.publish()})
    }).await
}
pub async fn delete(
    database: &Database,
    changes: &TaskChanges,
    access: NodeAccess,
    ids: Vec<i64>,
) -> Result<()> {
    let changes = changes.clone();
    database.write_with_completion(move|tx|{
        let result=(||{
            if ids.is_empty() || ids.iter().any(|id|*id<=0) {
                return Err(TaskError::Validation(BTreeMap::from([("ids".into(),"invalid".into())])).into());
            }
            for id in &ids {
                find_in_conn(tx,*id,&access)?;
                let used:bool=tx.query_row("SELECT EXISTS(
                    SELECT 1 FROM services s,json_each(s.failure_task_ids) j WHERE j.value=?1
                    UNION ALL SELECT 1 FROM services s,json_each(s.recover_task_ids) j WHERE j.value=?1
                    UNION ALL SELECT 1 FROM alert_rules a,json_each(a.failure_task_ids) j WHERE j.value=?1
                    UNION ALL SELECT 1 FROM alert_rules a,json_each(a.recover_task_ids) j WHERE j.value=?1)",
                    [id],|r|r.get(0))?;
                if used {return Err(TaskError::Conflict.into());}
            }
            for id in ids {tx.execute("DELETE FROM tasks WHERE id=?1",[id])?;}
            Ok(())
        })();
        (result,move|committed|if committed {changes.publish()})
    }).await
}
pub async fn allocate_run_id(database: &Database, now: i64) -> Result<u64> {
    database
        .write(move |tx| {
            let previous: Option<String> = tx
                .query_row(
                    "SELECT value FROM settings WHERE key='_task_run_id'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            let previous = previous.map(|v| v.parse::<i64>()).transpose()?.unwrap_or(0);
            let next = previous
                .checked_add(1)
                .ok_or("任务编号已耗尽")?
                .max(now)
                .max(1);
            tx.execute(
                "INSERT INTO settings(key,value) VALUES('_task_run_id',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [next.to_string()],
            )?;
            Ok(next as u64)
        })
        .await
}
#[derive(Clone, Debug)]
pub struct Target {
    pub id: i64,
    pub name: String,
}
pub struct Execution {
    pub task: Task,
    pub targets: Vec<Target>,
}
pub async fn execution(
    database: &Database,
    id: i64,
    access: NodeAccess,
    alert_node: Option<i64>,
    manual: bool,
) -> Result<Execution> {
    database
        .read(move |connection| {
            let tx = connection.unchecked_transaction()?;
            let task = find_in_conn(&tx, id, &access)?;
            if manual && task.config.cover == "alert_node" {
                return Err(TaskError::Conflict.into());
            }
            let mut query = tx.prepare("SELECT id,name FROM nodes ORDER BY id")?;
            let mut rows = query.query([])?;
            let mut targets = Vec::new();
            while let Some(row) = rows.next()? {
                let id = row.get(0)?;
                if task.config.covers(id, alert_node) && access.allows(id) {
                    targets.push(Target {
                        id,
                        name: row.get(1)?,
                    });
                }
            }
            Ok(Execution { task, targets })
        })
        .await
}
pub async fn record_result(
    database: &Database,
    id: i64,
    dispatched_at: i64,
    success: bool,
) -> Result<bool> {
    database
        .write(move |tx| {
            let changed = tx.execute(
                "UPDATE tasks SET last_run_at=?2,last_success=?3 WHERE id=?1",
                params![id, dispatched_at, success],
            )?;
            Ok(changed != 0)
        })
        .await
}

#[cfg(test)]
mod tests;
