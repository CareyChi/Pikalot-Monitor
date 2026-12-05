use crate::storage::{Database, Result};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

pub use crate::storage::valid_agent_address;

/// 随机节点名称词表（连字符连接两个英文单词，dev-master.md §9）。
const ADJECTIVES: &[&str] = &[
    "amber", "azure", "bold", "bright", "calm", "clear", "coral", "crisp", "dawn", "dusk", "ember",
    "fair", "fern", "flint", "frost", "gale", "glade", "gold", "grand", "hazel", "ivory", "jade",
    "keen", "larch", "light", "lime", "linen", "lunar", "maple", "mist", "moss", "noble", "north",
    "oak", "olive", "opal", "pale", "pearl", "pine", "plain", "plum", "polar", "pure", "quiet",
    "rapid", "reed", "river", "rock", "ruby", "sage", "sand", "sharp", "silk", "silver", "slate",
    "snow", "solar", "south", "spark", "steel", "stone", "storm", "swift", "tidal", "timber",
    "vivid", "warm", "west", "wild", "wind", "winter", "wren",
];

const NOUNS: &[&str] = &[
    "alder", "anchor", "arch", "aspen", "atoll", "badge", "basin", "beacon", "birch", "bluff",
    "breeze", "brook", "cairn", "canyon", "cape", "cedar", "cliff", "cloud", "coast", "comet",
    "cove", "crane", "creek", "crest", "crown", "delta", "drift", "dune", "eagle", "echo", "elm",
    "falcon", "field", "finch", "fjord", "flame", "flora", "ford", "forest", "forge", "grove",
    "harbor", "hawk", "heath", "heron", "hill", "horizon", "island", "isle", "jet", "kelp",
    "knoll", "lagoon", "lake", "lark", "ledge", "lotus", "marsh", "meadow", "mesa", "orbit",
    "osprey", "otter", "peak", "pebble", "plain", "plume", "pond", "port", "pulse", "quail",
    "quartz", "rapids", "raven", "reef", "ridge", "robin", "shore", "sky", "slope", "spark",
    "spire", "spring", "spruce", "star", "stone", "stream", "summit", "swift", "trail", "vale",
    "valley", "vault", "verge", "vista", "wave", "willow",
];

/// 校验标准 UUID 字符串（8-4-4-4-12 位十六进制，不区分大小写）。
pub fn valid_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, &byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

/// 生成两个随机英文单词连字符连接的节点名称。
pub fn generate_node_name() -> Result<String> {
    let mut bytes = [0u8; 8];
    OsRng.try_fill_bytes(&mut bytes)?;
    let left = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize % ADJECTIVES.len();
    let right = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize % NOUNS.len();
    Ok(format!("{}-{}", ADJECTIVES[left], NOUNS[right]))
}

/// 持久化在 `nodes.host_info` 的节点硬件与系统信息（`HostInfo` + `Hello.arch`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredHostInfo {
    pub platform: String,
    pub platform_version: String,
    pub arch: String,
    pub cpu_model: String,
    pub cpu_cores: u32,
    pub mem_total: u64,
    pub swap_total: u64,
    pub disk_total: u64,
    pub virtualization: Option<String>,
    pub boot_time: u64,
}

/// 节点实时动态指标，与 `api.md` §10.3 `Metrics` 与 `nodes.last_metrics` 对齐。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeMetrics {
    pub cpu: f64,
    pub mem_used: u64,
    pub swap_used: u64,
    pub disk_used: u64,
    pub net_up_speed: f64,
    pub net_down_speed: f64,
    pub net_up_total: u64,
    pub net_down_total: u64,
    pub uptime: u64,
    pub boot_time: u64,
    pub load1: Option<f64>,
    pub load5: Option<f64>,
    pub load15: Option<f64>,
    pub tcp_count: Option<u64>,
    pub udp_count: Option<u64>,
    pub process_count: Option<u64>,
    pub temperature: Option<f64>,
}

/// `Hello` 认证与登记请求参数（调用方须先完成字段校验并将 `uuid` 规范为小写）。
#[derive(Clone, Debug)]
pub struct HelloRegistration {
    pub secret: String,
    pub uuid: String,
    pub protocol_version: u32,
    pub agent_version: String,
    pub server_address: String,
    pub tls: bool,
    pub force_update_disabled: bool,
    pub remote_uninstall_disabled: bool,
    pub probe: bool,
    pub now_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RegisteredNode {
    pub id: i64,
    pub uuid: String,
    pub owner_id: i64,
    pub name: String,
    pub is_new: bool,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub use_ipv6_for_region: bool,
    pub uninstall_pending: bool,
    pub last_metrics: Option<NodeMetrics>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PreAuthOutcome {
    /// 只读校验通过。`existing_node_id` 为该 UUID 当前已登记的节点 ID（首次登记为 `None`）。
    Allowed {
        user_id: i64,
        existing_node_id: Option<i64>,
    },
    /// 密钥无效。
    AuthFailed,
    /// UUID 已归属其他用户。
    OwnerMismatch,
}

#[derive(Debug, PartialEq)]
pub enum AuthOutcome {
    /// 探测连接认证通过（不登记节点、不修改数据库状态）。
    ProbeAccepted { user_id: i64 },
    /// 正式控制连接认证通过。
    Connected(Box<RegisteredNode>),
    /// 密钥无效。
    AuthFailed,
    /// UUID 已归属其他用户。
    OwnerMismatch,
}

/// 启动时从 `nodes` 表加载的离线恢复状态。
#[derive(Clone, Debug, PartialEq)]
pub struct PersistedNodeState {
    pub id: i64,
    pub uuid: String,
    pub protocol_version: Option<u32>,
    pub last_seen_at: Option<i64>,
    pub last_metrics: Option<NodeMetrics>,
}

/// 公网地址更新结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicIpChange {
    pub old_ipv4: Option<String>,
    pub old_ipv6: Option<String>,
    pub old_use_ipv6_for_region: bool,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub use_ipv6_for_region: bool,
    pub changed: bool,
}

/// 定期与停机落盘的节点动态状态。
#[derive(Clone, Debug)]
pub struct DirtyNodeMetrics {
    pub node_id: i64,
    pub last_seen_at: Option<i64>,
    pub last_metrics: Option<NodeMetrics>,
}

/// 节点更新或卸载错误记录（dev-master.md §8.2：`{"code": "...", "detail": "..."}`，`detail` 为空时省略）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeErrorRecord {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 节点升级下发前所需的持久状态（按主键查询）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeUpgradeTarget {
    pub id: i64,
    pub owner_id: i64,
    pub protocol_version: Option<u32>,
    pub agent_version: Option<String>,
    pub effective_update_channel: String,
    pub force_update_disabled: bool,
    pub uninstall_pending: bool,
}

