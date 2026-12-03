use crate::{
    monitoring::PROBE_COVERAGE,
    node::StoredHostInfo,
    storage::{Database, Result},
};
use rusqlite::{params, Row};
use serde::Deserialize;
use std::collections::{hash_map::Entry, HashMap, HashSet};

/// 公开站点设置（仅含 API02 允许公开的字段）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicSiteSettings {
    pub site_name: String,
    pub language: String,
    pub custom_code: String,
    pub hide_footer: bool,
    pub theme_fallback_enabled: bool,
}

/// 公开节点硬件与系统字段（不含 `platform_version`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PublicHostFields {
    pub platform: Option<String>,
    pub arch: Option<String>,
    pub cpu_model: Option<String>,
    pub cpu_cores: Option<u32>,
    pub mem_total: Option<u64>,
    pub swap_total: Option<u64>,
    pub disk_total: Option<u64>,
    pub virtualization: Option<String>,
    pub boot_time: Option<u64>,
}

/// 游客可见节点的公开静态资料（独立类型，不含任何私有或认证字段）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicNodeRecord {
    pub id: i64,
    pub name: String,
    pub weight: i64,
    pub region: Option<String>,
    pub host: PublicHostFields,
    pub public_note: String,
}

/// 公开快照数据源。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicSnapshotSource {
    pub site: PublicSiteSettings,
    pub nodes: Vec<PublicNodeRecord>,
}

/// 认证站点设置（含 `dashboard_custom_code`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthSiteSettings {
    pub site_name: String,
    pub language: String,
    pub custom_code: String,
    pub hide_footer: bool,
    pub dashboard_custom_code: String,
    pub theme_fallback_enabled: bool,
}

/// 认证节点硬件与系统字段（含 `platform_version`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthHostFields {
    pub platform: Option<String>,
    pub platform_version: Option<String>,
    pub arch: Option<String>,
    pub cpu_model: Option<String>,
    pub cpu_cores: Option<u32>,
    pub mem_total: Option<u64>,
    pub swap_total: Option<u64>,
    pub disk_total: Option<u64>,
    pub virtualization: Option<String>,
    pub boot_time: Option<u64>,
}

/// 认证接口节点静态资料（含 `agent_version` 与 `platform_version`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthNodeRecord {
    pub id: i64,
    pub name: String,
    pub weight: i64,
    pub region: Option<String>,
    pub host: AuthHostFields,
    pub public_note: String,
    pub agent_version: Option<String>,
}

/// 认证快照数据源。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthSnapshotSource {
    pub site: AuthSiteSettings,
    pub nodes: Vec<AuthNodeRecord>,
}

#[derive(Deserialize)]
struct RawPublicHostInfo {
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    arch: Option<String>,
    #[serde(default)]
    cpu_model: Option<String>,
    #[serde(default)]
    cpu_cores: Option<u32>,
    #[serde(default)]
    mem_total: Option<u64>,
    #[serde(default)]
    swap_total: Option<u64>,
    #[serde(default)]
    disk_total: Option<u64>,
    #[serde(default)]
    virtualization: Option<String>,
    #[serde(default)]
    boot_time: Option<u64>,
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|s| !s.is_empty())
}

fn parse_public_host_fields(raw: Option<String>) -> rusqlite::Result<PublicHostFields> {
    let Some(text) = raw else {
        return Ok(PublicHostFields::default());
    };
    let parsed: RawPublicHostInfo = serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(PublicHostFields {
        platform: non_empty(parsed.platform),
        arch: non_empty(parsed.arch),
        cpu_model: non_empty(parsed.cpu_model),
        cpu_cores: parsed.cpu_cores,
        mem_total: parsed.mem_total,
        swap_total: parsed.swap_total,
        disk_total: parsed.disk_total,
        virtualization: non_empty(parsed.virtualization),
        boot_time: parsed.boot_time,
    })
}

fn parse_auth_host_fields(raw: Option<String>) -> rusqlite::Result<AuthHostFields> {
    let Some(text) = raw else {
        return Ok(AuthHostFields::default());
    };
    let parsed: StoredHostInfo = serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(AuthHostFields {
        platform: non_empty(Some(parsed.platform)),
        platform_version: non_empty(Some(parsed.platform_version)),
        arch: non_empty(Some(parsed.arch)),
        cpu_model: non_empty(Some(parsed.cpu_model)),
        cpu_cores: Some(parsed.cpu_cores),
        mem_total: Some(parsed.mem_total),
        swap_total: Some(parsed.swap_total),
        disk_total: Some(parsed.disk_total),
        virtualization: non_empty(parsed.virtualization),
        boot_time: Some(parsed.boot_time),
    })
}

