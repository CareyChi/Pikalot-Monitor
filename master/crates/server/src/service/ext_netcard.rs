use super::{extensions, theme};
use axum::Router;
use pikalot_core::{
    monitoring::{MonitoringEvent, MonitoringEvents},
    storage::{Database, Result as StorageResult, Transaction},
};
use pikalot_ext_api::{
    MonitoringReader, MonitoringSample, MonitoringServiceDeleted, MonitoringTarget, Node,
};
use pikalot_ext_netcard::{aggregate, normalize_groups, operator_key, Group, Settings, Summary};
use rusqlite::{params, Connection, Result};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio::{
    sync::{broadcast, watch, Notify},
    task::JoinHandle,
    time::{self, Instant},
};
use tokio_util::sync::CancellationToken;

mod api;

pub(super) fn mount(router: Router) -> Router {
    api::mount(router)
}

pub(super) fn clean_orphans(tx: &Transaction<'_>) -> Result<()> {
    let mut query = tx.prepare(
        "WITH referenced(id) AS (
             SELECT reference_service_id FROM ext_netcard_settings
             WHERE reference_service_id IS NOT NULL
             UNION
             SELECT s.value FROM ext_netcard_settings, json_each(groups) g,
                  json_each(g.value, '$.service_ids') s
         )
         SELECT id FROM referenced WHERE id NOT IN (SELECT id FROM services)",
    )?;
    let ids = query
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<_>>>()?;
    for id in ids {
        pikalot_ext_netcard::delete_service(tx, MonitoringServiceDeleted(id))?;
    }
    Ok(())
}

const HISTORY: &str = "SELECT ts, service_id, latency_ms, packet_loss FROM probe_records
    WHERE node_id = ?1 AND ts >= ?2 AND ts < ?3 ORDER BY ts, service_id";

struct Reader<'a>(&'a Connection, bool);

