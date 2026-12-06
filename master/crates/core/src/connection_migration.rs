use crate::{
    settings::{load_connection_settings_in_conn, ConnectionSettings},
    storage::{valid_agent_address, Database, Result},
};
use rusqlite::{params, OptionalExtension};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::Ipv6Addr,
};

/// 端口变化时对本次被替换端口的处理方式（api.md API32）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OldPortMode {
    Coexist,
    SwitchNow,
    CloseAfterDispatch,
}

/// 迁移目标设置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionTarget {
    pub panel_port: u16,
    pub agent_address: String,
    pub agent_tls: bool,
}

/// 保留旧端口及在用节点数（按 `nodes.connected_address` 的端口推算）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldPortStatus {
    pub port: u16,
    pub node_count: usize,
}

/// 未完成原因（api.md API33）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingReason {
    NoResponse,
    ConnectFailed,
}

/// 迁移中需要列出的未完成节点。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingNodeStatus {
    pub node_id: i64,
    pub name: String,
    pub reason: PendingReason,
    pub detail: Option<String>,
}

/// API33 `migration` 对象。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationStatus {
    pub seq: u64,
    pub target: ConnectionTarget,
    pub old_ports: Vec<OldPortStatus>,
    pub pending: Vec<PendingNodeStatus>,
}

/// API33 完整状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionStatus {
    pub panel_port: u16,
    pub agent_address: String,
    pub agent_tls: bool,
    pub dispatch_timeout_secs: u64,
    pub migration: Option<MigrationStatus>,
}

/// API32 保存前预检结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePrecheck {
    pub current: ConnectionSettings,
    pub old_ports: BTreeSet<u16>,
}

/// API32 保存连接设置参数。
#[derive(Clone, Debug)]
pub struct SaveConnectionParams {
    pub panel_port: u16,
    pub agent_address: String,
    pub agent_tls: bool,
    pub old_port_mode: Option<OldPortMode>,
    pub keep_ports: Vec<u16>,
    pub now_ms: i64,
}

/// API32 单事务提交后的动作计划。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyConnectionPlan {
    pub seq: u64,
    pub target: ConnectionTarget,
    pub pending_node_ids: Vec<i64>,
    pub ports_to_close_immediately: Vec<u16>,
    pub port_to_close_after_dispatch: Option<u16>,
}

/// 节点正式连接上线后的迁移动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeConnectAction {
    None,
    Dispatch {
        seq: u64,
        address: String,
        tls: bool,
    },
    CloseOldPorts(Vec<u16>),
}

/// API34 重试下发计划。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetryPlan {
    pub seq: u64,
    pub address: String,
    pub tls: bool,
    pub node_ids: Vec<i64>,
}

/// 解析合法对接地址为 `(host, port)`，遵循 api.md §10.5，不做 DNS 解析。
pub fn parse_agent_address(address: &str) -> Option<(&str, u16)> {
    if !valid_agent_address(address) {
        return None;
    }
    let (host, port_str) = address.rsplit_once(':')?;
    let port = port_str.parse::<u16>().ok().filter(|&p| p > 0)?;
    Some((host, port))
}

/// 提取对接地址中的端口号。
pub fn extract_address_port(address: &str) -> Option<u16> {
    parse_agent_address(address).map(|(_, port)| port)
}

/// 比较节点上报的对接设置与迁移目标是否一致（dev-master.md §5、api.md §10.5）：
/// 主机名不区分大小写，端口按数值比较，TLS 一致，不做 DNS 解析。
pub fn endpoints_match(
    connected_address: Option<&str>,
    connected_tls: Option<bool>,
    target_address: &str,
    target_tls: bool,
) -> bool {
    let Some(connected_address) = connected_address else {
        return false;
    };
    if connected_tls != Some(target_tls) {
        return false;
    }
    let Some((conn_host, conn_port)) = parse_agent_address(connected_address) else {
        return false;
    };
    let Some((target_host, target_port)) = parse_agent_address(target_address) else {
        return false;
    };
    if conn_port != target_port {
        return false;
    }
    if let (Some(a), Some(b)) = (
        parse_bracketed_ipv6(conn_host),
        parse_bracketed_ipv6(target_host),
    ) {
        return a == b;
    }
    conn_host.eq_ignore_ascii_case(target_host)
}