/// 节点删除与远程卸载所需的持久状态（按主键查询）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeUninstallTarget {
    pub id: i64,
    pub uuid: String,
    pub owner_id: i64,
    pub remote_uninstall_disabled: bool,
    pub uninstall_pending: bool,
    pub uninstall_request_id: Option<u64>,
}

/// 只读预检 `Hello` 的密钥与 UUID 归属，不占用数据库写队列。
///
/// 查询均走唯一索引（`users.agent_secret`、`nodes.uuid`），不做全表扫描。
pub async fn precheck_hello(
    database: &Database,
    secret: String,
    uuid: String,
) -> Result<PreAuthOutcome> {
    database
        .read(move |connection| {
            let Some(user_id): Option<i64> = connection
                .query_row(
                    "SELECT id FROM users WHERE agent_secret = ?1",
                    [secret.as_str()],
                    |row| row.get(0),
                )
                .optional()?
            else {
                return Ok(PreAuthOutcome::AuthFailed);
            };
            let existing: Option<(i64, i64)> = connection
                .query_row(
                    "SELECT id, owner_id FROM nodes WHERE uuid = ?1",
                    [uuid.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((node_id, owner_id)) = existing {
                if owner_id != user_id {
                    return Ok(PreAuthOutcome::OwnerMismatch);
                }
                return Ok(PreAuthOutcome::Allowed {
                    user_id,
                    existing_node_id: Some(node_id),
                });
            }
            Ok(PreAuthOutcome::Allowed {
                user_id,
                existing_node_id: None,
            })
        })
        .await
}

/// 在写事务内复核密钥与 UUID 归属后登记或更新节点。
///
/// 若 `expected_existing_node_id` 为 `Some(id)` 但写事务内该节点已不存在或已变更为其他 ID，
/// 说明握手开始后该节点已被删除，返回 `Ok(None)` 以阻止旧握手在删除后重新登记。
pub async fn register_hello_after_precheck(
    database: &Database,
    registration: HelloRegistration,
    expected_existing_node_id: Option<i64>,
) -> Result<Option<AuthOutcome>> {
    database
        .write(move |tx| {
            let Some(user_id): Option<i64> = tx
                .query_row(
                    "SELECT id FROM users WHERE agent_secret = ?1",
                    [registration.secret.as_str()],
                    |row| row.get(0),
                )
                .optional()?
            else {
                return Ok(Some(AuthOutcome::AuthFailed));
            };

            let existing = tx
                .query_row(
                    "SELECT id, owner_id, name, ipv4, ipv6, use_ipv6_for_region, uninstall_pending, last_metrics
                     FROM nodes WHERE uuid = ?1",
                    [registration.uuid.as_str()],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, bool>(5)?,
                            row.get::<_, bool>(6)?,
                            row.get::<_, Option<String>>(7)?,
                        ))
                    },
                )
                .optional()?;

            if let Some((
                id,
                owner_id,
                name,
                ipv4,
                ipv6,
                use_ipv6_for_region,
                uninstall_pending,
                last_metrics_json,
            )) = existing
            {
                if expected_existing_node_id.is_some_and(|expected| expected != id) {
                    return Ok(None);
                }
                if owner_id != user_id {
                    return Ok(Some(AuthOutcome::OwnerMismatch));
                }
                tx.execute(
                    "UPDATE nodes
                     SET agent_version = ?1,
                         protocol_version = ?2,
                         connected_address = ?3,
                         connected_tls = ?4,
                         force_update_disabled = ?5,
                         remote_uninstall_disabled = ?6,
                         last_seen_at = CASE
                             WHEN last_seen_at IS NULL OR ?7 > last_seen_at THEN ?7
                             ELSE last_seen_at
                         END
                     WHERE id = ?8",
                    params![
                        registration.agent_version,
                        i64::from(registration.protocol_version),
                        registration.server_address,
                        registration.tls,
                        registration.force_update_disabled,
                        registration.remote_uninstall_disabled,
                        registration.now_ms,
                        id,
                    ],
                )?;
                let last_metrics = last_metrics_json
                    .as_deref()
                    .map(serde_json::from_str::<NodeMetrics>)
                    .transpose()?;
                return Ok(Some(AuthOutcome::Connected(Box::new(RegisteredNode {
                    id,
                    uuid: registration.uuid,
                    owner_id,
                    name,
                    is_new: false,
                    ipv4,
                    ipv6,
                    use_ipv6_for_region,
                    uninstall_pending,
                    last_metrics,
                }))));
            }

            if expected_existing_node_id.is_some() {
                return Ok(None);
            }

            let name = generate_node_name()?;
            tx.execute(
                "INSERT INTO nodes (
                    uuid,
                    owner_id,
                    name,
                    agent_version,
                    protocol_version,
                    connected_address,
                    connected_tls,
                    force_update_disabled,
                    remote_uninstall_disabled,
                    last_seen_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    registration.uuid,
                    user_id,
                    name,
                    registration.agent_version,
                    i64::from(registration.protocol_version),
                    registration.server_address,
                    registration.tls,
                    registration.force_update_disabled,
                    registration.remote_uninstall_disabled,
                    registration.now_ms,
                ],
            )?;
            let id = tx.last_insert_rowid();
            Ok(Some(AuthOutcome::Connected(Box::new(RegisteredNode {
                id,
                uuid: registration.uuid,
                owner_id: user_id,
                name,
                is_new: true,
                ipv4: None,
                ipv6: None,
                use_ipv6_for_region: false,
                uninstall_pending: false,
                last_metrics: None,
            }))))
        })
        .await
}

