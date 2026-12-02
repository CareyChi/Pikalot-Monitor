use crate::{
    api_token::NodeAccess,
    notification,
    storage::{Database, Result},
    task,
};
use chrono::{DateTime, Datelike, Months};
use rusqlite::{named_params, params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
pub struct AlertChanges(Arc<Mutex<BTreeSet<i64>>>);

impl AlertChanges {
    fn publish(&self, ids: impl IntoIterator<Item = i64>) {
        self.0.lock().unwrap().extend(ids);
    }

    pub fn take(&self) -> BTreeSet<i64> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Condition {
    #[serde(rename = "type")]
    pub kind: String,
    pub duration: u32,
    pub min: f64,
    pub max: f64,
    pub cover: String,
    pub servers: BTreeMap<i64, bool>,
    pub ignore: BTreeMap<i64, bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_interval: Option<u32>,
    pub cycle_unit: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Condition {
    fn default() -> Self {
        Self {
            kind: String::new(),
            duration: 1,
            min: 0.0,
            max: 0.0,
            cover: "all".into(),
            servers: BTreeMap::new(),
            ignore: BTreeMap::new(),
            cycle_start: None,
            cycle_interval: None,
            cycle_unit: "hour".into(),
            extra: BTreeMap::new(),
        }
    }
}

impl Condition {
    pub fn is_cycle(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "transfer_in_cycle" | "transfer_out_cycle" | "transfer_all_cycle"
        )
    }

    pub fn covers(&self, node_id: i64) -> bool {
        match self.cover.as_str() {
            "all" => !self.ignore.get(&node_id).copied().unwrap_or(false),
            "only" => self.servers.get(&node_id).copied().unwrap_or(false),
            _ => false,
        }
    }

    fn allowed(&self, access: &NodeAccess) -> bool {
        match access {
            NodeAccess::All => true,
            NodeAccess::Only(_) => {
                self.cover == "only"
                    && self
                        .servers
                        .iter()
                        .all(|(&id, &marked)| !marked || access.allows(id))
            }
        }
    }

    pub fn outside(&self, value: f64) -> bool {
        (self.min != 0.0 && value < self.min) || (self.max != 0.0 && value > self.max)
    }

    pub fn period_start(&self, now_ms: i64) -> Option<i64> {
        let anchor = DateTime::parse_from_rfc3339(self.cycle_start.as_deref()?).ok()?;
        let interval = i64::from(self.cycle_interval.filter(|value| *value > 0)?);
        let anchor_ms = anchor.timestamp_millis();
        if now_ms < anchor_ms {
            return None;
        }
        let step_ms = match self.cycle_unit.as_str() {
            "hour" => Some(interval * 3_600_000),
            "day" => Some(interval * 86_400_000),
            "week" => Some(interval * 604_800_000),
            "month" | "year" => None,
            _ => return None,
        };
        if let Some(step_ms) = step_ms {
            return Some(anchor_ms + (now_ms - anchor_ms) / step_ms * step_ms);
        }
        let now = DateTime::from_timestamp_millis(now_ms)?.with_timezone(anchor.offset());
        let months = i64::from(now.year() - anchor.year()) * 12 + i64::from(now.month())
            - i64::from(anchor.month());
        let step_months = if self.cycle_unit == "year" {
            interval * 12
        } else {
            interval
        };
        let mut step = months / step_months;
        let date_at = |step| {
            let months = u32::try_from(step * step_months).ok()?;
            anchor.checked_add_months(Months::new(months))
        };
        let candidate = date_at(step)?;
        if candidate.timestamp_millis() > now_ms {
            step -= 1;
        }
        Some(date_at(step)?.timestamp_millis())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct AlertConfig {
    pub name: String,
    pub rules: Vec<Condition>,
    pub notification_group_id: Option<i64>,
    pub trigger_mode: String,
    pub failure_task_ids: Vec<i64>,
    pub recover_task_ids: Vec<i64>,
    pub enabled: bool,
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            rules: vec![],
            notification_group_id: None,
            trigger_mode: "always".into(),
            failure_task_ids: vec![],
            recover_task_ids: vec![],
            enabled: true,
        }
    }
}

impl AlertConfig {
    pub fn allowed(&self, access: &NodeAccess) -> bool {
        self.rules.iter().all(|condition| condition.allowed(access))
    }

    pub fn covers(&self, node_id: i64) -> bool {
        self.rules.iter().any(|condition| condition.covers(node_id))
    }

    fn validate(&mut self, connection: &Connection, access: &NodeAccess) -> Result<()> {
        let mut fields = BTreeMap::new();
        if self.name.trim().is_empty() {
            fields.insert("name".into(), "required".into());
        }
        if self.rules.is_empty() {
            fields.insert("rules".into(), "required".into());
        }
        if !matches!(self.trigger_mode.as_str(), "always" | "once") {
            fields.insert("trigger_mode".into(), "invalid".into());
        }
        for (index, condition) in self.rules.iter().enumerate() {
            let prefix = format!("rules.{index}");
            if !matches!(
                condition.kind.as_str(),
                "cpu"
                    | "memory"
                    | "swap"
                    | "disk"
                    | "net_in_speed"
                    | "net_out_speed"
                    | "net_all_speed"
                    | "transfer_in"
                    | "transfer_out"
                    | "transfer_all"
                    | "offline"
                    | "transfer_in_cycle"
                    | "transfer_out_cycle"
                    | "transfer_all_cycle"
                    | "load1"
                    | "load5"
                    | "load15"
                    | "tcp_conn_count"
                    | "udp_conn_count"
                    | "process_count"
                    | "temperature_max"
            ) {
                fields.insert(format!("{prefix}.type"), "invalid".into());
            }
            if condition.duration == 0 || usize::try_from(condition.duration).is_err() {
                fields.insert(format!("{prefix}.duration"), "invalid".into());
            }
            for (name, value) in [("min", condition.min), ("max", condition.max)] {
                if !value.is_finite() {
                    fields.insert(format!("{prefix}.{name}"), "invalid".into());
                }
            }
            if !matches!(condition.cover.as_str(), "all" | "only") {
                fields.insert(format!("{prefix}.cover"), "invalid".into());
            }
            for (field, nodes) in [
                ("servers", &condition.servers),
                ("ignore", &condition.ignore),
            ] {
                for id in nodes.keys() {
                    let exists: bool = connection.query_row(
                        "SELECT EXISTS(SELECT 1 FROM nodes WHERE id=?1)",
                        [id],
                        |row| row.get(0),
                    )?;
                    if !exists {
                        fields.insert(format!("{prefix}.{field}.{id}"), "invalid_reference".into());
                    }
                }
            }
            if !matches!(
                condition.cycle_unit.as_str(),
                "hour" | "day" | "week" | "month" | "year"
            ) {
                fields.insert(format!("{prefix}.cycle_unit"), "invalid".into());
            }
            if condition.is_cycle() {
                if condition
                    .cycle_start
                    .as_deref()
                    .is_none_or(|value| DateTime::parse_from_rfc3339(value).is_err())
                {
                    fields.insert(format!("{prefix}.cycle_start"), "invalid".into());
                }
                if condition.cycle_interval.is_none_or(|value| value == 0) {
                    fields.insert(format!("{prefix}.cycle_interval"), "invalid".into());
                }
            }
        }
        if let Some(id) = self.notification_group_id {
            if !notification::group_exists(connection, id)? {
                fields.insert("notification_group_id".into(), "invalid_reference".into());
            }
        }
        for (name, ids) in [
            ("failure_task_ids", &mut self.failure_task_ids),
            ("recover_task_ids", &mut self.recover_task_ids),
        ] {
            for (index, id) in ids.iter().enumerate() {
                match task::find_in_conn(connection, *id, access) {
                    Ok(_) => {}
                    Err(error)
                        if error
                            .downcast_ref::<task::TaskError>()
                            .is_some_and(|error| matches!(error, task::TaskError::NotFound)) =>
                    {
                        fields.insert(format!("{name}.{index}"), "invalid_reference".into());
                    }
                    Err(error) => return Err(error),
                }
            }
            ids.sort_unstable();
            ids.dedup();
        }
        if fields.is_empty() {
            Ok(())
        } else {
            Err(AlertError::Validation(fields).into())
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct AlertRule {
    pub id: i64,
    pub owner_id: i64,
    #[serde(flatten)]
    pub config: AlertConfig,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug)]
pub enum AlertError {
    NotFound,
    Forbidden,
    Validation(BTreeMap<String, String>),
}

impl fmt::Display for AlertError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotFound => "警报规则不存在",
            Self::Forbidden => "警报规则超出API令牌节点范围",
            Self::Validation(_) => "警报规则字段非法",
        })
    }
}