fn parse_bracketed_ipv6(host: &str) -> Option<Ipv6Addr> {
    host.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .and_then(|inner| inner.parse::<Ipv6Addr>().ok())
}

/// 读取当前迁移序号。
pub async fn current_migration_seq(database: &Database) -> Result<u64> {
    database
        .read(|connection| {
            let seq: Option<i64> = connection
                .query_row(
                    "SELECT seq FROM endpoint_migration WHERE id = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(seq.unwrap_or(0) as u64)
        })
        .await
}

/// 启动时加载面板端口与全部保留旧端口（去重且不含面板端口）。
pub async fn load_startup_ports(database: &Database) -> Result<(u16, Vec<u16>)> {
    database
        .read(|connection| {
            let settings = load_connection_settings_in_conn(connection)?;
            let mut stmt =
                connection.prepare("SELECT port FROM endpoint_old_ports ORDER BY port ASC")?;
            let rows = stmt.query_map([], |row| row.get::<_, u16>(0))?;
            let mut old_ports = Vec::new();
            for row in rows {
                let port = row?;
                if port != settings.panel_port {
                    old_ports.push(port);
                }
            }
            Ok((settings.panel_port, old_ports))
        })
        .await
}

/// 读取 API32 保存前所需的当前设置与保留旧端口列表。
pub async fn load_save_precheck(database: &Database) -> Result<SavePrecheck> {
    database
        .read(|connection| {
            let current = load_connection_settings_in_conn(connection)?;
            let mut stmt =
                connection.prepare("SELECT port FROM endpoint_old_ports ORDER BY port ASC")?;
            let mut old_ports = BTreeSet::new();
            for row in stmt.query_map([], |row| row.get::<_, u16>(0))? {
                old_ports.insert(row?);
            }
            Ok(SavePrecheck { current, old_ports })
        })
        .await
}

/// 读取 API33 连接设置与迁移状态。
pub async fn load_status(database: &Database, now_ms: i64) -> Result<ConnectionStatus> {
    database
        .read(move |connection| {
            let settings = load_connection_settings_in_conn(connection)?;
            let migration_row: Option<(i64, u16, String, bool)> = connection
                .query_row(
                    "SELECT seq, panel_port, agent_address, agent_tls
                     FROM endpoint_migration WHERE id = 1",
                    [],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get::<_, i64>(3)? != 0,
                        ))
                    },
                )
                .optional()?;

            let Some((seq, target_port, target_address, target_tls)) = migration_row else {
                return Ok(ConnectionStatus {
                    panel_port: settings.panel_port,
                    agent_address: settings.agent_address,
                    agent_tls: settings.agent_tls,
                    dispatch_timeout_secs: settings.dispatch_timeout_secs,
                    migration: None,
                });
            };

            let mut old_port_stmt =
                connection.prepare("SELECT port FROM endpoint_old_ports ORDER BY port ASC")?;
            let old_port_list: Vec<u16> = old_port_stmt
                .query_map([], |row| row.get::<_, u16>(0))?
                .collect::<rusqlite::Result<_>>()?;

            let mut node_stmt = connection.prepare(
                "SELECT m.node_id, n.name, m.done, m.dispatched_at, m.detail
                 FROM endpoint_migration_nodes m
                 INNER JOIN nodes n ON n.id = m.node_id
                 WHERE m.done = 0
                 ORDER BY m.node_id ASC",
            )?;
            let unfinished: Vec<(i64, String, Option<i64>, Option<String>)> = node_stmt
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(3)?, row.get(4)?))
                })?
                .collect::<rusqlite::Result<_>>()?;

            if unfinished.is_empty() && old_port_list.is_empty() {
                return Ok(ConnectionStatus {
                    panel_port: settings.panel_port,
                    agent_address: settings.agent_address,
                    agent_tls: settings.agent_tls,
                    dispatch_timeout_secs: settings.dispatch_timeout_secs,
                    migration: None,
                });
            }

            let mut port_counts: HashMap<u16, usize> = HashMap::new();
            if !old_port_list.is_empty() {
                let mut addr_stmt = connection.prepare(
                    "SELECT connected_address FROM nodes WHERE connected_address IS NOT NULL",
                )?;
                let addrs = addr_stmt.query_map([], |row| row.get::<_, String>(0))?;
                for addr in addrs {
                    let addr = addr?;
                    if let Some(port) = extract_address_port(&addr) {
                        *port_counts.entry(port).or_insert(0) += 1;
                    }
                }
            }

            let old_ports = old_port_list
                .into_iter()
                .map(|port| OldPortStatus {
                    port,
                    node_count: port_counts.get(&port).copied().unwrap_or(0),
                })
                .collect();

            let timeout_ms = (settings.dispatch_timeout_secs as i64).saturating_mul(1_000);
            let mut pending = Vec::new();
            for (node_id, name, dispatched_at, detail) in unfinished {
                if let Some(detail) = detail {
                    pending.push(PendingNodeStatus {
                        node_id,
                        name,
                        reason: PendingReason::ConnectFailed,
                        detail: Some(detail),
                    });
                } else {
                    let timed_out = match dispatched_at {
                        None => true,
                        Some(at) => now_ms.saturating_sub(at) >= timeout_ms,
                    };
                    if timed_out {
                        pending.push(PendingNodeStatus {
                            node_id,
                            name,
                            reason: PendingReason::NoResponse,
                            detail: None,
                        });
                    }
                }
            }

            Ok(ConnectionStatus {
                panel_port: settings.panel_port,
                agent_address: settings.agent_address,
                agent_tls: settings.agent_tls,
                dispatch_timeout_secs: settings.dispatch_timeout_secs,
                migration: Some(MigrationStatus {
                    seq: seq as u64,
                    target: ConnectionTarget {
                        panel_port: target_port,
                        agent_address: target_address,
                        agent_tls: target_tls,
                    },
                    old_ports,
                    pending,
                }),
            })
        })
        .await
}