/// 按 `Hello` 认证用户密钥并在非探测连接时登记或更新节点。
///
/// 先经只读连接校验密钥与 UUID 归属，失败不进入写队列；通过后在写事务内复核再登记或更新。
pub async fn authenticate_hello(
    database: &Database,
    registration: HelloRegistration,
) -> Result<AuthOutcome> {
    match precheck_hello(
        database,
        registration.secret.clone(),
        registration.uuid.clone(),
    )
    .await?
    {
        PreAuthOutcome::AuthFailed => return Ok(AuthOutcome::AuthFailed),
        PreAuthOutcome::OwnerMismatch => return Ok(AuthOutcome::OwnerMismatch),
        PreAuthOutcome::Allowed { user_id, .. } if registration.probe => {
            return Ok(AuthOutcome::ProbeAccepted { user_id });
        }
        PreAuthOutcome::Allowed { .. } => {}
    }

    Ok(register_hello_after_precheck(database, registration, None)
        .await?
        .expect("未限定节点 ID 时不会返回 None"))
}

/// 按主键只读查询节点 UUID（用于删除节点时获取串行锁键）。
pub async fn lookup_node_uuid(database: &Database, node_id: i64) -> Result<Option<String>> {
    database
        .read(move |connection| {
            Ok(connection
                .query_row("SELECT uuid FROM nodes WHERE id = ?1", [node_id], |row| {
                    row.get(0)
                })
                .optional()?)
        })
        .await
}

pub async fn lookup_node_uuids(
    database: &Database,
    ids: Vec<i64>,
) -> Result<Option<Vec<(i64, String)>>> {
    database
        .read(move |connection| {
            let mut query = connection.prepare("SELECT uuid FROM nodes WHERE id = ?1")?;
            let mut targets = Vec::with_capacity(ids.len());
            for id in ids {
                let Some(uuid) = query.query_row([id], |row| row.get(0)).optional()? else {
                    return Ok(None);
                };
                targets.push((id, uuid));
            }
            Ok(Some(targets))
        })
        .await
}

/// 在调用方写事务中更新节点的 `host_info`、能力标记与 `last_seen_at`（按主键更新，不回退 `last_seen_at`）。
pub fn update_host_info_in_tx(
    tx: &Transaction<'_>,
    node_id: i64,
    host_info: &StoredHostInfo,
    supports_terminal: bool,
    supports_large_packet: bool,
    now_ms: i64,
) -> Result<()> {
    let encoded = serde_json::to_string(host_info)?;
    tx.execute(
        "UPDATE nodes
         SET host_info = ?1,
             supports_terminal = ?2,
             supports_large_packet = ?3,
             last_seen_at = CASE
                 WHEN last_seen_at IS NULL OR ?4 > last_seen_at THEN ?4
                 ELSE last_seen_at
             END
         WHERE id = ?5",
        params![
            encoded,
            supports_terminal,
            supports_large_packet,
            now_ms,
            node_id
        ],
    )?;
    Ok(())
}

/// 更新节点的 `host_info`、能力标记与 `last_seen_at`（按主键更新）。
pub async fn update_host_info(
    database: &Database,
    node_id: i64,
    host_info: StoredHostInfo,
    supports_terminal: bool,
    supports_large_packet: bool,
    now_ms: i64,
) -> Result<()> {
    database
        .write(move |tx| {
            update_host_info_in_tx(
                tx,
                node_id,
                &host_info,
                supports_terminal,
                supports_large_packet,
                now_ms,
            )
        })
        .await
}

/// 在调用方写事务中更新节点的公网地址与 `use_ipv6_for_region`（不回退 `last_seen_at`）；节点已被删除时返回 `None`。
pub fn update_public_ip_in_tx(
    tx: &Transaction<'_>,
    node_id: i64,
    ipv4: Option<String>,
    ipv6: Option<String>,
    use_ipv6_for_region: bool,
    now_ms: i64,
) -> Result<Option<PublicIpChange>> {
    let current = tx
        .query_row(
            "SELECT ipv4, ipv6, use_ipv6_for_region FROM nodes WHERE id = ?1",
            [node_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((old_ipv4, old_ipv6, old_use_ipv6_for_region)) = current else {
        return Ok(None);
    };
    let changed =
        old_ipv4 != ipv4 || old_ipv6 != ipv6 || old_use_ipv6_for_region != use_ipv6_for_region;
    tx.execute(
        "UPDATE nodes
         SET ipv4 = ?1,
             ipv6 = ?2,
             use_ipv6_for_region = ?3,
             last_seen_at = CASE
                 WHEN last_seen_at IS NULL OR ?4 > last_seen_at THEN ?4
                 ELSE last_seen_at
             END
         WHERE id = ?5",
        params![ipv4, ipv6, use_ipv6_for_region, now_ms, node_id],
    )?;
    Ok(Some(PublicIpChange {
        old_ipv4,
        old_ipv6,
        old_use_ipv6_for_region,
        ipv4,
        ipv6,
        use_ipv6_for_region,
        changed,
    }))
}

/// 更新节点的公网地址与 `use_ipv6_for_region`，返回变更前后对比；节点已被删除时返回 `None`。
pub async fn update_public_ip(
    database: &Database,
    node_id: i64,
    ipv4: Option<String>,
    ipv6: Option<String>,
    use_ipv6_for_region: bool,
    now_ms: i64,
) -> Result<Option<PublicIpChange>> {
    database
        .write(move |tx| {
            update_public_ip_in_tx(tx, node_id, ipv4, ipv6, use_ipv6_for_region, now_ms)
        })
        .await
}

/// 启动时加载已有节点的持久化实时状态，供重启后展示离线节点最后一次动态值。
pub async fn load_node_states(database: &Database) -> Result<Vec<PersistedNodeState>> {
    database
        .read(|connection| {
            let mut stmt = connection.prepare(
                "SELECT id, uuid, protocol_version, last_seen_at, last_metrics FROM nodes",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })?;
            let mut states = Vec::new();
            for row in rows {
                let (id, uuid, protocol_version, last_seen_at, last_metrics_json) = row?;
                let protocol_version = protocol_version
                    .map(u32::try_from)
                    .transpose()
                    .map_err(|_| "节点协议版本超出范围")?;
                let last_metrics = last_metrics_json
                    .as_deref()
                    .map(serde_json::from_str::<NodeMetrics>)
                    .transpose()?;
                states.push(PersistedNodeState {
                    id,
                    uuid,
                    protocol_version,
                    last_seen_at,
                    last_metrics,
                });
            }
            Ok(states)
        })
        .await
}

/// 在调用方事务中批量刷新节点的 `last_seen_at` 与 `last_metrics`（不回退 `last_seen_at`）。
pub fn flush_node_metrics_in_tx(tx: &Transaction<'_>, items: &[DirtyNodeMetrics]) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let mut stmt = tx.prepare(
        "UPDATE nodes
         SET last_seen_at = CASE
                 WHEN ?1 IS NULL THEN last_seen_at
                 WHEN last_seen_at IS NULL OR ?1 > last_seen_at THEN ?1
                 ELSE last_seen_at
             END,
             last_metrics = COALESCE(?2, last_metrics)
         WHERE id = ?3",
    )?;
    for item in items {
        let encoded = item
            .last_metrics
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        stmt.execute(params![item.last_seen_at, encoded, item.node_id])?;
    }
    Ok(())
}