fn read_setting_string(connection: &rusqlite::Connection, key: &str) -> Result<String> {
    let raw: String =
        connection.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })?;
    Ok(serde_json::from_str(&raw)?)
}

fn read_setting_bool(connection: &rusqlite::Connection, key: &str) -> Result<bool> {
    let raw: String =
        connection.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })?;
    Ok(serde_json::from_str(&raw)?)
}

fn read_public_node_row(row: &Row<'_>) -> rusqlite::Result<PublicNodeRecord> {
    let region_manual: Option<String> = row.get(3)?;
    let region_detected: Option<String> = row.get(4)?;
    let host_info_raw: Option<String> = row.get(5)?;
    Ok(PublicNodeRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        weight: row.get(2)?,
        region: non_empty(region_manual).or_else(|| non_empty(region_detected)),
        host: parse_public_host_fields(host_info_raw)?,
        public_note: row.get(6)?,
    })
}

fn read_auth_node_row(row: &Row<'_>) -> rusqlite::Result<AuthNodeRecord> {
    let region_manual: Option<String> = row.get(3)?;
    let region_detected: Option<String> = row.get(4)?;
    let host_info_raw: Option<String> = row.get(5)?;
    Ok(AuthNodeRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        weight: row.get(2)?,
        region: non_empty(region_manual).or_else(|| non_empty(region_detected)),
        host: parse_auth_host_fields(host_info_raw)?,
        public_note: row.get(6)?,
        agent_version: non_empty(row.get(7)?),
    })
}

/// 读取公开快照所需的站点设置与游客可见节点公开字段。
///
/// 仅查询 `hidden_for_guest = 0` 的节点及其公开列，不读取任何私有列。
pub async fn load_public_snapshot_source(database: &Database) -> Result<PublicSnapshotSource> {
    database
        .read(|connection| {
            let site = PublicSiteSettings {
                site_name: read_setting_string(connection, "site_name")?,
                language: read_setting_string(connection, "language")?,
                custom_code: read_setting_string(connection, "custom_code")?,
                hide_footer: read_setting_bool(connection, "hide_footer")?,
                theme_fallback_enabled: read_setting_bool(connection, "theme_fallback_enabled")?,
            };
            let mut stmt = connection.prepare(
                "SELECT n.id, n.name, n.weight, n.region_manual, g.region, n.host_info, n.public_note
                 FROM nodes n
                 LEFT JOIN node_geo g ON g.node_id = n.id
                 WHERE n.hidden_for_guest = 0
                 ORDER BY n.weight DESC, n.id ASC",
            )?;
            let nodes = stmt
                .query_map([], read_public_node_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(PublicSnapshotSource { site, nodes })
        })
        .await
}

/// 检查指定节点是否存在且对游客可见（按主键查询）。
pub async fn is_public_node(database: &Database, node_id: i64) -> Result<bool> {
    database
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1 AND hidden_for_guest = 0)",
                [node_id],
                |row| row.get(0),
            )?)
        })
        .await
}

/// 读取认证接口所需的站点设置与全部节点资料。
pub async fn load_auth_snapshot_source(database: &Database) -> Result<AuthSnapshotSource> {
    database
        .read(move |connection| {
            let site = AuthSiteSettings {
                site_name: read_setting_string(connection, "site_name")?,
                language: read_setting_string(connection, "language")?,
                custom_code: read_setting_string(connection, "custom_code")?,
                hide_footer: read_setting_bool(connection, "hide_footer")?,
                dashboard_custom_code: read_setting_string(connection, "dashboard_custom_code")?,
                theme_fallback_enabled: read_setting_bool(connection, "theme_fallback_enabled")?,
            };
            let mut stmt = connection.prepare(
                "SELECT n.id, n.name, n.weight, n.region_manual, g.region, n.host_info, n.public_note, n.agent_version
                 FROM nodes n
                 LEFT JOIN node_geo g ON g.node_id = n.id
                 ORDER BY n.weight DESC, n.id ASC",
            )?;
            let nodes = stmt
                .query_map([], read_auth_node_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(AuthSnapshotSource { site, nodes })
        })
        .await
}

/// 按主键检查认证接口请求的节点是否存在。
pub async fn auth_node_exists(database: &Database, node_id: i64) -> Result<bool> {
    database
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)",
                [node_id],
                |row| row.get(0),
            )?)
        })
        .await
}