/// 本机连接设置写入时清除迁移记录，并使旧下发结果失效。
pub(crate) fn end_migration_in_tx(
    tx: &rusqlite::Transaction<'_>,
    target: &crate::settings::ConnectionSettings,
) -> Result<()> {
    tx.execute("DELETE FROM endpoint_migration_nodes", [])?;
    tx.execute("DELETE FROM endpoint_old_ports", [])?;
    tx.execute(
        "UPDATE endpoint_migration
         SET seq = seq + 1, panel_port = ?1, agent_address = ?2, agent_tls = ?3
         WHERE id = 1",
        params![target.panel_port, target.agent_address, target.agent_tls],
    )?;
    Ok(())
}

/// API32 单事务提交：更新三项设置、`seq` 加 1、重建全部节点迁移行并更新旧端口表。
pub async fn apply_connection_settings(
    database: &Database,
    params: SaveConnectionParams,
) -> Result<ApplyConnectionPlan> {
    database
        .write(move |tx| {
            let current = load_connection_settings_in_conn(tx)?;
            let old_panel_port = current.panel_port;
            let port_changed = params.panel_port != old_panel_port;

            // 读取当前保留旧端口
            let existing_old_ports: BTreeSet<u16> = {
                let mut stmt = tx.prepare("SELECT port FROM endpoint_old_ports")?;
                let ports = stmt
                    .query_map([], |row| row.get::<_, u16>(0))?
                    .collect::<rusqlite::Result<BTreeSet<_>>>()?;
                ports
            };

            // 1. 更新三项设置
            tx.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'panel_port'",
                [json!(params.panel_port).to_string()],
            )?;
            tx.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'agent_address'",
                [json!(params.agent_address).to_string()],
            )?;
            tx.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'agent_tls'",
                [json!(params.agent_tls).to_string()],
            )?;

            // 2. 迁移序号加 1 并覆盖目标设置
            let prev_seq: i64 = tx
                .query_row(
                    "SELECT seq FROM endpoint_migration WHERE id = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);
            let next_seq = prev_seq + 1;
            tx.execute(
                "INSERT INTO endpoint_migration (id, seq, panel_port, agent_address, agent_tls, started_at)
                 VALUES (1, ?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET
                     seq = excluded.seq,
                     panel_port = excluded.panel_port,
                     agent_address = excluded.agent_address,
                     agent_tls = excluded.agent_tls,
                     started_at = excluded.started_at",
                params![
                    next_seq,
                    params.panel_port,
                    params.agent_address,
                    i64::from(params.agent_tls),
                    params.now_ms,
                ],
            )?;

            // 3. 重建全部节点的迁移行
            tx.execute("DELETE FROM endpoint_migration_nodes", [])?;
            let nodes: Vec<(i64, Option<String>, Option<bool>)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, connected_address, connected_tls FROM nodes ORDER BY id ASC",
                )?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<i64>>(2)?.map(|v| v != 0),
                        ))
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                rows
            };

            let mut pending_node_ids = Vec::new();
            {
                let mut insert = tx.prepare(
                    "INSERT INTO endpoint_migration_nodes (node_id, seq, done, dispatched_at, detail)
                     VALUES (?1, ?2, ?3, NULL, NULL)",
                )?;
                for (node_id, conn_addr, conn_tls) in nodes {
                    let done = endpoints_match(
                        conn_addr.as_deref(),
                        conn_tls,
                        &params.agent_address,
                        params.agent_tls,
                    );
                    insert.execute(params![node_id, next_seq, i64::from(done)])?;
                    if !done {
                        pending_node_ids.push(node_id);
                    }
                }
            }

            // 4. 计算旧端口表与需要关闭的端口
            let mut ports_to_close_immediately = BTreeSet::new();
            let mut port_to_close_after_dispatch = None;

            if pending_node_ids.is_empty() {
                // 无未完成节点（含零节点或全部已一致）：立即完成，清空旧端口表并关闭所有非新面板端口
                tx.execute("DELETE FROM endpoint_old_ports", [])?;
                for port in existing_old_ports {
                    if port != params.panel_port {
                        ports_to_close_immediately.insert(port);
                    }
                }
                if port_changed {
                    ports_to_close_immediately.insert(old_panel_port);
                }
            } else if port_changed {
                // 目标端口移出旧端口表（例如改回某个保留旧端口）
                tx.execute(
                    "DELETE FROM endpoint_old_ports WHERE port = ?1",
                    [params.panel_port],
                )?;

                // 更早遗留旧端口：仅保留 keep_ports 中的，其余立即关闭
                let keep_set: BTreeSet<u16> = params.keep_ports.into_iter().collect();
                for port in &existing_old_ports {
                    if *port != params.panel_port && *port != old_panel_port && !keep_set.contains(port)
                    {
                        tx.execute("DELETE FROM endpoint_old_ports WHERE port = ?1", [port])?;
                        ports_to_close_immediately.insert(*port);
                    }
                }

                // 被替换的当前端口按 old_port_mode 处理
                match params.old_port_mode {
                    Some(OldPortMode::Coexist) => {
                        tx.execute(
                            "INSERT OR REPLACE INTO endpoint_old_ports (port, opened_at) VALUES (?1, ?2)",
                            params![old_panel_port, params.now_ms],
                        )?;
                    }
                    Some(OldPortMode::SwitchNow) => {
                        tx.execute(
                            "DELETE FROM endpoint_old_ports WHERE port = ?1",
                            [old_panel_port],
                        )?;
                        ports_to_close_immediately.insert(old_panel_port);
                    }
                    Some(OldPortMode::CloseAfterDispatch) => {
                        tx.execute(
                            "DELETE FROM endpoint_old_ports WHERE port = ?1",
                            [old_panel_port],
                        )?;
                        port_to_close_after_dispatch = Some(old_panel_port);
                    }
                    None => unreachable!("端口变化时上游已校验 old_port_mode 必填"),
                }
            }

            Ok(ApplyConnectionPlan {
                seq: next_seq as u64,
                target: ConnectionTarget {
                    panel_port: params.panel_port,
                    agent_address: params.agent_address,
                    agent_tls: params.agent_tls,
                },
                pending_node_ids,
                ports_to_close_immediately: ports_to_close_immediately.into_iter().collect(),
                port_to_close_after_dispatch,
            })
        })
        .await
}