fn read_upgrade_target(row: &rusqlite::Row<'_>) -> Result<NodeUpgradeTarget> {
    let protocol_version = row
        .get::<_, Option<i64>>(2)?
        .map(u32::try_from)
        .transpose()
        .map_err(|_| "节点协议版本超出范围")?;
    Ok(NodeUpgradeTarget {
        id: row.get(0)?,
        owner_id: row.get(1)?,
        protocol_version,
        force_update_disabled: row.get(3)?,
        uninstall_pending: row.get(4)?,
        agent_version: row.get(5)?,
        effective_update_channel: row.get(6)?,
    })
}

/// 按主键查询单个节点的升级相关持久状态（走 `nodes` 主键索引）。
pub async fn load_upgrade_target(
    database: &Database,
    node_id: i64,
) -> Result<Option<NodeUpgradeTarget>> {
    database
        .read(move |connection| {
            let mut stmt = connection.prepare(
                "SELECT id, owner_id, protocol_version, force_update_disabled, uninstall_pending, agent_version,
                    CASE WHEN update_channel = 'default' THEN COALESCE((SELECT json_extract(value, '$') FROM settings WHERE key = 'default_agent_update_channel'), 'stable') ELSE update_channel END
                 FROM nodes WHERE id = ?1",
            )?;
            let mut rows = stmt.query([node_id])?;
            match rows.next()? {
                Some(row) => Ok(Some(read_upgrade_target(row)?)),
                None => Ok(None),
            }
        })
        .await
}

/// 按主键批量查询节点的升级相关持久状态并校验属主；任一 ID 不存在或无权访问时返回 `Ok(None)`。
pub async fn load_upgrade_targets(
    database: &Database,
    ids: Vec<i64>,
    owner_id: Option<i64>,
) -> Result<Option<Vec<NodeUpgradeTarget>>> {
    database
        .read(move |connection| {
            let mut stmt = connection.prepare(
                "SELECT id, owner_id, protocol_version, force_update_disabled, uninstall_pending, agent_version,
                    CASE WHEN update_channel = 'default' THEN COALESCE((SELECT json_extract(value, '$') FROM settings WHERE key = 'default_agent_update_channel'), 'stable') ELSE update_channel END
                 FROM nodes WHERE id = ?1 AND (?2 IS NULL OR owner_id = ?2)",
            )?;
            let mut targets = Vec::with_capacity(ids.len());
            for id in ids {
                let mut rows = stmt.query(params![id, owner_id])?;
                let Some(row) = rows.next()? else {
                    return Ok(None);
                };
                targets.push(read_upgrade_target(row)?);
            }
            Ok(Some(targets))
        })
        .await
}

/// 节点确认保存配置后，按主键更新主控使用的两个禁用项。
pub async fn update_config_disable_flags(
    database: &Database,
    node_id: i64,
    force_update_disabled: bool,
    remote_uninstall_disabled: bool,
) -> Result<()> {
    database
        .write(move |tx| {
            tx.execute(
                "UPDATE nodes SET force_update_disabled = ?2, remote_uninstall_disabled = ?3
                 WHERE id = ?1",
                params![node_id, force_update_disabled, remote_uninstall_disabled],
            )?;
            Ok(())
        })
        .await
}

/// 发起新的实际 `UpdateAgent` 下发时清空该节点的 `update_error`（按主键更新）。
pub async fn clear_update_error(database: &Database, node_id: i64) -> Result<()> {
    database
        .write(move |tx| {
            tx.execute(
                "UPDATE nodes SET update_error = NULL WHERE id = ?1",
                [node_id],
            )?;
            Ok(())
        })
        .await
}

/// 记录节点回报的 `UpdateResult`：成功时清空 `update_error`，失败时按 §8.2 写入 JSON 错误记录（按主键更新）。
pub async fn record_update_result(
    database: &Database,
    node_id: i64,
    error: Option<NodeErrorRecord>,
) -> Result<()> {
    database
        .write(move |tx| {
            match error {
                None => {
                    tx.execute(
                        "UPDATE nodes SET update_error = NULL WHERE id = ?1",
                        [node_id],
                    )?;
                }
                Some(record) => {
                    let encoded = serde_json::to_string(&record)?;
                    tx.execute(
                        "UPDATE nodes SET update_error = ?1 WHERE id = ?2",
                        params![encoded, node_id],
                    )?;
                }
            }
            Ok(())
        })
        .await
}

fn read_uninstall_target(row: &rusqlite::Row<'_>) -> Result<NodeUninstallTarget> {
    let uninstall_request_id = row
        .get::<_, Option<i64>>(5)?
        .map(u64::try_from)
        .transpose()
        .map_err(|_| "节点卸载请求标识超出范围")?;
    Ok(NodeUninstallTarget {
        id: row.get(0)?,
        uuid: row.get(1)?,
        owner_id: row.get(2)?,
        remote_uninstall_disabled: row.get(3)?,
        uninstall_pending: row.get(4)?,
        uninstall_request_id,
    })
}

/// 按主键查询单个节点的卸载相关持久状态（走 `nodes` 主键索引）。
pub async fn load_uninstall_target(
    database: &Database,
    node_id: i64,
) -> Result<Option<NodeUninstallTarget>> {
    database
        .read(move |connection| {
            let mut stmt = connection.prepare(
                "SELECT id, uuid, owner_id, remote_uninstall_disabled, uninstall_pending, uninstall_request_id
                 FROM nodes WHERE id = ?1",
            )?;
            let mut rows = stmt.query([node_id])?;
            match rows.next()? {
                Some(row) => Ok(Some(read_uninstall_target(row)?)),
                None => Ok(None),
            }
        })
        .await
}