// 固定连接顺序，先按节点与时间读取主键范围，再查当前服务。
const PROBE_HISTORY: &str =
    "SELECT p.service_id, p.ts, p.latency_ms, s.name, s.weight, p.packet_loss
    FROM probe_records p CROSS JOIN services s ON s.id = p.service_id
    WHERE p.node_id = ?1 AND p.ts >= ?2 AND p.ts < ?3
      AND (?4 OR s.hidden_for_guest = 0)
    ORDER BY p.ts, p.service_id";

pub struct ProbeHistorySeries {
    pub service_id: i64,
    pub name: String,
    pub timestamps: Vec<i64>,
    pub delays: Vec<f64>,
    pub losses: Vec<Option<f64>>,
}

fn finish_probe_bucket(series: &mut ProbeHistorySeries, count: u64, successes: f64) {
    if let Some(delay) = series.delays.last_mut() {
        if successes > 0.0 {
            *delay /= successes;
        }
        if let Some(loss) = series.losses.last_mut().unwrap() {
            *loss /= count as f64;
        }
    }
}

/// 对 UTC 毫秒区间 [start_ms, end_ms) 内的记录分段取均值，按服务权重降序、ID 升序。
pub async fn load_probe_history(
    database: &Database,
    node_id: i64,
    start_ms: i64,
    end_ms: i64,
    bucket_ms: i64,
    include_hidden_services: bool,
) -> Result<Vec<ProbeHistorySeries>> {
    database
        .read(move |connection| {
            let tx = connection.unchecked_transaction()?;
            let mut coverage = tx.prepare(&format!(
                "SELECT s.id FROM nodes n CROSS JOIN services s
                 WHERE n.id = ?1 AND {PROBE_COVERAGE} AND (?2 OR s.hidden_for_guest = 0)"
            ))?;
            let covered: HashSet<i64> = coverage
                .query_map(params![node_id, include_hidden_services], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let mut statement = tx.prepare(PROBE_HISTORY)?;
            let mut rows =
                statement.query(params![node_id, start_ms, end_ms, include_hidden_services])?;
            let mut by_service = HashMap::new();
            while let Some(row) = rows.next()? {
                let service_id = row.get(0)?;
                if !covered.contains(&service_id) {
                    continue;
                }
                let (_, series, count, successes) = match by_service.entry(service_id) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert((
                        row.get::<_, i64>(4)?,
                        ProbeHistorySeries {
                            service_id,
                            name: row.get(3)?,
                            timestamps: Vec::new(),
                            delays: Vec::new(),
                            losses: Vec::new(),
                        },
                        0_u64,
                        0.0_f64,
                    )),
                };
                let ts: i64 = row.get(1)?;
                let bucket = ts.div_euclid(bucket_ms) * bucket_ms;
                let delay: f64 = row.get(2)?;
                let loss: Option<f64> = row.get(5)?;
                let weight = loss.map_or(1.0, |loss| 1.0 - loss / 100.0);
                if series.timestamps.last() == Some(&bucket) {
                    *series.delays.last_mut().unwrap() += delay * weight;
                    let total = series.losses.last_mut().unwrap();
                    *total = total.zip(loss).map(|(a, b)| a + b);
                    *count += 1;
                    *successes += weight;
                } else {
                    finish_probe_bucket(series, *count, *successes);
                    series.timestamps.push(bucket);
                    series.delays.push(delay * weight);
                    series.losses.push(loss);
                    *count = 1;
                    *successes = weight;
                }
            }
            let mut ordered: Vec<_> = by_service.into_values().collect();
            ordered.sort_unstable_by(|(a_weight, a, _, _), (b_weight, b, _, _)| {
                b_weight.cmp(a_weight).then(a.service_id.cmp(&b.service_id))
            });
            Ok(ordered
                .into_iter()
                .map(|(_, mut series, count, successes)| {
                    finish_probe_bucket(&mut series, count, successes);
                    series.timestamps.shrink_to_fit();
                    series.delays.shrink_to_fit();
                    series
                })
                .collect())
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{initialize, migrations, InitOptions, MAIN_DB_FILENAME};

    #[tokio::test]
    async fn probe_history_uses_node_and_time_bounds_on_primary_key() {
        let (_dir, db) = setup_db().await;
        db.read(|connection| {
            let mut statement =
                connection.prepare(&format!("EXPLAIN QUERY PLAN {PROBE_HISTORY}"))?;
            for include_hidden in [false, true] {
                let plan: Vec<String> = statement
                    .query_map(params![1, 0, 1000, include_hidden], |row| row.get(3))?
                    .collect::<rusqlite::Result<_>>()?;
                assert!(
                    plan.iter().any(|step| step
                        .contains("SEARCH p USING PRIMARY KEY (node_id=? AND ts>? AND ts<?)")),
                    "{plan:?}"
                );
                assert!(
                    plan.iter()
                        .any(|step| step.contains("SEARCH s USING INTEGER PRIMARY KEY")),
                    "{plan:?}"
                );
                assert!(
                    !plan
                        .iter()
                        .any(|step| step.contains("SCAN") || step.contains("TEMP B-TREE")),
                    "{plan:?}"
                );
            }
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn probe_history_averages_visible_services_without_changing_records() {
        let (_dir, db) = setup_db().await;
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO services (id, owner_id, name, target, created_at, updated_at)
                 VALUES (1, 1, '甲', 'https://example.com', 0, 0),
                        (2, 1, '乙', 'https://example.com', 0, 0);
                 INSERT INTO probe_records (node_id, ts, service_id, latency_ms) VALUES
                    (1, -3, 1, 100), (1, -2, 1, 0), (1, -1, 1, 1.009),
                    (1, -1, 2, 7), (1, 0, 1, 15), (1, 60000, 1, 25), (1, 60001, 1, 100);",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        type ProbeRecord = (i64, i64, i64, f64);
        async fn records(db: &Database) -> Vec<ProbeRecord> {
            db.read(|connection| {
                let mut statement = connection.prepare(
                    "SELECT node_id, ts, service_id, latency_ms
                     FROM probe_records WHERE node_id = 1 ORDER BY ts, service_id",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .await
            .unwrap()
        }

        let before = records(&db).await;
        let result = load_probe_history(&db, 1, -2, 60_001, 30_000, false)
            .await
            .unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].service_id, 1);
        assert_eq!(result[0].timestamps, [-30_000, 0, 60_000]);
        assert_eq!(result[0].delays, [0.5045, 15.0, 25.0]);
        assert_eq!(result[1].service_id, 2);
        assert_eq!(result[1].timestamps, [-30_000]);
        assert_eq!(result[1].delays, [7.0]);
        assert_eq!(records(&db).await, before);
    }

    #[tokio::test]
    async fn probe_history_respects_current_coverage_without_deleting_samples() {
        let (_dir, db) = setup_db().await;
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO services (id, owner_id, name, target, cover, server_ids, hidden_for_guest, created_at, updated_at)
                 VALUES (1, 1, 'included', 'example.com', 'include', '[1]', 0, 0, 0),
                        (2, 1, 'excluded', 'example.com', 'exclude', '[1]', 0, 0, 0),
                        (3, 1, 'not included', 'example.com', 'include', '[2]', 0, 0, 0),
                        (4, 1, 'all', 'example.com', 'exclude', '[]', 0, 0, 0),
                        (5, 1, 'hidden', 'example.com', 'include', '[1]', 1, 0, 0),
                        (6, 2, 'other owner', 'example.com', 'exclude', '[]', 0, 0, 0);
                 INSERT INTO probe_records (node_id, ts, service_id, latency_ms)
                 VALUES (1, 1, 1, 10), (1, 1, 2, 20), (1, 1, 3, 30),
                        (1, 1, 4, 40), (1, 1, 5, 50), (1, 1, 6, 60);",
            )?;
            Ok(())
        }).await.unwrap();
        for bucket in [30_000, 1_800_000, 7_200_000] {
            for (hidden, expected) in [(false, vec![1, 4]), (true, vec![1, 4, 5])] {
                let history = load_probe_history(&db, 1, 0, 100, bucket, hidden)
                    .await
                    .unwrap();
                assert_eq!(
                    history.iter().map(|s| s.service_id).collect::<Vec<_>>(),
                    expected
                );
            }
        }
        db.write(|tx| {
            tx.execute("UPDATE services SET server_ids = '[2]' WHERE id = 1", [])?;
            tx.execute("UPDATE services SET server_ids = '[]' WHERE id = 2", [])?;
            Ok(())
        })
        .await
        .unwrap();
        let history = load_probe_history(&db, 1, 0, 100, 30_000, false)
            .await
            .unwrap();
        assert_eq!(
            history.iter().map(|s| s.service_id).collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(history[0].delays, [20.0]);
        let count: i64 = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT count(*) FROM probe_records WHERE node_id = 1",
                    [],
                    |r| r.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(count, 6);
    }

    #[tokio::test]
    async fn probe_history_weights_rtt_by_successes_and_keeps_loss_independent() {
        let (_dir, db) = setup_db().await;
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO services (id, owner_id, name, target, created_at, updated_at)
                 VALUES (1, 1, '测试', 'example.com', 0, 0);
                 INSERT INTO probe_records (node_id, ts, service_id, latency_ms, packet_loss) VALUES
                    (1, 1000, 1, 30, 0), (1, 2000, 1, 90, 50), (1, 3000, 1, 0, 100),
                    (1, 31000, 1, 0, 100), (1, 61000, 1, 0, 0),
                    (1, 91000, 1, 20, NULL), (1, 92000, 1, 40, 0);",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let result = load_probe_history(&db, 1, 0, 120_000, 30_000, false)
            .await
            .unwrap();
        assert_eq!(result[0].delays, [50.0, 0.0, 0.0, 30.0]);
        assert_eq!(result[0].losses, [Some(50.0), Some(100.0), Some(0.0), None]);
    }

    async fn setup_db() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MAIN_DB_FILENAME);
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:443",
                agent_tls: false,
                site_name: "测试站点",
                admin_user: "admin",
                password: Some("adminpass"),
            },
        )
        .unwrap();
        let db = Database::open(path).unwrap();
        db.write(|tx| {
            let host_json = serde_json::to_string(&StoredHostInfo {
                platform: "ubuntu".into(),
                platform_version: "24.04.1 LTS".into(),
                arch: "x86_64".into(),
                cpu_model: "Example CPU".into(),
                cpu_cores: 4,
                mem_total: 4_000_000_000,
                swap_total: 1_000_000_000,
                disk_total: 40_000_000_000,
                virtualization: Some("kvm".into()),
                boot_time: 1_700_000_000,
            })?;
            tx.execute(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (2, 'member', 'unused', 'member', 'member-secret-012345678901234567')",
                [],
            )?;
            tx.execute(
                "INSERT INTO nodes (id, uuid, owner_id, name, weight, hidden_for_guest, private_note, public_note, region_manual, host_info, agent_version)
                 VALUES (1, '00000000-0000-4000-8000-000000000001', 1, 'admin-public', 10, 0, 'secret-priv', 'pub-1', 'SG', ?1, '1.2.3'),
                        (2, '00000000-0000-4000-8000-000000000002', 1, 'admin-hidden', 20, 1, 'hidden-priv', 'pub-2', NULL, NULL, '1.2.4'),
                        (3, '00000000-0000-4000-8000-000000000003', 2, 'member-hidden', 5, 1, 'mem-priv', 'pub-3', NULL, NULL, '1.2.5')",
                [host_json],
            )?;
            tx.execute(
                "INSERT INTO node_geo (node_id, region, ip, checked_at)
                 VALUES (1, 'JP', '192.0.2.1', 1000),
                        (3, 'US', '192.0.2.3', 1000)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        (dir, db)
    }

    #[tokio::test]
    async fn public_and_auth_sources_enforce_visibility_and_effective_region() {
        let (_dir, db) = setup_db().await;

        let public = load_public_snapshot_source(&db).await.unwrap();
        assert_eq!(public.site.site_name, "测试站点");
        assert_eq!(public.nodes.len(), 1);
        assert_eq!(public.nodes[0].id, 1);
        assert_eq!(public.nodes[0].region.as_deref(), Some("SG"));
        assert_eq!(public.nodes[0].host.platform.as_deref(), Some("ubuntu"));
        assert!(is_public_node(&db, 1).await.unwrap());
        assert!(!is_public_node(&db, 2).await.unwrap());
        assert!(!is_public_node(&db, 999).await.unwrap());

        let admin = load_auth_snapshot_source(&db).await.unwrap();
        assert_eq!(
            admin.nodes.iter().map(|n| n.id).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );
        assert_eq!(
            admin.nodes[1].host.platform_version.as_deref(),
            Some("24.04.1 LTS")
        );
        assert_eq!(admin.nodes[1].agent_version.as_deref(), Some("1.2.3"));
        assert_eq!(admin.nodes[2].region.as_deref(), Some("US"));

        assert!(auth_node_exists(&db, 2).await.unwrap());
        assert!(auth_node_exists(&db, 3).await.unwrap());
        assert!(!auth_node_exists(&db, 999).await.unwrap());
    }
}