/// 记录向节点实际发出 `SwitchEndpoint` 的时刻并清空 `detail`。
pub async fn mark_dispatched(
    database: &Database,
    node_id: i64,
    seq: u64,
    dispatched_at_ms: i64,
) -> Result<bool> {
    database
        .write(move |tx| {
            let changed = tx.execute(
                "UPDATE endpoint_migration_nodes
                 SET dispatched_at = ?1, detail = NULL
                 WHERE node_id = ?2 AND seq = ?3 AND done = 0",
                params![dispatched_at_ms, node_id, seq as i64],
            )?;
            Ok(changed > 0)
        })
        .await
}

/// 关闭旧端口后，将经该端口连接且尚无结果的未完成节点 `dispatched_at` 置 NULL（按“下发无响应”列出）。
///
/// 匹配条件为：显式传入的 `connected_node_ids`（来自 `AgentHub` 该端口活跃连接）
/// 或 `nodes.connected_address` 的端口等于被关闭端口之一。
pub async fn mark_nodes_no_response_on_ports_closed(
    database: &Database,
    closed_ports: Vec<u16>,
    connected_node_ids: Vec<i64>,
) -> Result<()> {
    if closed_ports.is_empty() && connected_node_ids.is_empty() {
        return Ok(());
    }
    database
        .write(move |tx| {
            let closed_set: BTreeSet<u16> = closed_ports.into_iter().collect();
            let mut target_ids: BTreeSet<i64> = connected_node_ids.into_iter().collect();

            if !closed_set.is_empty() {
                let mut stmt = tx.prepare(
                    "SELECT m.node_id, n.connected_address
                     FROM endpoint_migration_nodes m
                     INNER JOIN nodes n ON n.id = m.node_id
                     WHERE m.done = 0 AND m.detail IS NULL AND m.dispatched_at IS NOT NULL",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
                })?;
                for row in rows {
                    let (node_id, addr) = row?;
                    if addr
                        .as_deref()
                        .and_then(extract_address_port)
                        .is_some_and(|port| closed_set.contains(&port))
                    {
                        target_ids.insert(node_id);
                    }
                }
            }

            if !target_ids.is_empty() {
                let mut update = tx.prepare(
                    "UPDATE endpoint_migration_nodes
                     SET dispatched_at = NULL
                     WHERE node_id = ?1 AND done = 0 AND detail IS NULL",
                )?;
                for node_id in target_ids {
                    update.execute([node_id])?;
                }
            }
            Ok(())
        })
        .await
}