/// 按主键批量查询节点的卸载相关持久状态并校验属主；任一 ID 不存在或无权访问时返回 `Ok(None)`。
pub async fn load_uninstall_targets(
    database: &Database,
    ids: Vec<i64>,
    owner_id: Option<i64>,
) -> Result<Option<Vec<NodeUninstallTarget>>> {
    database
        .read(move |connection| {
            let mut stmt = connection.prepare(
                "SELECT id, uuid, owner_id, remote_uninstall_disabled, uninstall_pending, uninstall_request_id
                 FROM nodes WHERE id = ?1 AND (?2 IS NULL OR owner_id = ?2)",
            )?;
            let mut targets = Vec::with_capacity(ids.len());
            for id in ids {
                let mut rows = stmt.query(params![id, owner_id])?;
                let Some(row) = rows.next()? else {
                    return Ok(None);
                };
                targets.push(read_uninstall_target(row)?);
            }
            Ok(Some(targets))
        })
        .await
}

/// 将节点标记为待卸载（按主键更新，不修改 `uninstall_error`）。
pub async fn mark_uninstall_pending(database: &Database, node_id: i64) -> Result<bool> {
    database
        .write(move |tx| {
            let updated = tx.execute(
                "UPDATE nodes SET uninstall_pending = 1 WHERE id = ?1",
                [node_id],
            )?;
            Ok(updated > 0)
        })
        .await
}

/// 发起新的实际 `Uninstall` 下发前记录 `uninstall_request_id` 并清空 `uninstall_error`（按主键更新）。
pub async fn begin_uninstall_dispatch(
    database: &Database,
    node_id: i64,
    request_id: u64,
) -> Result<bool> {
    let request_id = i64::try_from(request_id).map_err(|_| "卸载请求标识超出范围")?;
    database
        .write(move |tx| {
            let updated = tx.execute(
                "UPDATE nodes
                 SET uninstall_request_id = ?1,
                     uninstall_error = NULL
                 WHERE id = ?2",
                params![request_id, node_id],
            )?;
            Ok(updated > 0)
        })
        .await
}

/// 待卸载节点重连且 `Hello` 报告禁用远程卸载：清除待卸载状态并写入 `NODE_DISABLED`（按主键更新）。
pub async fn record_pending_uninstall_disabled(database: &Database, node_id: i64) -> Result<bool> {
    let encoded = serde_json::to_string(&NodeErrorRecord {
        code: "NODE_DISABLED".into(),
        detail: None,
    })?;
    database
        .write(move |tx| {
            let updated = tx.execute(
                "UPDATE nodes
                 SET uninstall_pending = 0,
                     uninstall_error = ?1
                 WHERE id = ?2 AND uninstall_pending = 1",
                params![encoded, node_id],
            )?;
            Ok(updated > 0)
        })
        .await
}

/// 实际下发 `Uninstall` 后超时：仅当 `uninstall_request_id` 仍匹配时写入 `NODE_TIMEOUT`（按主键更新）。
pub async fn record_uninstall_timeout(
    database: &Database,
    node_id: i64,
    request_id: u64,
) -> Result<bool> {
    let request_id = i64::try_from(request_id).map_err(|_| "卸载请求标识超出范围")?;
    let encoded = serde_json::to_string(&NodeErrorRecord {
        code: "NODE_TIMEOUT".into(),
        detail: None,
    })?;
    database
        .write(move |tx| {
            let updated = tx.execute(
                "UPDATE nodes
                 SET uninstall_error = ?1
                 WHERE id = ?2 AND uninstall_request_id = ?3",
                params![encoded, node_id, request_id],
            )?;
            Ok(updated > 0)
        })
        .await
}

/// 节点回报 `UninstallResult(disabled)`：仅当 `uninstall_request_id` 匹配时置禁用、清除待卸载并记录原因。
pub async fn record_uninstall_disabled(
    database: &Database,
    node_id: i64,
    request_id: u64,
    error: NodeErrorRecord,
) -> Result<bool> {
    let request_id = i64::try_from(request_id).map_err(|_| "卸载请求标识超出范围")?;
    let encoded = serde_json::to_string(&error)?;
    database
        .write(move |tx| {
            let updated = tx.execute(
                "UPDATE nodes
                 SET remote_uninstall_disabled = 1,
                     uninstall_pending = 0,
                     uninstall_error = ?1
                 WHERE id = ?2 AND uninstall_request_id = ?3",
                params![encoded, node_id, request_id],
            )?;
            Ok(updated > 0)
        })
        .await
}

/// 节点回报 `UninstallResult(failed)` 或未知状态：仅当 `uninstall_request_id` 匹配时记录原因（保持待卸载状态不变）。
pub async fn record_uninstall_failed(
    database: &Database,
    node_id: i64,
    request_id: u64,
    error: NodeErrorRecord,
) -> Result<bool> {
    let request_id = i64::try_from(request_id).map_err(|_| "卸载请求标识超出范围")?;
    let encoded = serde_json::to_string(&error)?;
    database
        .write(move |tx| {
            let updated = tx.execute(
                "UPDATE nodes
                 SET uninstall_error = ?1
                 WHERE id = ?2 AND uninstall_request_id = ?3",
                params![encoded, node_id, request_id],
            )?;
            Ok(updated > 0)
        })
        .await
}

