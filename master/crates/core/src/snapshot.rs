use crate::{
    node::StoredHostInfo,
    storage::{Database, Result},
};
use rusqlite::{params, OptionalExtension, Row};
use serde::Deserialize;

/// 公开站点设置（仅含 API02 允许公开的字段）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicSiteSettings {
    pub site_name: String,
    pub language: String,
    pub custom_code: String,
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

/// 认证用户的节点可见范围。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthNodeScope {
    /// 管理员：全部节点。
    All,
    /// 成员：游客可见节点加上本人名下节点。
    GuestAndOwner(i64),
}

/// 认证用户对单个节点网络历史的访问权限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeNetAccess {
    /// 管理员或节点归属者：可读 `1d`/`7d`/`30d` 及隐藏监测服务。
    OwnerOrAdmin,
    /// 成员访问他人的游客可见节点：仅可读 `1d` 且不含隐藏监测服务。
    GuestVisible,
    /// 节点不存在或对该用户不可见。
    NotFound,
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

/// 读取认证接口所需的站点设置与指定角色范围内的节点资料。
pub async fn load_auth_snapshot_source(
    database: &Database,
    scope: AuthNodeScope,
) -> Result<AuthSnapshotSource> {
    database
        .read(move |connection| {
            let site = AuthSiteSettings {
                site_name: read_setting_string(connection, "site_name")?,
                language: read_setting_string(connection, "language")?,
                custom_code: read_setting_string(connection, "custom_code")?,
                dashboard_custom_code: read_setting_string(connection, "dashboard_custom_code")?,
                theme_fallback_enabled: read_setting_bool(connection, "theme_fallback_enabled")?,
            };
            let nodes = match scope {
                AuthNodeScope::All => {
                    let mut stmt = connection.prepare(
                        "SELECT n.id, n.name, n.weight, n.region_manual, g.region, n.host_info, n.public_note, n.agent_version
                         FROM nodes n
                         LEFT JOIN node_geo g ON g.node_id = n.id
                         ORDER BY n.weight DESC, n.id ASC",
                    )?;
                    let rows = stmt
                        .query_map([], read_auth_node_row)?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    rows
                }
                AuthNodeScope::GuestAndOwner(user_id) => {
                    let mut stmt = connection.prepare(
                        "SELECT n.id, n.name, n.weight, n.region_manual, g.region, n.host_info, n.public_note, n.agent_version
                         FROM nodes n
                         LEFT JOIN node_geo g ON g.node_id = n.id
                         WHERE n.hidden_for_guest = 0 OR n.owner_id = ?1
                         ORDER BY n.weight DESC, n.id ASC",
                    )?;
                    let rows = stmt
                        .query_map([user_id], read_auth_node_row)?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    rows
                }
            };
            Ok(AuthSnapshotSource { site, nodes })
        })
        .await
}

/// 按主键检查认证用户对节点网络历史的访问权限。
pub async fn check_auth_node_access(
    database: &Database,
    node_id: i64,
    user_id: i64,
    is_admin: bool,
) -> Result<NodeNetAccess> {
    database
        .read(move |connection| {
            let row: Option<(i64, bool)> = connection
                .query_row(
                    "SELECT owner_id, hidden_for_guest FROM nodes WHERE id = ?1",
                    params![node_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            Ok(match row {
                None => NodeNetAccess::NotFound,
                Some((owner_id, _)) if is_admin || owner_id == user_id => {
                    NodeNetAccess::OwnerOrAdmin
                }
                Some((_, false)) => NodeNetAccess::GuestVisible,
                Some((_, true)) => NodeNetAccess::NotFound,
            })
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{initialize, migrations, InitOptions, MAIN_DB_FILENAME};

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

        let admin = load_auth_snapshot_source(&db, AuthNodeScope::All)
            .await
            .unwrap();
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

        let member = load_auth_snapshot_source(&db, AuthNodeScope::GuestAndOwner(2))
            .await
            .unwrap();
        assert_eq!(
            member.nodes.iter().map(|n| n.id).collect::<Vec<_>>(),
            vec![1, 3]
        );

        assert_eq!(
            check_auth_node_access(&db, 2, 1, true).await.unwrap(),
            NodeNetAccess::OwnerOrAdmin
        );
        assert_eq!(
            check_auth_node_access(&db, 2, 2, false).await.unwrap(),
            NodeNetAccess::NotFound
        );
        assert_eq!(
            check_auth_node_access(&db, 1, 2, false).await.unwrap(),
            NodeNetAccess::GuestVisible
        );
        assert_eq!(
            check_auth_node_access(&db, 3, 2, false).await.unwrap(),
            NodeNetAccess::OwnerOrAdmin
        );
        assert_eq!(
            check_auth_node_access(&db, 999, 1, true).await.unwrap(),
            NodeNetAccess::NotFound
        );
    }
}