/// 节点正式控制连接建立（`Welcome` 之后）时推进迁移状态机。
pub async fn on_node_connected(
    database: &Database,
    node_id: i64,
    connected_address: String,
    connected_tls: bool,
) -> Result<NodeConnectAction> {
    database
        .write(move |tx| {
            let Some((seq, target_address, target_tls)): Option<(i64, String, bool)> = tx
                .query_row(
                    "SELECT seq, agent_address, agent_tls FROM endpoint_migration WHERE id = 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? != 0)),
                )
                .optional()?
            else {
                return Ok(NodeConnectAction::None);
            };

            let has_unfinished: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM endpoint_migration_nodes WHERE done = 0)",
                [],
                |row| row.get(0),
            )?;
            let has_old_ports: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM endpoint_old_ports)",
                [],
                |row| row.get(0),
            )?;
            if !has_unfinished && !has_old_ports {
                return Ok(NodeConnectAction::None);
            }

            // 确认节点仍然存在（防止并发删除后插入外键失败）
            let node_exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)",
                [node_id],
                |row| row.get(0),
            )?;
            if !node_exists {
                return Ok(NodeConnectAction::None);
            }

            let matched = endpoints_match(
                Some(connected_address.as_str()),
                Some(connected_tls),
                &target_address,
                target_tls,
            );

            let existing_done: Option<bool> = tx
                .query_row(
                    "SELECT done FROM endpoint_migration_nodes WHERE node_id = ?1",
                    [node_id],
                    |row| Ok(row.get::<_, i64>(0)? != 0),
                )
                .optional()?;

            let should_dispatch = match existing_done {
                None => {
                    tx.execute(
                        "INSERT INTO endpoint_migration_nodes (node_id, seq, done, dispatched_at, detail)
                         VALUES (?1, ?2, ?3, NULL, NULL)",
                        params![node_id, seq, i64::from(matched)],
                    )?;
                    !matched
                }
                Some(false) => {
                    if matched {
                        tx.execute(
                            "UPDATE endpoint_migration_nodes
                             SET done = 1, detail = NULL
                             WHERE node_id = ?1",
                            [node_id],
                        )?;
                        false
                    } else {
                        true
                    }
                }
                Some(true) => false,
            };

            let still_unfinished: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM endpoint_migration_nodes WHERE done = 0)",
                [],
                |row| row.get(0),
            )?;
            if !still_unfinished {
                let ports = take_all_old_ports_in_tx(tx)?;
                return Ok(if ports.is_empty() {
                    NodeConnectAction::None
                } else {
                    NodeConnectAction::CloseOldPorts(ports)
                });
            }

            if should_dispatch {
                Ok(NodeConnectAction::Dispatch {
                    seq: seq as u64,
                    address: target_address,
                    tls: target_tls,
                })
            } else {
                Ok(NodeConnectAction::None)
            }
        })
        .await
}