impl MonitoringReader for Reader<'_> {
    type Error = rusqlite::Error;

    fn nodes(&self) -> Result<Vec<Node>> {
        let mut query = self.0.prepare("SELECT id FROM nodes")?;
        let rows = query.query_map([], |row| Ok(Node { id: row.get(0)? }))?;
        rows.collect()
    }

    fn targets(&self) -> Result<Vec<MonitoringTarget>> {
        let mut query = self.0.prepare("SELECT id, name FROM services")?;
        let rows = query.query_map([], |row| {
            Ok(MonitoringTarget {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        rows.collect()
    }

    fn operator_targets(&self, node_id: i64) -> Result<BTreeMap<String, Vec<i64>>> {
        let mut query = self.0.prepare("SELECT s.operator, s.id FROM nodes n CROSS JOIN services s
            WHERE n.id = ?1 AND s.ip_family = 'ipv4' AND (?2 OR s.hidden_for_guest = 0)
              AND s.owner_id IN (SELECT id FROM users WHERE id = n.owner_id OR role = 'admin')
              AND (s.cover = 'include') = EXISTS (SELECT 1 FROM json_each(s.server_ids) WHERE value = n.id)
            ORDER BY s.id")?;
        let mut rows = query.query(params![node_id, self.1])?;
        let mut groups = BTreeMap::<String, Vec<i64>>::new();
        while let Some(row) = rows.next()? {
            groups.entry(row.get(0)?).or_default().push(row.get(1)?);
        }
        Ok(groups)
    }

    fn history(&self, node_id: i64, from_ms: i64, to_ms: i64) -> Result<Vec<MonitoringSample>> {
        let mut query = self.0.prepare_cached(HISTORY)?;
        let rows = query.query_map(params![node_id, from_ms, to_ms], |row| {
            Ok(MonitoringSample {
                ts: row.get(0)?,
                service_id: row.get(1)?,
                latency_ms: row.get(2)?,
                packet_loss: row.get(3)?,
            })
        })?;
        rows.collect()
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct StoredGroup {
    key: String,
    name: String,
    service_ids: Vec<i64>,
}

fn load_settings(conn: &Connection) -> StorageResult<Settings> {
    load_settings_with_legacy(conn, false)
}

fn load_settings_with_legacy(conn: &Connection, include_legacy: bool) -> StorageResult<Settings> {
    let (groups, window_start, window_hours, reference_service_id, auto_by_operator) = conn
        .query_row(
            "SELECT groups, window_start, window_hours, reference_service_id, auto_by_operator
         FROM ext_netcard_settings WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )?;
    let groups: Vec<Group> = serde_json::from_str::<Vec<StoredGroup>>(&groups)?
        .into_iter()
        .map(
            |StoredGroup {
                 key,
                 name,
                 service_ids,
             }| Group {
                key,
                name,
                service_ids,
            },
        )
        .collect();
    let mut normalized = normalize_groups(groups.clone());
    if include_legacy {
        normalized.extend(groups.into_iter().filter(|group| {
            operator_key(&group.key).is_none() && operator_key(&group.name).is_none()
        }));
    }
    let settings = Settings {
        auto_by_operator,
        groups: normalized,
        window_start,
        window_hours,
        reference_service_id,
    };
    validate_window(&settings)?;
    Ok(settings)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsError {
    DuplicateGroupKey(usize),
    UnknownGroupKey(usize),
    UnknownGroupService(usize, usize),
    UnknownReferenceService,
    InvalidWindowStart,
    InvalidWindowHours,
}

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::DuplicateGroupKey(_) => "分组键重复",
            Self::UnknownGroupKey(_) => "运营商分组键非法",
            Self::UnknownGroupService(..) | Self::UnknownReferenceService => "引用的监测服务不存在",
            Self::InvalidWindowStart => "时间窗起点非法",
            Self::InvalidWindowHours => "时间窗时长非法",
        })
    }
}

impl std::error::Error for SettingsError {}

fn save_settings(conn: &Connection, settings: &Settings) -> StorageResult<()> {
    validate_window(settings)?;
    let mut keys = HashSet::new();
    for (index, group) in settings.groups.iter().enumerate() {
        if !keys.insert(&group.key) {
            return Err(SettingsError::DuplicateGroupKey(index).into());
        }
        if operator_key(&group.key).is_none() {
            return Err(SettingsError::UnknownGroupKey(index).into());
        }
    }
    let targets: HashSet<_> = Reader(conn, true)
        .targets()?
        .into_iter()
        .map(|target| target.id)
        .collect();
    for (group_index, group) in settings.groups.iter().enumerate() {
        for (service_index, id) in group.service_ids.iter().enumerate() {
            if !targets.contains(id) {
                return Err(SettingsError::UnknownGroupService(group_index, service_index).into());
            }
        }
    }
    if settings
        .reference_service_id
        .is_some_and(|id| !targets.contains(&id))
    {
        return Err(SettingsError::UnknownReferenceService.into());
    }
    let normalized_groups = normalize_groups(settings.groups.clone());
    let groups: Vec<_> = normalized_groups.iter().map(|group| {
        serde_json::json!({"key": group.key, "name": group.name, "service_ids": group.service_ids})
    }).collect();
    conn.execute(
        "UPDATE ext_netcard_settings SET groups = ?1, window_start = ?2,
         window_hours = ?3, reference_service_id = ?4, auto_by_operator = ?5 WHERE id = 1",
        params![
            serde_json::to_string(&groups)?,
            settings.window_start,
            settings.window_hours,
            settings.reference_service_id,
            settings.auto_by_operator
        ],
    )?;
    Ok(())
}

#[derive(Clone)]
pub(super) struct NetcardService {
    database: Arc<Database>,
    cache: Arc<RwLock<Option<Summaries>>>,
    public_cache: Arc<Mutex<Option<api::PublicCache>>>,
    refresh: Arc<Notify>,
}

impl NetcardService {
    pub(super) async fn settings(&self) -> StorageResult<Settings> {
        self.database
            .read(|conn| load_settings_with_legacy(conn, true))
            .await
    }

    pub(super) async fn save_settings(&self, settings: Settings) -> StorageResult<()> {
        let service = self.clone();
        self.database
            .write_with_completion(move |tx| {
                (save_settings(tx, &settings), move |committed| {
                    if committed {
                        service.request_refresh();
                    }
                })
            })
            .await
    }

    pub(super) fn request_refresh(&self) {
        self.refresh.notify_one();
    }

    fn latest(&self, public: bool) -> Option<Arc<Summary>> {
        self.cache.read().unwrap().as_ref().map(|summaries| {
            if public {
                summaries.public.clone()
            } else {
                summaries.authenticated.clone()
            }
        })
    }
}

impl NetcardService {
    pub(super) fn start(
        database: Arc<Database>,
        events: &MonitoringEvents,
        open: watch::Receiver<bool>,
        stop: CancellationToken,
    ) -> (Self, JoinHandle<()>) {
        let service = Self {
            database,
            cache: Arc::default(),
            public_cache: Arc::default(),
            refresh: Arc::default(),
        };
        let events = events.subscribe();
        let worker = tokio::spawn(service.clone().run(events, open, stop));
        (service, worker)
    }

    async fn run(
        self,
        mut events: broadcast::Receiver<MonitoringEvent>,
        mut open: watch::Receiver<bool>,
        stop: CancellationToken,
    ) {
        let mut next = Instant::now();
        loop {
            if !*open.borrow() {
                *self.cache.write().unwrap() = None;
                *self.public_cache.lock().unwrap() = None;
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    changed = open.changed() => {
                        if changed.is_err() { break; }
                        events = events.resubscribe();
                        next = Instant::now();
                    }
                }
                continue;
            }
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                changed = open.changed() => {
                    if changed.is_err() { break; }
                    next = Instant::now();
                    continue;
                }
                () = self.refresh.notified() => {},
                event = events.recv() => match event {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {},
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                () = time::sleep_until(next) => {},
            }
            let started = Instant::now();
            let result = self
                .database
                .read(move |conn| {
                    let tx = conn.unchecked_transaction()?;
                    if !is_open(&tx)? {
                        return Ok(None);
                    }
                    let settings = load_settings(&tx)?;
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    Ok(Some(compute_summaries(&tx, settings, now_ms)?))
                })
                .await;
            match result {
                Ok(summaries) => {
                    *self.cache.write().unwrap() = summaries;
                }
                Err(error) => {
                    tracing::error!(%error, "卡片网络信息刷新失败");
                }
            }
            next = started + Duration::from_secs(120);
        }
    }
}

struct Summaries {
    public: Arc<Summary>,
    authenticated: Arc<Summary>,
}

fn compute_summaries(conn: &Connection, settings: Settings, now_ms: i64) -> Result<Summaries> {
    let reader = Reader(conn, true);
    let authenticated = Arc::new(aggregate(&reader, &settings, now_ms)?);
    let mut query = conn.prepare("SELECT id FROM services WHERE hidden_for_guest = 1")?;
    let hidden = query
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<Result<HashSet<_>>>()?;
    let mut public_settings = settings.clone();
    for group in &mut public_settings.groups {
        group.service_ids.retain(|id| !hidden.contains(id));
    }
    if public_settings
        .reference_service_id
        .is_some_and(|id| hidden.contains(&id))
    {
        public_settings.reference_service_id = None;
    }
    let public = if hidden.is_empty() || (!settings.auto_by_operator && public_settings == settings)
    {
        authenticated.clone()
    } else {
        Arc::new(aggregate(&Reader(conn, false), &public_settings, now_ms)?)
    };
    Ok(Summaries {
        public,
        authenticated,
    })
}

fn validate_window(settings: &Settings) -> StorageResult<()> {
    if !(1..=24).contains(&settings.window_hours) {
        return Err(SettingsError::InvalidWindowHours.into());
    }
    if !settings.valid_window() {
        return Err(SettingsError::InvalidWindowStart.into());
    }
    Ok(())
}

fn is_open(conn: &Connection) -> StorageResult<bool> {
    let manifest = theme::active_manifest(conn)?;
    Ok(extensions::open_modules(conn, manifest.as_ref())?
        .iter()
        .any(|name| name == "netcard"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_searches_primary_key_and_uses_half_open_bounds() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!(
            "../../../core/migrations/V0002__p2_monitor.sql"
        ))
        .unwrap();
        conn.execute_batch(include_str!(
            "../../../core/migrations/V0006__monitor_service_classification.sql"
        ))
        .unwrap();
        conn.execute_batch(
            "INSERT INTO probe_records (node_id, ts, service_id, latency_ms) VALUES
            (1, 99, 1, 5), (1, 100, 1, 7), (1, 199, 2, 0), (1, 200, 1, 8), (2, 150, 1, 9)",
        )
        .unwrap();
        let plan = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {HISTORY}"))
            .unwrap()
            .query_map([1_i64, 100, 200], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>>>()
            .unwrap()
            .join(" ");
        assert!(!plan.contains("SCAN"), "{plan}");
        assert!(
            plan.contains("USING PRIMARY KEY (node_id=? AND ts>? AND ts<?)"),
            "{plan}"
        );
        let rows = Reader(&conn, true).history(1, 100, 200).unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| (row.ts, row.service_id, row.latency_ms))
                .collect::<Vec<_>>(),
            [(100, 1, Some(7.0)), (199, 2, Some(0.0))]
        );
    }

    #[test]
    fn settings_round_trip_and_reject_invalid_updates() {
        let mut conn = Connection::open_in_memory().unwrap();
        pikalot_ext_netcard::runner().run(&mut conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE services (id INTEGER PRIMARY KEY, name TEXT);
            INSERT INTO services VALUES (1, 'example.com')",
        )
        .unwrap();
        let mut settings = load_settings(&conn).unwrap();
        assert_eq!(settings.window_start, "14:00");
        assert_eq!(settings.window_hours, 12);
        assert_eq!(
            settings
                .groups
                .iter()
                .map(|group| group.key.as_str())
                .collect::<Vec<_>>(),
            ["ct", "cu", "cm"]
        );
        settings.groups[0].service_ids.push(1);
        settings.window_start = "23:59".into();
        settings.window_hours = 24;
        settings.reference_service_id = Some(1);
        save_settings(&conn, &settings).unwrap();
        assert_eq!(load_settings(&conn).unwrap(), settings);
        let mut invalid = settings.clone();
        invalid.groups.push(invalid.groups[0].clone());
        assert_eq!(
            save_settings(&conn, &invalid)
                .unwrap_err()
                .downcast_ref::<SettingsError>(),
            Some(&SettingsError::DuplicateGroupKey(3))
        );
        invalid = settings.clone();
        invalid.reference_service_id = Some(2);
        assert_eq!(
            save_settings(&conn, &invalid)
                .unwrap_err()
                .downcast_ref::<SettingsError>(),
            Some(&SettingsError::UnknownReferenceService)
        );
        invalid = settings.clone();
        invalid.window_start = "24:00".into();
        assert_eq!(
            save_settings(&conn, &invalid)
                .unwrap_err()
                .downcast_ref::<SettingsError>(),
            Some(&SettingsError::InvalidWindowStart)
        );
        assert_eq!(load_settings(&conn).unwrap(), settings);
    }
}