impl std::error::Error for AlertError {}

const SELECT: &str = "SELECT id,owner_id,name,rules,notification_group_id,trigger_mode,
    failure_task_ids,recover_task_ids,enabled,created_at,updated_at FROM alert_rules";

fn from_row(row: &Row<'_>) -> Result<AlertRule> {
    Ok(AlertRule {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        config: AlertConfig {
            name: row.get(2)?,
            rules: serde_json::from_str(&row.get::<_, String>(3)?)?,
            notification_group_id: row.get(4)?,
            trigger_mode: row.get(5)?,
            failure_task_ids: serde_json::from_str(&row.get::<_, String>(6)?)?,
            recover_task_ids: serde_json::from_str(&row.get::<_, String>(7)?)?,
            enabled: row.get(8)?,
        },
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn find(connection: &Connection, id: i64, access: &NodeAccess) -> Result<AlertRule> {
    let mut query = connection.prepare(&format!("{SELECT} WHERE id=?1"))?;
    let mut rows = query.query([id])?;
    let rule = from_row(rows.next()?.ok_or(AlertError::NotFound)?)?;
    if !rule.config.allowed(access) {
        return Err(AlertError::NotFound.into());
    }
    Ok(rule)
}

pub fn enabled(connection: &Connection) -> Result<Vec<AlertRule>> {
    let mut query = connection.prepare(&format!("{SELECT} WHERE enabled=1 ORDER BY id"))?;
    let mut rows = query.query([])?;
    let mut rules = Vec::new();
    while let Some(row) = rows.next()? {
        rules.push(from_row(row)?);
    }
    Ok(rules)
}

pub async fn list(database: &Database, access: NodeAccess) -> Result<Vec<AlertRule>> {
    database
        .read(move |connection| {
            let mut query = connection.prepare(&format!("{SELECT} ORDER BY id"))?;
            let mut rows = query.query([])?;
            let mut rules = Vec::new();
            while let Some(row) = rows.next()? {
                let rule = from_row(row)?;
                if rule.config.allowed(&access) {
                    rules.push(rule);
                }
            }
            Ok(rules)
        })
        .await
}

#[allow(clippy::too_many_arguments)]
pub async fn save(
    database: &Database,
    changes: &AlertChanges,
    owner_id: i64,
    id: Option<i64>,
    access: NodeAccess,
    mut config: AlertConfig,
    now: i64,
) -> Result<AlertRule> {
    let changes = changes.clone();
    database.write_with_completion(move |transaction| {
        let result = (|| {
            let owner_id = match id {
                Some(id) => find(transaction, id, &access)?.owner_id,
                None => owner_id,
            };
            config.validate(transaction, &access)?;
            if !config.allowed(&access) { return Err(AlertError::Forbidden.into()); }
            let parameters = named_params! {
                ":id":id, ":owner":owner_id, ":name":config.name,
                ":rules":serde_json::to_string(&config.rules)?,
                ":group":config.notification_group_id, ":mode":config.trigger_mode,
                ":failure":serde_json::to_string(&config.failure_task_ids)?,
                ":recover":serde_json::to_string(&config.recover_task_ids)?,
                ":enabled":config.enabled, ":now":now
            };
            let id = if let Some(id) = id {
                transaction.execute("UPDATE alert_rules SET owner_id=:owner,name=:name,rules=:rules,
                    notification_group_id=:group,trigger_mode=:mode,failure_task_ids=:failure,
                    recover_task_ids=:recover,enabled=:enabled,updated_at=:now WHERE id=:id", parameters)?;
                transaction.execute("DELETE FROM alert_state WHERE rule_id=?1", [id])?;
                id
            } else {
                transaction.execute("INSERT INTO alert_rules(id,owner_id,name,rules,notification_group_id,
                    trigger_mode,failure_task_ids,recover_task_ids,enabled,created_at,updated_at)
                    VALUES(:id,:owner,:name,:rules,:group,:mode,:failure,:recover,:enabled,:now,:now)", parameters)?;
                transaction.last_insert_rowid()
            };
            find(transaction, id, &access)
        })();
        let changed = result.as_ref().ok().map(|rule| rule.id);
        (result, move |committed| {
            if committed { changes.publish(changed); }
        })
    }).await
}

pub async fn delete(
    database: &Database,
    changes: &AlertChanges,
    access: NodeAccess,
    mut ids: Vec<i64>,
) -> Result<()> {
    ids.sort_unstable();
    ids.dedup();
    let changes = changes.clone();
    database
        .write_with_completion(move |transaction| {
            let result = (|| {
                if ids.is_empty() || ids.iter().any(|id| *id <= 0) {
                    return Err(AlertError::Validation(BTreeMap::from([(
                        "ids".into(),
                        "invalid".into(),
                    )]))
                    .into());
                }
                for id in &ids {
                    find(transaction, *id, &access)?;
                }
                for id in &ids {
                    transaction.execute("DELETE FROM alert_rules WHERE id=?1", [id])?;
                }
                Ok(())
            })();
            (result, move |committed| {
                if committed {
                    changes.publish(ids);
                }
            })
        })
        .await
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Silence {
    pub last_notified_at: Option<i64>,
    pub seconds: i64,
}

impl Silence {
    pub fn allow(&mut self, now: i64) -> bool {
        if self
            .last_notified_at
            .is_some_and(|last| now.saturating_sub(last) < self.seconds * 1000)
        {
            return false;
        }
        self.last_notified_at = Some(now);
        self.seconds = if self.seconds == 0 {
            900
        } else {
            (self.seconds * 2).min(86_400)
        };
        true
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlertState {
    pub abnormal: bool,
    pub silence: Silence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertEvent {
    Enter,
    Repeat,
    Recover,
}

impl AlertState {
    pub fn observe(&mut self, abnormal: bool, trigger_mode: &str, now: i64) -> Option<AlertEvent> {
        let changed = self.abnormal != abnormal;
        let event = if changed {
            self.abnormal = abnormal;
            self.silence = Silence::default();
            if abnormal {
                AlertEvent::Enter
            } else {
                AlertEvent::Recover
            }
        } else if abnormal && trigger_mode == "always" {
            AlertEvent::Repeat
        } else {
            return None;
        };
        self.silence.allow(now).then_some(event)
    }
}

pub fn read_state(connection: &Connection, rule_id: i64, node_id: i64) -> Result<AlertState> {
    Ok(connection.query_row(
        "SELECT abnormal,last_notified_at,silence_secs FROM alert_state WHERE rule_id=?1 AND node_id=?2",
        params![rule_id,node_id],
        |row| Ok(AlertState {
            abnormal: row.get(0)?,
            silence: Silence { last_notified_at: row.get(1)?, seconds: row.get(2)? },
        }),
    ).optional()?.unwrap_or_default())
}

pub fn save_state(
    connection: &Connection,
    rule_id: i64,
    node_id: i64,
    state: AlertState,
) -> Result<()> {
    connection.execute("INSERT INTO alert_state(rule_id,node_id,abnormal,last_notified_at,silence_secs)
        VALUES(?1,?2,?3,?4,?5) ON CONFLICT(rule_id,node_id) DO UPDATE SET
        abnormal=excluded.abnormal,last_notified_at=excluded.last_notified_at,silence_secs=excluded.silence_secs",
        params![rule_id,node_id,state.abnormal,state.silence.last_notified_at,state.silence.seconds])?;
    Ok(())
}

pub fn retention_start(
    connection: &Connection,
    node_id: i64,
    now: i64,
    fallback: i64,
) -> Result<i64> {
    let mut before = fallback;
    for rule in enabled(connection)? {
        for condition in rule.config.rules {
            if condition.is_cycle() && condition.covers(node_id) {
                if let Some(start) = condition.period_start(now) {
                    before = before.min(start);
                }
            }
        }
    }
    Ok(before)
}

#[cfg(test)]
mod tests;