/// 处理节点回报的 `EndpointResult`：只处理 `seq` 与该节点迁移行一致的结果；
/// 失败记 `detail`，成功不直接记完成。
pub async fn record_endpoint_result(
    database: &Database,
    node_id: i64,
    seq: u64,
    success: bool,
    error: String,
) -> Result<()> {
    if success {
        // 成功不直接记完成，完成只由经新设置连上后的 Hello 判定（dev-master.md §5）。
        return Ok(());
    }
    database
        .write(move |tx| {
            tx.execute(
                "UPDATE endpoint_migration_nodes
                 SET detail = ?1
                 WHERE node_id = ?2 AND seq = ?3 AND done = 0",
                params![error, node_id, seq as i64],
            )?;
            Ok(())
        })
        .await
}

/// 节点删除后重新判定是否不再有未完成节点；若全部完成则清空并返回需关闭的保留旧端口。
pub async fn close_old_ports_if_completed(database: &Database) -> Result<Vec<u16>> {
    database
        .write(|tx| {
            let still_unfinished: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM endpoint_migration_nodes WHERE done = 0)",
                [],
                |row| row.get(0),
            )?;
            if still_unfinished {
                return Ok(Vec::new());
            }
            take_all_old_ports_in_tx(tx)
        })
        .await
}

/// API34 重试下发：无进行中迁移返回 `Ok(None)`；否则返回本次应重新下发的未完成节点列表。
pub async fn load_retry_plan(
    database: &Database,
    node_ids: Option<Vec<i64>>,
) -> Result<Option<RetryPlan>> {
    database
        .read(move |connection| {
            let Some((seq, address, tls)): Option<(i64, String, bool)> = connection
                .query_row(
                    "SELECT seq, agent_address, agent_tls FROM endpoint_migration WHERE id = 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? != 0)),
                )
                .optional()?
            else {
                return Ok(None);
            };

            let unfinished: Vec<i64> = {
                let mut stmt = connection.prepare(
                    "SELECT node_id FROM endpoint_migration_nodes WHERE done = 0 ORDER BY node_id ASC",
                )?;
                let rows = stmt
                    .query_map([], |row| row.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<_>>()?;
                rows
            };
            let has_old_ports: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM endpoint_old_ports)",
                [],
                |row| row.get(0),
            )?;
            if unfinished.is_empty() && !has_old_ports {
                return Ok(None);
            }

            let targets = match node_ids {
                None => unfinished,
                Some(requested) => {
                    let unfinished_set: BTreeSet<i64> = unfinished.into_iter().collect();
                    let mut seen = BTreeSet::new();
                    requested
                        .into_iter()
                        .filter(|id| unfinished_set.contains(id) && seen.insert(*id))
                        .collect()
                }
            };

            Ok(Some(RetryPlan {
                seq: seq as u64,
                address,
                tls,
                node_ids: targets,
            }))
        })
        .await
}