/// 在调用方事务中删除 `uninstall_request_id` 匹配的节点行（供 `accepted` 结果调用）。
pub fn delete_if_uninstall_request_matches_in_tx(
    tx: &Transaction<'_>,
    node_id: i64,
    request_id: u64,
) -> Result<bool> {
    let request_id = i64::try_from(request_id).map_err(|_| "卸载请求标识超出范围")?;
    let deleted = tx.execute(
        "DELETE FROM nodes WHERE id = ?1 AND uninstall_request_id = ?2",
        params![node_id, request_id],
    )?;
    if deleted > 0 {
        crate::nat::disable_for_node(tx, node_id)?;
    }
    Ok(deleted > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{initialize, migrations, InitOptions, MAIN_DB_FILENAME};

    async fn setup_db() -> (tempfile::TempDir, Database, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MAIN_DB_FILENAME);
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:8008",
                agent_tls: false,
                site_name: "测试站点",
                admin_user: "admin",
                password: Some("adminpass"),
            },
        )
        .unwrap();
        let db = Database::open(path).unwrap();
        let secret: String = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT agent_secret FROM users WHERE username = 'admin'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        (dir, db, secret)
    }

    #[test]
    fn uuid_and_random_name_validation() {
        assert!(valid_uuid("550e8400-e29b-41d4-a716-446655440000"));
        assert!(valid_uuid("550E8400-E29B-41D4-A716-446655440000"));
        assert!(!valid_uuid("550e8400-e29b-41d4-a716-44665544000"));
        assert!(!valid_uuid("550e8400e29b41d4a716446655440000"));
        assert!(!valid_uuid("550e8400-e29b-41d4-a716-44665544000g"));

        let name = generate_node_name().unwrap();
        let mut parts = name.split('-');
        let first = parts.next().unwrap();
        let second = parts.next().unwrap();
        assert!(parts.next().is_none());
        assert!(ADJECTIVES.contains(&first));
        assert!(NOUNS.contains(&second));
    }

    #[tokio::test]
    async fn config_disable_flags_update_only_the_target_columns() {
        let (_dir, db, _) = setup_db().await;
        let previous_error = r#"{"code":"UPSTREAM_FAILED","detail":"原错误"}"#;
        db.write(move |tx| {
            tx.execute(
                "INSERT INTO nodes (id, uuid, owner_id, name, force_update_disabled, update_error)
                 VALUES (1, '550e8400-e29b-41d4-a716-446655440001', 1, '节点一', 1, ?1),
                        (2, '550e8400-e29b-41d4-a716-446655440002', 1, '节点二', 1, NULL)",
                [previous_error],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        update_config_disable_flags(&db, 1, false, true)
            .await
            .unwrap();
        let rows = db
            .read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT force_update_disabled, remote_uninstall_disabled, update_error
                     FROM nodes WHERE id IN (1, 2) ORDER BY id",
                )?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, bool>(0)?,
                            row.get::<_, bool>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            })
            .await
            .unwrap();
        assert_eq!(
            rows,
            vec![
                (false, true, Some(previous_error.into())),
                (true, false, None)
            ]
        );
    }

    #[tokio::test]
    async fn hello_auth_registration_probe_and_owner_mismatch() {
        let (_dir, db, admin_secret) = setup_db().await;
        let member_secret = "member-secret-0123456789abcdef01";
        let member_hash = crate::account::hash_password("memberpass").unwrap();
        db.write(move |tx| {
            tx.execute(
                "INSERT INTO users (username, password_hash, role, agent_secret) VALUES ('m1', ?1, 'member', ?2)",
                params![member_hash, member_secret],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let uuid = "550e8400-e29b-41d4-a716-446655440000".to_owned();

        // 1. 密钥错误
        let bad = authenticate_hello(
            &db,
            HelloRegistration {
                secret: "invalid-secret".into(),
                uuid: uuid.clone(),
                protocol_version: 1,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 1000,
            },
        )
        .await
        .unwrap();
        assert_eq!(bad, AuthOutcome::AuthFailed);

        // 2. 探测连接不登记节点
        let probe = authenticate_hello(
            &db,
            HelloRegistration {
                secret: admin_secret.clone(),
                uuid: uuid.clone(),
                protocol_version: 1,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: true,
                now_ms: 1500,
            },
        )
        .await
        .unwrap();
        assert!(matches!(probe, AuthOutcome::ProbeAccepted { .. }));
        let count: i64 = db
            .read(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))?))
            .await
            .unwrap();
        assert_eq!(count, 0);

        // 3. 首次正式连接自动登记
        let first = authenticate_hello(
            &db,
            HelloRegistration {
                secret: admin_secret.clone(),
                uuid: uuid.clone(),
                protocol_version: 1,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: true,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 2000,
            },
        )
        .await
        .unwrap();
        let node = match first {
            AuthOutcome::Connected(node) => node,
            other => panic!("unexpected: {other:?}"),
        };
        assert!(node.is_new);
        assert!(node.name.contains('-'));

        // 4. 其他用户密钥连接已登记 UUID -> OwnerMismatch
        let mismatch = authenticate_hello(
            &db,
            HelloRegistration {
                secret: member_secret.into(),
                uuid: uuid.clone(),
                protocol_version: 1,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 3000,
            },
        )
        .await
        .unwrap();
        assert_eq!(mismatch, AuthOutcome::OwnerMismatch);

        // 5. 同用户重连复用节点并更新持久字段
        let second = authenticate_hello(
            &db,
            HelloRegistration {
                secret: admin_secret,
                uuid: uuid.clone(),
                protocol_version: 2,
                agent_version: "0.2.0".into(),
                server_address: "example.com:9009".into(),
                tls: true,
                force_update_disabled: false,
                remote_uninstall_disabled: true,
                probe: false,
                now_ms: 4000,
            },
        )
        .await
        .unwrap();
        let reconnected = match second {
            AuthOutcome::Connected(n) => n,
            other => panic!("unexpected: {other:?}"),
        };
        assert!(!reconnected.is_new);
        assert_eq!(reconnected.id, node.id);
        assert_eq!(reconnected.name, node.name);

        // 6. HostInfo、PublicIp、flush_node_metrics_in_tx 持久化验证
        update_host_info(
            &db,
            node.id,
            StoredHostInfo {
                platform: "Debian".into(),
                platform_version: "12".into(),
                arch: "x86_64".into(),
                cpu_model: "Example CPU".into(),
                cpu_cores: 4,
                mem_total: 4096,
                swap_total: 1024,
                disk_total: 20480,
                virtualization: Some("kvm".into()),
                boot_time: 1_700_000_000_000,
            },
            true,
            true,
            5000,
        )
        .await
        .unwrap();

        let ip_change = update_public_ip(
            &db,
            node.id,
            Some("203.0.113.10".into()),
            Some("2001:db8::10".into()),
            true,
            6000,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(ip_change.changed);
        assert_eq!(ip_change.ipv4.as_deref(), Some("203.0.113.10"));

        let sample = NodeMetrics {
            cpu: 12.5,
            mem_used: 1024,
            swap_used: 0,
            disk_used: 4096,
            net_up_speed: 100.0,
            net_down_speed: 200.0,
            net_up_total: 5000,
            net_down_total: 8000,
            uptime: 1234,
            boot_time: 1_700_000_000_000,
            load1: Some(0.25),
            load5: Some(0.20),
            load15: Some(0.15),
            tcp_count: Some(12),
            udp_count: Some(3),
            process_count: Some(88),
            temperature: None,
        };
        let dirty = vec![DirtyNodeMetrics {
            node_id: node.id,
            last_seen_at: Some(7000),
            last_metrics: Some(sample.clone()),
        }];
        db.write(move |tx| flush_node_metrics_in_tx(tx, &dirty))
            .await
            .unwrap();

        let loaded = load_node_states(&db).await.unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, node.id);
        assert_eq!(loaded[0].protocol_version, Some(2));
        assert_eq!(loaded[0].last_seen_at, Some(7000));
        assert_eq!(loaded[0].last_metrics, Some(sample));
    }

    #[tokio::test]
    async fn failed_hello_auth_bypasses_write_queue_and_write_tx_rechecks() {
        let (_dir, db, admin_secret) = setup_db().await;
        let db = std::sync::Arc::new(db);
        let member_secret = "member-secret-0123456789abcdef02";
        let member_hash = crate::account::hash_password("memberpass").unwrap();
        db.write(move |tx| {
            tx.execute(
                "INSERT INTO users (username, password_hash, role, agent_secret) VALUES ('m2', ?1, 'member', ?2)",
                params![member_hash, member_secret],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let uuid = "550e8400-e29b-41d4-a716-4466554400aa".to_owned();
        let registered = authenticate_hello(
            &db,
            HelloRegistration {
                secret: admin_secret.clone(),
                uuid: uuid.clone(),
                protocol_version: 1,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 1000,
            },
        )
        .await
        .unwrap();
        assert!(matches!(registered, AuthOutcome::Connected(_)));

        // 占住唯一写线程，验证认证失败（无效密钥与归属冲突）经只读路径立即返回，不进入写队列。
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let db_blocker = db.clone();
        let blocker = tokio::spawn(async move {
            db_blocker
                .write(move |_tx| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(())
                })
                .await
                .unwrap();
        });
        tokio::task::spawn_blocking(move || entered_rx.recv().unwrap())
            .await
            .unwrap();

        let bad_secret = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            authenticate_hello(
                &db,
                HelloRegistration {
                    secret: "invalid-secret".into(),
                    uuid: uuid.clone(),
                    protocol_version: 1,
                    agent_version: "0.1.0".into(),
                    server_address: "example.com:8008".into(),
                    tls: false,
                    force_update_disabled: false,
                    remote_uninstall_disabled: false,
                    probe: false,
                    now_ms: 2000,
                },
            ),
        )
        .await
        .expect("无效密钥不应阻塞在写队列")
        .unwrap();
        assert_eq!(bad_secret, AuthOutcome::AuthFailed);

        let mismatch = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            authenticate_hello(
                &db,
                HelloRegistration {
                    secret: member_secret.into(),
                    uuid: uuid.clone(),
                    protocol_version: 1,
                    agent_version: "0.1.0".into(),
                    server_address: "example.com:8008".into(),
                    tls: false,
                    force_update_disabled: false,
                    remote_uninstall_disabled: false,
                    probe: false,
                    now_ms: 2000,
                },
            ),
        )
        .await
        .expect("归属冲突不应阻塞在写队列")
        .unwrap();
        assert_eq!(mismatch, AuthOutcome::OwnerMismatch);

        release_tx.send(()).unwrap();
        blocker.await.unwrap();

        // 预检通过后在写事务前轮换密钥，写事务内复核必须拒绝。
        let new_uuid = "550e8400-e29b-41d4-a716-4466554400bb".to_owned();
        let pre = precheck_hello(&db, admin_secret.clone(), new_uuid.clone())
            .await
            .unwrap();
        assert!(matches!(
            pre,
            PreAuthOutcome::Allowed {
                existing_node_id: None,
                ..
            }
        ));
        db.write(|tx| {
            tx.execute(
                "UPDATE users SET agent_secret = 'rotated-secret-0123456789abcdef' WHERE username = 'admin'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let recheck = register_hello_after_precheck(
            &db,
            HelloRegistration {
                secret: admin_secret,
                uuid: new_uuid.clone(),
                protocol_version: 1,
                agent_version: "0.1.0".into(),
                server_address: "example.com:8008".into(),
                tls: false,
                force_update_disabled: false,
                remote_uninstall_disabled: false,
                probe: false,
                now_ms: 3000,
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(recheck, Some(AuthOutcome::AuthFailed));
        assert!(lookup_node_uuid(&db, 2).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn upgrade_target_lookup_and_update_error_persistence() {
        let (_dir, db, _admin_secret) = setup_db().await;
        let member_hash = crate::account::hash_password("memberpass").unwrap();
        db.write(move |tx| {
            tx.execute(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (2, 'm2', ?1, 'member', 'member-secret-upgrade-0123456789')",
                [member_hash],
            )?;
            tx.execute_batch(
                "INSERT INTO nodes (id, uuid, owner_id, name, protocol_version, force_update_disabled, uninstall_pending)
                 VALUES (1, '550e8400-e29b-41d4-a716-446655440101', 1, 'admin-node', 1, 0, 0),
                        (2, '550e8400-e29b-41d4-a716-446655440102', 2, 'member-node', 2, 1, 1);",
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let target = load_upgrade_target(&db, 2).await.unwrap().unwrap();
        assert_eq!(
            target,
            NodeUpgradeTarget {
                id: 2,
                owner_id: 2,
                protocol_version: Some(2),
                agent_version: None,
                effective_update_channel: "stable".into(),
                force_update_disabled: true,
                uninstall_pending: true,
            }
        );
        assert!(load_upgrade_target(&db, 999).await.unwrap().is_none());

        // 成员批量查询含管理员节点时整体返回 None；只查自己节点时正常返回。
        assert!(load_upgrade_targets(&db, vec![2, 1], Some(2))
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            load_upgrade_targets(&db, vec![2], Some(2))
                .await
                .unwrap()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            load_upgrade_targets(&db, vec![2, 1], None)
                .await
                .unwrap()
                .unwrap()
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            vec![2, 1]
        );

        // 失败记录（含 detail 与省略 detail）
        record_update_result(
            &db,
            1,
            Some(NodeErrorRecord {
                code: "UPSTREAM_FAILED".into(),
                detail: Some("checksum mismatch".into()),
            }),
        )
        .await
        .unwrap();
        let raw: Option<String> = db
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT update_error FROM nodes WHERE id = 1", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .await
            .unwrap();
        assert_eq!(
            raw.as_deref(),
            Some(r#"{"code":"UPSTREAM_FAILED","detail":"checksum mismatch"}"#)
        );

        // disabled 写入 NODE_DISABLED，不改动 force_update_disabled，且空 detail 省略
        record_update_result(
            &db,
            1,
            Some(NodeErrorRecord {
                code: "NODE_DISABLED".into(),
                detail: None,
            }),
        )
        .await
        .unwrap();
        let (raw, disabled): (Option<String>, bool) = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT update_error, force_update_disabled FROM nodes WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(raw.as_deref(), Some(r#"{"code":"NODE_DISABLED"}"#));
        assert!(!disabled);

        // 发起新下发清空 update_error
        clear_update_error(&db, 1).await.unwrap();
        let raw: Option<String> = db
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT update_error FROM nodes WHERE id = 1", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .await
            .unwrap();
        assert!(raw.is_none());

        // 再次写入后由 succeeded 清空
        record_update_result(
            &db,
            1,
            Some(NodeErrorRecord {
                code: "UPSTREAM_FAILED".into(),
                detail: None,
            }),
        )
        .await
        .unwrap();
        record_update_result(&db, 1, None).await.unwrap();
        let raw: Option<String> = db
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT update_error FROM nodes WHERE id = 1", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .await
            .unwrap();
        assert!(raw.is_none());
    }

    #[tokio::test]
    async fn uninstall_state_persistence_and_request_id_matching() {
        let (_dir, db, _secret) = setup_db().await;
        let member_hash = crate::account::hash_password("memberpass").unwrap();
        db.write(move |tx| {
            tx.execute(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (2, 'member', ?1, 'member', 'member-secret-uninstall-01234567')",
                params![member_hash],
            )?;
            tx.execute_batch(
                "INSERT INTO nodes (id, uuid, owner_id, name, remote_uninstall_disabled, uninstall_pending)
                 VALUES (1, '550e8400-e29b-41d4-a716-446655440011', 1, 'admin-node', 0, 0),
                        (2, '550e8400-e29b-41d4-a716-446655440012', 2, 'member-node', 1, 0);",
            )?;
            Ok(())
        })
        .await
        .unwrap();

        assert!(load_uninstall_targets(&db, vec![1, 2], Some(2))
            .await
            .unwrap()
            .is_none());
        let targets = load_uninstall_targets(&db, vec![2, 1], None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].id, 2);
        assert!(targets[0].remote_uninstall_disabled);
        assert_eq!(targets[1].id, 1);
        assert!(!targets[1].uninstall_pending);

        // 标记待卸载
        assert!(mark_uninstall_pending(&db, 1).await.unwrap());
        assert!(
            load_uninstall_target(&db, 1)
                .await
                .unwrap()
                .unwrap()
                .uninstall_pending
        );

        // 发起实际下发：记录 request_id 并清空旧错误
        assert!(begin_uninstall_dispatch(&db, 1, 100).await.unwrap());
        let target = load_uninstall_target(&db, 1).await.unwrap().unwrap();
        assert_eq!(target.uninstall_request_id, Some(100));

        // 旧 request_id 不得修改错误记录或删除节点
        assert!(!record_uninstall_timeout(&db, 1, 99).await.unwrap());
        assert!(!record_uninstall_failed(
            &db,
            1,
            99,
            NodeErrorRecord {
                code: "UPSTREAM_FAILED".into(),
                detail: Some("stale".into()),
            },
        )
        .await
        .unwrap());
        assert!(!db
            .write(|tx| delete_if_uninstall_request_matches_in_tx(tx, 1, 99))
            .await
            .unwrap());

        // 匹配 request_id 记录超时与失败，保持待卸载
        assert!(record_uninstall_timeout(&db, 1, 100).await.unwrap());
        assert!(record_uninstall_failed(
            &db,
            1,
            100,
            NodeErrorRecord {
                code: "UPSTREAM_FAILED".into(),
                detail: Some("updating".into()),
            },
        )
        .await
        .unwrap());
        let (pending, err): (bool, Option<String>) = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT uninstall_pending, uninstall_error FROM nodes WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert!(pending);
        assert_eq!(
            err.as_deref(),
            Some(r#"{"code":"UPSTREAM_FAILED","detail":"updating"}"#)
        );

        // 匹配 request_id 回报 disabled：置禁用、清除待卸载并记录原因
        assert!(record_uninstall_disabled(
            &db,
            1,
            100,
            NodeErrorRecord {
                code: "NODE_DISABLED".into(),
                detail: Some("disabled locally".into()),
            },
        )
        .await
        .unwrap());
        let (disabled, pending, err): (bool, bool, Option<String>) = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT remote_uninstall_disabled, uninstall_pending, uninstall_error FROM nodes WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .await
            .unwrap();
        assert!(disabled);
        assert!(!pending);
        assert_eq!(
            err.as_deref(),
            Some(r#"{"code":"NODE_DISABLED","detail":"disabled locally"}"#)
        );

        // 待卸载节点 Hello 报告禁用：清除待卸载并写入无 detail 的 NODE_DISABLED
        assert!(mark_uninstall_pending(&db, 2).await.unwrap());
        assert!(record_pending_uninstall_disabled(&db, 2).await.unwrap());
        let (pending, err): (bool, Option<String>) = db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT uninstall_pending, uninstall_error FROM nodes WHERE id = 2",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert!(!pending);
        assert_eq!(err.as_deref(), Some(r#"{"code":"NODE_DISABLED"}"#));

        // 匹配 request_id 的删除成功
        assert!(db
            .write(|tx| delete_if_uninstall_request_matches_in_tx(tx, 1, 100))
            .await
            .unwrap());
        assert!(load_uninstall_target(&db, 1).await.unwrap().is_none());
    }
}
