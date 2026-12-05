use crate::{
    api_token::NodeAccess,
    settings::load_monitor_defaults,
    storage::{valid_agent_address, Database, Result, Transaction},
};
use rusqlite::{named_params, params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    net::IpAddr,
};
use tokio::sync::broadcast;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonitoringEvent {
    Changed,
    Deleted(Vec<i64>),
    NodeChanged(i64),
    NodeDeleted(i64),
}

#[derive(Clone)]
pub struct MonitoringEvents(broadcast::Sender<MonitoringEvent>);

impl Default for MonitoringEvents {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(64);
        Self(sender)
    }
}

impl MonitoringEvents {
    pub fn subscribe(&self) -> broadcast::Receiver<MonitoringEvent> {
        self.0.subscribe()
    }

    pub fn node_changed(&self, id: i64) {
        self.publish(MonitoringEvent::NodeChanged(id));
    }

    pub fn node_deleted(&self, id: i64) {
        self.publish(MonitoringEvent::NodeDeleted(id));
    }

    pub(crate) fn publish(&self, event: MonitoringEvent) {
        // 当前没有订阅者时，调用方稍后从数据库读取初始配置。
        let _ = self.0.send(event);
    }

    async fn write<T: Send + 'static>(
        &self,
        database: &Database,
        event: MonitoringEvent,
        write: impl FnOnce(&Transaction<'_>) -> Result<T> + Send + 'static,
        after_commit: impl FnOnce() + Send + 'static,
    ) -> Result<T> {
        let events = self.clone();
        database
            .write_with_completion(move |tx| {
                (write(tx), move |committed| {
                    if committed {
                        events.publish(event);
                        after_commit();
                    }
                })
            })
            .await
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProbeMode {
    Default,
    Large,
    Small,
}

impl ProbeMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Large => "large",
            Self::Small => "small",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceConfig {
    pub name: String,
    pub weight: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub target: String,
    pub operator: String,
    pub ip_family: String,
    pub interval_secs: i64,
    pub use_default_interval: bool,
    pub probe_mode: Option<ProbeMode>,
    pub packet_size: Option<i64>,
    pub cover: String,
    pub server_ids: Vec<i64>,
    pub hidden_for_guest: bool,
    pub notification_group_id: Option<i64>,
    pub notify_failure: bool,
    pub max_latency_ms: i64,
    pub min_latency_ms: i64,
    pub notify_latency: bool,
    pub enable_trigger_tasks: bool,
    pub failure_task_ids: Vec<i64>,
    pub recover_task_ids: Vec<i64>,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            weight: 0,
            kind: "http".into(),
            target: String::new(),
            operator: "other".into(),
            ip_family: "ipv4".into(),
            interval_secs: 6,
            use_default_interval: true,
            probe_mode: None,
            packet_size: None,
            cover: "exclude".into(),
            server_ids: Vec::new(),
            hidden_for_guest: false,
            notification_group_id: None,
            notify_failure: false,
            max_latency_ms: 0,
            min_latency_ms: 0,
            notify_latency: false,
            enable_trigger_tasks: false,
            failure_task_ids: Vec::new(),
            recover_task_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Certificate {
    pub not_after: i64,
    pub issuer: String,
    pub sha256: String,
}

#[derive(Debug, Serialize)]
pub struct MonitoringService {
    pub id: i64,
    pub owner_id: i64,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(flatten)]
    pub config: ServiceConfig,
    pub effective_packet_size: i64,
    pub effective_interval_secs: i64,
    pub unsupported_server_ids: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub certificate: Option<Certificate>,
}

#[derive(Debug)]
pub enum ServiceError {
    NotFound,
    Forbidden,
    Validation(BTreeMap<String, String>),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("监测服务不存在"),
            Self::Forbidden => f.write_str("监测覆盖范围超出 API 令牌授权"),
            Self::Validation(_) => f.write_str("请检查请求字段"),
        }
    }
}