/// API35 从旧端口表原子移除指定端口；任一端口不在保留列表中时不做任何删除并返回 `Ok(false)`。
pub async fn remove_old_ports(database: &Database, ports: Vec<u16>) -> Result<bool> {
    database
        .write(move |tx| {
            let existing: BTreeMap<u16, ()> = {
                let mut stmt = tx.prepare("SELECT port FROM endpoint_old_ports")?;
                let rows = stmt
                    .query_map([], |row| Ok((row.get::<_, u16>(0)?, ())))?
                    .collect::<rusqlite::Result<_>>()?;
                rows
            };
            if ports.iter().any(|port| !existing.contains_key(port)) {
                return Ok(false);
            }
            let mut delete = tx.prepare("DELETE FROM endpoint_old_ports WHERE port = ?1")?;
            for port in ports {
                delete.execute([port])?;
            }
            Ok(true)
        })
        .await
}

fn take_all_old_ports_in_tx(tx: &rusqlite::Transaction<'_>) -> Result<Vec<u16>> {
    let ports: Vec<u16> = {
        let mut stmt = tx.prepare("SELECT port FROM endpoint_old_ports ORDER BY port ASC")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, u16>(0))?
            .collect::<rusqlite::Result<_>>()?;
        rows
    };
    if !ports.is_empty() {
        tx.execute("DELETE FROM endpoint_old_ports", [])?;
    }
    Ok(ports)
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
                agent_address: "example.com:8008",
                agent_tls: false,
                site_name: "Test",
                admin_user: "admin",
                password: Some("adminpass"),
            },
        )
        .unwrap();
        let db = Database::open(path).unwrap();
        (dir, db)
    }

    #[test]
    fn endpoints_match_compares_host_case_insensitively_port_numerically_and_ipv6() {
        assert!(endpoints_match(
            Some("Example.COM:8008"),
            Some(false),
            "example.com:8008",
            false
        ));
        assert!(endpoints_match(
            Some("example.com:08008"),
            Some(true),
            "EXAMPLE.COM:8008",
            true
        ));
        assert!(endpoints_match(
            Some("[2001:DB8::1]:8443"),
            Some(true),
            "[2001:0db8::1]:8443",
            true
        ));
        assert!(!endpoints_match(
            Some("example.com:8008"),
            Some(true),
            "example.com:8008",
            false
        ));
        assert!(!endpoints_match(
            Some("example.com:8008"),
            Some(false),
            "example.com:8009",
            false
        ));
        assert!(!endpoints_match(
            None,
            Some(false),
            "example.com:8008",
            false
        ));
        assert!(!endpoints_match(
            Some("2001:db8::1:8443"),
            Some(true),
            "[2001:db8::1]:8443",
            true
        ));
    }

    #[tokio::test]
    async fn zero_nodes_coexist_completes_immediately() {
        let (_dir, db) = setup_db().await;
        let plan = apply_connection_settings(
            &db,
            SaveConnectionParams {
                panel_port: 8009,
                agent_address: "example.com:8009".into(),
                agent_tls: false,
                old_port_mode: Some(OldPortMode::Coexist),
                keep_ports: vec![],
                now_ms: 1_000,
            },
        )
        .await
        .unwrap();
        assert_eq!(plan.seq, 1);
        assert!(plan.pending_node_ids.is_empty());
        assert_eq!(plan.ports_to_close_immediately, vec![8008]);
        assert_eq!(plan.port_to_close_after_dispatch, None);

        let status = load_status(&db, 1_000).await.unwrap();
        assert_eq!(status.panel_port, 8009);
        assert!(status.migration.is_none());
    }

    #[tokio::test]
    async fn pending_visibility_respects_dispatch_timeout_and_connect_failed() {
        let (_dir, db) = setup_db().await;
        db.write(|tx| {
            tx.execute(
                "INSERT INTO nodes (id, uuid, owner_id, name, connected_address, connected_tls)
                 VALUES (1, '00000000-0000-4000-8000-000000000001', 1, 'node-a', 'example.com:8008', 0),
                        (2, '00000000-0000-4000-8000-000000000002', 1, 'node-b', 'example.com:8009', 0)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        let plan = apply_connection_settings(
            &db,
            SaveConnectionParams {
                panel_port: 8009,
                agent_address: "example.com:8009".into(),
                agent_tls: false,
                old_port_mode: Some(OldPortMode::Coexist),
                keep_ports: vec![],
                now_ms: 10_000,
            },
        )
        .await
        .unwrap();
        assert_eq!(plan.pending_node_ids, vec![1]);

        // 下发给节点 1 后，超时前（默认 60 秒）不列入 pending，但 migration 仍非 None
        assert!(mark_dispatched(&db, 1, plan.seq, 10_000).await.unwrap());
        let before_timeout = load_status(&db, 69_999).await.unwrap();
        let mig = before_timeout
            .migration
            .expect("未完成时 migration 非 null");
        assert!(mig.pending.is_empty());
        assert_eq!(
            mig.old_ports,
            vec![OldPortStatus {
                port: 8008,
                node_count: 1
            }]
        );

        // 超时后列为 no_response
        let after_timeout = load_status(&db, 70_000).await.unwrap();
        let mig = after_timeout.migration.unwrap();
        assert_eq!(mig.pending.len(), 1);
        assert_eq!(mig.pending[0].reason, PendingReason::NoResponse);
        assert_eq!(mig.pending[0].detail, None);

        // 旧 seq 结果忽略
        record_endpoint_result(&db, 1, 0, false, "old error".into())
            .await
            .unwrap();
        let still_no_resp = load_status(&db, 70_000).await.unwrap();
        assert_eq!(
            still_no_resp.migration.unwrap().pending[0].reason,
            PendingReason::NoResponse
        );

        // 迟到的当前 seq 失败结果照常更新为 connect_failed
        record_endpoint_result(&db, 1, plan.seq, false, "connection refused".into())
            .await
            .unwrap();
        let failed = load_status(&db, 70_001).await.unwrap();
        let pending = failed.migration.unwrap().pending;
        assert_eq!(pending[0].reason, PendingReason::ConnectFailed);
        assert_eq!(pending[0].detail.as_deref(), Some("connection refused"));
    }

    #[tokio::test]
    async fn empty_failure_detail_is_preserved_until_redispatch() {
        let (_dir, db) = setup_db().await;
        db.write(|tx| {
            tx.execute(
                "INSERT INTO nodes (id, uuid, owner_id, name, connected_address, connected_tls)
                 VALUES (1, '00000000-0000-4000-8000-000000000001', 1, 'node-a', 'example.com:8008', 0)",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let plan = apply_connection_settings(
            &db,
            SaveConnectionParams {
                panel_port: 8009,
                agent_address: "example.com:8009".into(),
                agent_tls: false,
                old_port_mode: Some(OldPortMode::Coexist),
                keep_ports: vec![],
                now_ms: 10_000,
            },
        )
        .await
        .unwrap();
        assert!(mark_dispatched(&db, 1, plan.seq, 10_000).await.unwrap());
        record_endpoint_result(&db, 1, plan.seq, false, String::new())
            .await
            .unwrap();

        let failed = load_status(&db, 10_001).await.unwrap().migration.unwrap();
        assert_eq!(failed.pending.len(), 1);
        assert_eq!(failed.pending[0].reason, PendingReason::ConnectFailed);
        assert_eq!(failed.pending[0].detail.as_deref(), Some(""));

        assert!(mark_dispatched(&db, 1, plan.seq, 20_000).await.unwrap());
        let waiting = load_status(&db, 79_999).await.unwrap().migration.unwrap();
        assert!(waiting.pending.is_empty());
        let timed_out = load_status(&db, 80_000).await.unwrap().migration.unwrap();
        assert_eq!(timed_out.pending.len(), 1);
        assert_eq!(timed_out.pending[0].reason, PendingReason::NoResponse);
        assert_eq!(timed_out.pending[0].detail, None);
    }
}