impl std::error::Error for ServiceError {}

fn http_scheme(target: &str) -> Option<&str> {
    let (scheme, _) = target.split_once("://")?;
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")).then_some(scheme)
}

fn valid_target(kind: &str, target: &str) -> bool {
    match kind {
        "http" => {
            let Some(scheme) = http_scheme(target) else {
                return false;
            };
            if target
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
            {
                return false;
            }
            let authority = target[scheme.len() + 3..]
                .split(['/', '?', '#'])
                .next()
                .unwrap();
            let host = authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host);
            valid_agent_address(host) || valid_agent_address(&format!("{host}:80"))
        }
        "icmp" => {
            target.parse::<IpAddr>().is_ok()
                || (!target.contains([':', '[', ']'])
                    && valid_agent_address(&format!("{target}:80")))
        }
        "tcp" => valid_agent_address(target),
        _ => false,
    }
}

impl ServiceConfig {
    pub fn covers(&self, node_id: i64) -> bool {
        self.server_ids.contains(&node_id) == (self.cover == "include")
    }

    fn validate(
        &self,
        connection: &Connection,
        nodes: &BTreeSet<i64>,
        access: &NodeAccess,
    ) -> Result<()> {
        let mut fields = BTreeMap::new();
        for (field, valid) in [
            ("name", !self.name.trim().is_empty()),
            (
                "type",
                matches!(self.kind.as_str(), "http" | "icmp" | "tcp"),
            ),
            ("target", valid_target(&self.kind, &self.target)),
            (
                "operator",
                matches!(self.operator.as_str(), "ct" | "cu" | "cm" | "other"),
            ),
            (
                "ip_family",
                matches!(self.ip_family.as_str(), "ipv4" | "ipv6"),
            ),
            ("interval_secs", self.interval_secs >= 1),
            (
                "probe_mode",
                self.kind == "tcp" || self.probe_mode.is_none(),
            ),
            (
                "packet_size",
                self.packet_size
                    .is_none_or(|size| (40..=1400).contains(&size)),
            ),
            (
                "cover",
                matches!(self.cover.as_str(), "include" | "exclude"),
            ),
            ("max_latency_ms", self.max_latency_ms >= 0),
            ("min_latency_ms", self.min_latency_ms >= 0),
        ] {
            if !valid {
                fields.insert(field.into(), "invalid".into());
            }
        }
        if !self.server_ids.iter().all(|id| nodes.contains(id)) {
            fields.insert("server_ids".into(), "invalid_reference".into());
        }
        if let Some(id) = self.notification_group_id {
            if !crate::notification::group_exists(connection, id)? {
                fields.insert("notification_group_id".into(), "invalid_reference".into());
            }
        }
        for (field, ids) in [
            ("failure_task_ids", &self.failure_task_ids),
            ("recover_task_ids", &self.recover_task_ids),
        ] {
            for id in ids {
                match crate::task::find_in_conn(connection, *id, access) {
                    Ok(_) => {}
                    Err(error)
                        if error.downcast_ref::<crate::task::TaskError>().is_some_and(
                            |error| matches!(error, crate::task::TaskError::NotFound),
                        ) =>
                    {
                        fields.insert(field.into(), "invalid_reference".into());
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        if !fields.is_empty() {
            return Err(ServiceError::Validation(fields).into());
        }
        Ok(())
    }
}

const SELECT_SERVICES: &str = "SELECT s.id, s.owner_id, s.created_at, s.updated_at,
    s.name, s.weight, s.type, s.target, s.interval_secs, s.probe_mode, s.packet_size,
    s.cover, s.server_ids, s.hidden_for_guest, s.notification_group_id, s.notify_failure,
    s.max_latency_ms, s.min_latency_ms, s.notify_latency, s.enable_trigger_tasks,
    s.failure_task_ids, s.recover_task_ids, c.not_after, c.issuer, c.sha256, s.operator, s.ip_family, s.use_default_interval,
    CASE WHEN s.use_default_interval THEN (SELECT json_extract(value, '$') FROM settings WHERE key = 'default_probe_interval_secs') ELSE s.interval_secs END
    FROM services s LEFT JOIN service_certificates c ON c.service_id = s.id";

fn read_service(row: &Row<'_>) -> Result<MonitoringService> {
    let target: String = row.get(7)?;
    let kind: String = row.get(6)?;
    let certificate = if kind == "http"
        && http_scheme(&target).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https"))
    {
        match row.get(22)? {
            Some(not_after) => Some(Certificate {
                not_after,
                issuer: row.get(23)?,
                sha256: row.get(24)?,
            }),
            None => None,
        }
    } else {
        None
    };
    let probe_mode: Option<String> = row.get(9)?;
    Ok(MonitoringService {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
        config: ServiceConfig {
            name: row.get(4)?,
            weight: row.get(5)?,
            kind,
            target,
            operator: row.get(25)?,
            ip_family: row.get(26)?,
            interval_secs: row.get(8)?,
            use_default_interval: row.get(27)?,
            probe_mode: probe_mode
                .map(|mode| serde_json::from_value(serde_json::Value::String(mode)))
                .transpose()?,
            packet_size: row.get(10)?,
            cover: row.get(11)?,
            server_ids: serde_json::from_str(row.get_ref(12)?.as_str()?)?,
            hidden_for_guest: row.get(13)?,
            notification_group_id: row.get(14)?,
            notify_failure: row.get(15)?,
            max_latency_ms: row.get(16)?,
            min_latency_ms: row.get(17)?,
            notify_latency: row.get(18)?,
            enable_trigger_tasks: row.get(19)?,
            failure_task_ids: serde_json::from_str(row.get_ref(20)?.as_str()?)?,
            recover_task_ids: serde_json::from_str(row.get_ref(21)?.as_str()?)?,
        },
        effective_packet_size: 0,
        effective_interval_secs: row.get(28)?,
        unsupported_server_ids: Vec::new(),
        certificate,
    })
}

fn owner_nodes(connection: &Connection, scope: Option<i64>) -> Result<BTreeSet<i64>> {
    let sql = match scope {
        Some(_) => "SELECT id FROM nodes WHERE owner_id = ?1",
        None => "SELECT id FROM nodes",
    };
    let mut query = connection.prepare(sql)?;
    let nodes = query
        .query_map(rusqlite::params_from_iter(scope), |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(nodes)
}

fn service_owner_scope(connection: &Connection, id: i64) -> Result<Option<i64>> {
    let admin: bool = connection.query_row(
        "SELECT role = 'admin' FROM users WHERE id = ?1",
        [id],
        |row| row.get(0),
    )?;
    Ok((!admin).then_some(id))
}

impl MonitoringService {
    fn derive(&mut self, default_size: i64, nodes: &BTreeSet<i64>, support: &BTreeMap<i64, bool>) {
        self.effective_packet_size = self.config.packet_size.unwrap_or(default_size);
        self.unsupported_server_ids = nodes
            .iter()
            .copied()
            .filter(|id| support.get(id) == Some(&false) && self.config.covers(*id))
            .collect();
    }
}

pub async fn list(
    database: &Database,
    scope: Option<i64>,
    support: BTreeMap<i64, bool>,
) -> Result<Vec<MonitoringService>> {
    database
        .read(move |connection| {
            let tx = connection.unchecked_transaction()?;
            let (default_size, _) = load_monitor_defaults(&tx)?;
            let filter = if scope.is_some() {
                "WHERE s.owner_id = ?1"
            } else {
                ""
            };
            let mut query = tx.prepare(&format!(
                "{SELECT_SERVICES} {filter} ORDER BY s.weight DESC, s.id"
            ))?;
            let mut rows = query.query(rusqlite::params_from_iter(scope))?;
            let mut services = Vec::new();
            let mut nodes_by_scope = BTreeMap::new();
            while let Some(row) = rows.next()? {
                let mut service = read_service(row)?;
                let scope = service_owner_scope(&tx, service.owner_id)?;
                let nodes = match nodes_by_scope.entry(scope) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(owner_nodes(&tx, scope)?)
                    }
                };
                service.derive(default_size, nodes, &support);
                services.push(service);
            }
            Ok(services)
        })
        .await
}

fn find(connection: &Connection, id: i64, scope: Option<i64>) -> Result<MonitoringService> {
    let mut query = connection.prepare(&format!(
        "{SELECT_SERVICES}
        WHERE s.id = ?1 AND (?2 IS NULL OR s.owner_id = ?2)"
    ))?;
    let mut rows = query.query(params![id, scope])?;
    let row = rows.next()?.ok_or(ServiceError::NotFound)?;
    read_service(row)
}

pub async fn is_accessible(
    database: &Database,
    id: i64,
    scope: Option<i64>,
    access: NodeAccess,
) -> Result<bool> {
    database
        .read(move |connection| {
            let config: Option<(String, String)> = connection
                .query_row(
                    "SELECT cover, server_ids FROM services WHERE id = ?1
                    AND (?2 IS NULL OR owner_id = ?2)",
                    params![id, scope],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            match config {
                Some((cover, ids)) => {
                    Ok(access.allows_cover(&cover, &serde_json::from_str::<Vec<i64>>(&ids)?))
                }
                None => Ok(false),
            }
        })
        .await
}

pub enum ServiceWrite {
    Create { owner_id: i64 },
    Replace { id: i64, scope: Option<i64> },
}

pub async fn save(
    database: &Database,
    events: &MonitoringEvents,
    write: ServiceWrite,
    config: ServiceConfig,
    now: i64,
) -> Result<MonitoringService> {
    save_with_completion(
        database,
        events,
        write,
        NodeAccess::All,
        config,
        now,
        BTreeMap::new(),
        || {},
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn save_with_completion(
    database: &Database,
    events: &MonitoringEvents,
    write: ServiceWrite,
    access: NodeAccess,
    mut config: ServiceConfig,
    now: i64,
    support: BTreeMap<i64, bool>,
    after_commit: impl FnOnce() + Send + 'static,
) -> Result<MonitoringService> {
    events.write(database, MonitoringEvent::Changed, move |tx| {
        let (id, owner_id, previous) = match write {
            ServiceWrite::Create { owner_id } => (None, owner_id, None),
            ServiceWrite::Replace { id, scope } => {
                let previous = find(tx, id, scope)?;
                if !access.allows_cover(&previous.config.cover, &previous.config.server_ids) {
                    return Err(ServiceError::NotFound.into());
                }
                (Some(id), previous.owner_id, Some(previous.config))
            }
        };
        if !access.allows_cover(&config.cover, &config.server_ids) {
            return Err(ServiceError::Forbidden.into());
        }
        let nodes = owner_nodes(tx, service_owner_scope(tx, owner_id)?)?;
        config.validate(tx, &nodes, &access)?;
        let (default_size, _) = load_monitor_defaults(tx)?;
        if config.kind == "tcp" && config.probe_mode.is_none() {
            config.probe_mode = Some(previous.as_ref().and_then(|config| config.probe_mode).unwrap_or(ProbeMode::Default));
        }
        let values = named_params! {
            ":id": id, ":owner": owner_id, ":name": config.name, ":weight": config.weight,
            ":type": config.kind, ":target": config.target, ":interval": config.interval_secs,
            ":operator": config.operator, ":ip_family": config.ip_family, ":use_default_interval": config.use_default_interval,
            ":mode": config.probe_mode.map(ProbeMode::as_str), ":size": config.packet_size,
            ":cover": config.cover, ":nodes": serde_json::to_string(&config.server_ids)?,
            ":hidden": config.hidden_for_guest, ":group": config.notification_group_id,
            ":failure": config.notify_failure, ":max": config.max_latency_ms,
            ":min": config.min_latency_ms, ":latency": config.notify_latency,
            ":trigger": config.enable_trigger_tasks, ":failure_tasks": serde_json::to_string(&config.failure_task_ids)?,
            ":recover_tasks": serde_json::to_string(&config.recover_task_ids)?, ":now": now,
        };
        let id = if let Some(id) = id {
            tx.execute(
                "UPDATE services SET owner_id = :owner, name = :name, weight = :weight,
                    type = :type, target = :target, operator = :operator, ip_family = :ip_family, interval_secs = :interval, use_default_interval = :use_default_interval, probe_mode = :mode,
                    packet_size = :size, cover = :cover, server_ids = :nodes,
                    hidden_for_guest = :hidden, notification_group_id = :group,
                    notify_failure = :failure, max_latency_ms = :max, min_latency_ms = :min,
                    notify_latency = :latency, enable_trigger_tasks = :trigger,
                    failure_task_ids = :failure_tasks, recover_task_ids = :recover_tasks,
                    updated_at = :now WHERE id = :id",
                values,
            )?;
            if previous.is_some_and(|old| old.kind != config.kind || old.target != config.target) {
                tx.execute("DELETE FROM service_certificates WHERE service_id = ?1", [id])?;
            }
            id
        } else {
            tx.execute(
                "INSERT INTO services (id, owner_id, name, weight, type, target, interval_secs,
                    probe_mode, packet_size, cover, server_ids, hidden_for_guest, notification_group_id,
                    notify_failure, max_latency_ms, min_latency_ms, notify_latency, enable_trigger_tasks,
                    failure_task_ids, recover_task_ids, created_at, updated_at, operator, ip_family, use_default_interval)
                 VALUES (:id, :owner, :name, :weight, :type, :target, :interval, :mode,
                    :size, :cover, :nodes, :hidden, :group, :failure, :max, :min, :latency,
                    :trigger, :failure_tasks, :recover_tasks, :now, :now, :operator, :ip_family, :use_default_interval)",
                values,
            )?;
            tx.last_insert_rowid()
        };
        let mut service = find(tx, id, None)?;
        service.derive(default_size, &nodes, &support);
        Ok(service)
    }, after_commit)
    .await
}

pub async fn delete(
    database: &Database,
    events: &MonitoringEvents,
    scope: Option<i64>,
    ids: Vec<i64>,
) -> Result<()> {
    delete_with_completion(database, events, scope, NodeAccess::All, ids, || {}).await
}

pub async fn delete_with_completion(
    database: &Database,
    events: &MonitoringEvents,
    scope: Option<i64>,
    access: NodeAccess,
    ids: Vec<i64>,
    after_commit: impl FnOnce() + Send + 'static,
) -> Result<()> {
    events
        .write(
            database,
            MonitoringEvent::Deleted(ids.clone()),
            move |tx| {
                let mut delete = tx.prepare(
                    "DELETE FROM services WHERE id = ?1
                AND (?2 IS NULL OR owner_id = ?2)",
                )?;
                for id in ids {
                    let service = find(tx, id, scope)?;
                    if !access.allows_cover(&service.config.cover, &service.config.server_ids) {
                        return Err(ServiceError::NotFound.into());
                    }
                    if delete.execute(params![id, scope])? == 0 {
                        return Err(ServiceError::NotFound.into());
                    }
                }
                Ok(())
            },
            after_commit,
        )
        .await
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledProbe {
    pub service_id: i64,
    pub kind: String,
    pub target: String,
    pub interval_secs: i64,
    pub large_packet: bool,
    pub packet_size: Option<i64>,
}

// 节点按主键选取，服务按所属用户及覆盖范围筛选。查询和写入共用覆盖条件。
pub(crate) const PROBE_COVERAGE: &str =
    "s.owner_id IN (SELECT id FROM users WHERE id = n.owner_id OR role = 'admin')
    AND (s.cover = 'include') = EXISTS (
        SELECT 1 FROM json_each(s.server_ids) WHERE value = n.id
    )";

/// 返回节点适用的配置。调度器在实际下发前判断在线与协议状态。
pub async fn probes_for_node(
    database: &Database,
    node_id: i64,
    supports_large_packet: Option<bool>,
) -> Result<Vec<ScheduledProbe>> {
    database
        .read(move |connection| {
            let tx = connection.unchecked_transaction()?;
            let (size, default_mode) = load_monitor_defaults(&tx)?;
            let mut query = tx.prepare(&format!(
                "SELECT s.id, s.type, s.target,
                    CASE WHEN s.use_default_interval THEN (SELECT json_extract(value, '$') FROM settings WHERE key = 'default_probe_interval_secs') ELSE s.interval_secs END,
                    s.probe_mode, s.packet_size
                 FROM nodes n CROSS JOIN services s
                 WHERE n.id = ?1 AND {PROBE_COVERAGE}
                 ORDER BY s.id",
            ))?;
            let probes = query
                .query_map([node_id], |row| {
                    let mode: Option<String> = row.get(4)?;
                    let large_packet = supports_large_packet != Some(false) && match mode.as_deref() {
                        Some("default") => default_mode == ProbeMode::Large,
                        Some("large") => true,
                        _ => false,
                    };
                    let size_override: Option<i64> = row.get(5)?;
                    Ok(ScheduledProbe {
                        service_id: row.get(0)?,
                        kind: row.get(1)?,
                        target: row.get(2)?,
                        interval_secs: row.get(3)?,
                        large_packet,
                        packet_size: large_packet.then_some(size_override.unwrap_or(size)),
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(probes)
        })
        .await
}

pub struct ProbeWrite {
    pub node_id: i64,
    pub service_id: i64,
    pub kind: String,
    pub target: String,
    pub received_at: i64,
    pub latency_ms: Option<f64>,
    pub packet_loss: Option<f64>,
    pub certificate: Option<Certificate>,
}

pub async fn write_probe_result(
    database: &Database,
    result: ProbeWrite,
) -> Result<Option<ServiceConfig>> {
    database
        .write(move |tx| {
            // 记录无外键。检查和写入共用同一个写事务，防止与删除或改配置交错。
            let accepted: bool = tx.query_row(
                &format!(
                    "SELECT EXISTS (
                        SELECT 1 FROM services s JOIN nodes n ON n.id = ?1
                        WHERE s.id = ?2 AND s.type = ?3 AND s.target = ?4 AND {PROBE_COVERAGE}
                     )"
                ),
                params![result.node_id, result.service_id, result.kind, result.target],
                |row| row.get(0),
            )?;
            if !accepted {
                return Ok(None);
            }
            if let Some(latency) = result.latency_ms {
                tx.execute(
                    "INSERT INTO probe_records (node_id, ts, service_id, latency_ms, packet_loss)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![result.node_id, result.received_at, result.service_id, latency, result.packet_loss],
                )?;
            }
            if let Some(cert) = result.certificate {
                tx.execute(
                    "INSERT INTO service_certificates (service_id, not_after, issuer, sha256, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(service_id) DO UPDATE SET not_after = excluded.not_after,
                         issuer = excluded.issuer, sha256 = excluded.sha256, updated_at = excluded.updated_at
                     WHERE excluded.updated_at >= service_certificates.updated_at",
                    params![result.service_id, cert.not_after, cert.issuer, cert.sha256, result.received_at],
                )?;
            }
            Ok(Some(find(tx, result.service_id, None)?.config))
        })
        .await
}

#[cfg(test)]
mod p5_notify_tests;
