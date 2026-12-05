use super::*;
use refinery::{Migration, Runner};
use rusqlite::{params, ToSql};

pub(super) const TEST_USER: &str = "INSERT INTO users (username, password_hash, role, agent_secret)
    VALUES ('fixture', 'fixture-hash', 'member', '00000000000000000000000000000000')";
pub(super) const TEST_NODE: &str =
    "INSERT INTO nodes (uuid, owner_id, name) VALUES ('00000000-0000-4000-8000-000000000001', 1, 'fixture')";

fn texts(connection: &Connection, sql: &str, params: &[&dyn ToSql]) -> Vec<String> {
    connection
        .prepare(sql)
        .unwrap()
        .query_map(params, |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

pub(super) fn migrated_database(path: &Path) -> Connection {
    let mut connection = open_writable(path).unwrap();
    migrations::apply(&mut connection, &[migrations::core()]).unwrap();
    connection
}

fn p1_group() -> migrations::MigrationGroup {
    let p1 = Migration::unapplied(
        "V0001__p1_core",
        include_str!("../../migrations/V0001__p1_core.sql"),
    )
    .unwrap();
    migrations::MigrationGroup::new(migrations::CORE_HISTORY_TABLE, Runner::new(&[p1]))
}

#[test]
fn p1_schema_matches_documented_columns_keys_and_indexes() {
    let directory = tempfile::tempdir().unwrap();
    let connection = migrated_database(&directory.path().join(MAIN_DB_FILENAME));
    assert_eq!(texts(
        &connection,
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        &[],
    ), [
        "alert_rules", "alert_state", "api_tokens", "ddns_profiles",
        "endpoint_migration", "endpoint_migration_nodes", "endpoint_old_ports",
        "mcp_audit", "nat_rules",
        "node_geo", "nodes", "notification_group_members", "notification_groups",
        "notifications", "oauth_bindings", "probe_records", "schema_migrations_core",
        "service_certificates", "services", "sessions", "settings", "tasks", "themes", "transfer_baselines",
        "transfer_records", "users", "waf_records",
    ]);

    // 列定义摘要依次标出类型、NOT NULL、主键顺序和有声明的默认值。
    let tables = [
        ("users", "id:I#1 username:T! password_hash:T! role:T! reject_password:I!=0 agent_secret:T! last_login_at:I",
         "", "u:agent_secret u:username"),
        ("sessions", "token_hash:T!#1 user_id:I! csrf_token:T! ip:T! expires_at:I!",
         "user_id:users:id:CASCADE", "c:expires_at c:user_id pk:token_hash"),
        ("nodes", "id:I#1 uuid:T! owner_id:I! name:T! weight:I!=0 hidden_for_guest:I!=0 private_note:T!='' public_note:T!='' region_manual:T enable_ddns:I!=0 ddns_profile_ids:T!='[]' ddns_domain_override:T host_info:T supports_terminal:I!=0 supports_large_packet:I!=0 ipv4:T ipv6:T use_ipv6_for_region:I!=0 agent_version:T protocol_version:I connected_address:T connected_tls:I force_update_disabled:I!=0 remote_uninstall_disabled:I!=0 update_error:T uninstall_pending:I!=0 uninstall_error:T uninstall_request_id:I last_seen_at:I last_metrics:T update_channel:T!='default' auto_update_mode:T!='default'",
         "owner_id:users:id:RESTRICT", "c:owner_id u:uuid"),
        ("node_geo", "node_id:I#1 region:T ip:T! checked_at:I!",
         "node_id:nodes:id:CASCADE", ""),
        ("settings", "key:T!#1 value:T!", "", "pk:key"),
        ("endpoint_migration", "id:I#1 seq:I! panel_port:I! agent_address:T! agent_tls:I! started_at:I!",
         "", ""),
        ("endpoint_migration_nodes", "node_id:I#1 seq:I! done:I!=0 dispatched_at:I detail:T",
         "node_id:nodes:id:CASCADE", ""),
        ("endpoint_old_ports", "port:I#1 opened_at:I!", "", ""),
        ("transfer_records", "node_id:I!#1 ts:I!#2 rx_bytes:I!=0 tx_bytes:I!=0",
         "node_id:nodes:id:CASCADE", "pk:node_id,ts"),
        ("transfer_baselines", "node_id:I#1 boot_time:I! rx_total:I! tx_total:I!",
         "node_id:nodes:id:CASCADE", ""),
        ("waf_records", "ip:T!#1 blocked_at:I!",
         "", "pk:ip"),
        ("services", "id:I#1 owner_id:I! name:T! weight:I!=0 type:T!='http' target:T! interval_secs:I!=30 probe_mode:T packet_size:I cover:T!='exclude' server_ids:T!='[]' hidden_for_guest:I!=0 notification_group_id:I notify_failure:I!=0 notify_latency:I!=0 enable_trigger_tasks:I!=0 max_latency_ms:I!=0 min_latency_ms:I!=0 failure_task_ids:T!='[]' recover_task_ids:T!='[]' created_at:I! updated_at:I! operator:T!='other' ip_family:T!='ipv4' use_default_interval:I!=0",
         "owner_id:users:id:RESTRICT", "c:owner_id"),
        ("service_certificates", "service_id:I#1 not_after:I! issuer:T! sha256:T! updated_at:I!",
         "service_id:services:id:CASCADE", ""),
        ("probe_records", "node_id:I!#1 ts:I!#2 service_id:I!#3 latency_ms:R! packet_loss:R",
         "", "c:service_id pk:node_id,ts,service_id"),
    ];
    for (table, columns, foreign_keys, indexes) in tables {
        let actual_columns = texts(
            &connection,
            "SELECT name || ':' || substr(type, 1, 1)
                    || CASE WHEN \"notnull\" THEN '!' ELSE '' END
                    || CASE WHEN pk > 0 THEN '#' || pk ELSE '' END
                    || coalesce('=' || dflt_value, '')
             FROM pragma_table_info(?1) ORDER BY cid",
            &[&table],
        );
        assert_eq!(actual_columns.join(" "), columns, "{table}");
        let actual_foreign_keys = texts(
            &connection,
            "SELECT \"from\" || ':' || \"table\" || ':' || \"to\" || ':' || on_delete
             FROM pragma_foreign_key_list(?1) ORDER BY id, seq",
            &[&table],
        );
        assert_eq!(actual_foreign_keys.join(" "), foreign_keys, "{table}");
        let actual_indexes = texts(
            &connection,
            "SELECT origin || ':' || (
                SELECT group_concat(name, ',' ORDER BY seqno) FROM pragma_index_info(indexes.name)
             ) FROM pragma_index_list(?1) AS indexes ORDER BY 1",
            &[&table],
        );
        assert_eq!(actual_indexes.join(" "), indexes, "{table}");
    }
    assert_eq!(
        texts(
            &connection,
            "SELECT name FROM sqlite_schema WHERE type = 'table'
            AND sql LIKE '%AUTOINCREMENT%' ORDER BY name",
            &[]
        ),
        [
            "alert_rules",
            "api_tokens",
            "ddns_profiles",
            "nat_rules",
            "nodes",
            "notification_groups",
            "notifications",
            "services",
            "tasks",
            "users",
        ]
    );
    assert_eq!(
        texts(
            &connection,
            "SELECT name FROM pragma_table_list WHERE wr ORDER BY name",
            &[]
        ),
        ["probe_records", "transfer_records"]
    );
}

#[test]
fn p2_migration_upgrades_p1_data_and_creates_monitor_tables() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(MAIN_DB_FILENAME);
    let mut connection = open_writable(&path).unwrap();
    migrations::apply(&mut connection, &[p1_group()]).unwrap();
    connection.execute(TEST_USER, []).unwrap();
    connection.execute(TEST_NODE, []).unwrap();
    connection
        .execute(
            "INSERT INTO settings (key, value) VALUES ('fixture', 'true')",
            [],
        )
        .unwrap();

    migrations::apply(&mut connection, &[migrations::core()]).unwrap();

    let username: String = connection
        .query_row("SELECT username FROM users WHERE id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(username, "fixture");
    assert_eq!(
        connection
            .query_row("SELECT name FROM nodes WHERE id = 1", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        "fixture"
    );
    assert_eq!(
        texts(
            &connection,
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name IN
             ('services', 'service_certificates', 'probe_records') ORDER BY name",
            &[],
        ),
        ["probe_records", "service_certificates", "services"]
    );
    assert_eq!(
        texts(
            &connection,
            "SELECT name FROM sqlite_schema WHERE type = 'index' AND name = 'idx_probe_service'",
            &[],
        ),
        ["idx_probe_service"]
    );
    assert!(!migrations::check(&path, &[migrations::core()]).unwrap());
}

#[test]
fn p2_constraints_and_service_deletion_match_documented_behavior() {
    let directory = tempfile::tempdir().unwrap();
    let connection = migrated_database(&directory.path().join(MAIN_DB_FILENAME));
    connection.execute(TEST_USER, []).unwrap();

    let base = "INSERT INTO services (owner_id, name, target, created_at, updated_at)
                VALUES (1, 'fixture', 'example.com', 0, 0)";
    connection.execute(base, []).unwrap();
    connection
        .execute(
            "INSERT INTO services
                (owner_id, name, type, target, interval_secs, probe_mode, packet_size, created_at, updated_at)
             VALUES (1, 'tcp fixture', 'tcp', 'example.com:443', 1, 'large', 1400, 0, 0)",
            [],
        )
        .unwrap();

    for sql in [
        "INSERT INTO services (owner_id, name, type, target, probe_mode, created_at, updated_at)
         VALUES (1, 'invalid mode', 'http', 'example.com', 'small', 0, 0)",
        "INSERT INTO services (owner_id, name, type, target, created_at, updated_at)
         VALUES (1, 'missing mode', 'tcp', 'example.com:443', 0, 0)",
        "INSERT INTO services (owner_id, name, target, interval_secs, created_at, updated_at)
         VALUES (1, 'invalid interval', 'example.com', 0, 0, 0)",
        "INSERT INTO services (owner_id, name, target, packet_size, created_at, updated_at)
         VALUES (1, 'small packet', 'example.com', 39, 0, 0)",
        "INSERT INTO services (owner_id, name, target, packet_size, created_at, updated_at)
         VALUES (1, 'large packet', 'example.com', 1401, 0, 0)",
    ] {
        assert!(connection.execute(sql, []).is_err(), "{sql}");
    }

    connection
        .execute(
            "INSERT INTO service_certificates (service_id, not_after, issuer, sha256, updated_at)
             VALUES (1, 0, 'fixture issuer', 'fixture fingerprint', 0)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO probe_records (node_id, ts, service_id, latency_ms)
             VALUES (1, 0, 1, 12.5)",
            [],
        )
        .unwrap();
    connection
        .execute("DELETE FROM services WHERE id = 1", [])
        .unwrap();
    let certificate_count: i64 = connection
        .query_row("SELECT count(*) FROM service_certificates", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(certificate_count, 0);
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM probe_records", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn p1_queries_search_the_required_indexes() {
    let directory = tempfile::tempdir().unwrap();
    let connection = migrated_database(&directory.path().join(MAIN_DB_FILENAME));
    for (sql, values, index) in [
        (
            "SELECT id FROM nodes WHERE owner_id = ?",
            &[&1 as &dyn ToSql][..],
            "idx_nodes_owner_id",
        ),
        (
            "SELECT node_id, ts FROM transfer_records WHERE node_id = ? AND ts >= ? AND ts < ?",
            &[&1 as &dyn ToSql, &0, &1][..],
            "PRIMARY KEY",
        ),
        (
            "SELECT token_hash FROM sessions WHERE user_id = ?",
            &[&1 as &dyn ToSql][..],
            "idx_sessions_user_id",
        ),
    ] {
        let plan = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(values, |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|step| step.contains("SEARCH") && step.contains(index)),
            "{plan:?}"
        );
        assert!(!plan.iter().any(|step| step.contains("SCAN")), "{plan:?}");
    }
}

#[test]
fn node_deletion_cascades_inside_the_write_transaction_and_readers_are_read_only() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(MAIN_DB_FILENAME);
    drop(migrated_database(&path));
    let database = Database::open(path).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            database
                .write(|transaction| {
                    transaction.execute(TEST_USER, [])?;
                    transaction.execute(TEST_NODE, [])?;
                    transaction.execute_batch(
                        "INSERT INTO node_geo VALUES (1, NULL, '192.0.2.1', 0);
                 INSERT INTO transfer_baselines VALUES (1, 0, 0, 0);
                 INSERT INTO transfer_records (node_id, ts) VALUES (1, 0);
                 INSERT INTO endpoint_migration_nodes (node_id, seq) VALUES (1, 1);",
                    )?;
                    assert!(transaction
                        .execute("DELETE FROM users WHERE id = 1", [])
                        .is_err());
                    transaction.execute("DELETE FROM nodes WHERE id = 1", [])?;
                    for table in [
                        "node_geo",
                        "transfer_baselines",
                        "transfer_records",
                        "endpoint_migration_nodes",
                    ] {
                        let count = transaction.query_row(
                            &format!("SELECT count(*) FROM {table}"),
                            [],
                            |row| row.get::<_, i64>(0),
                        )?;
                        assert_eq!(count, 0, "{table}");
                    }
                    Ok(())
                })
                .await
                .unwrap();
            let invalid = database
                .write(|transaction| {
                    transaction.execute(TEST_NODE, [])?;
                    transaction
                        .execute("INSERT INTO transfer_baselines VALUES (999, 0, 0, 0)", [])?;
                    Ok(())
                })
                .await;
            assert!(invalid.is_err());
            database
                .read(|connection| {
                    assert!(connection
                        .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, bool>(0))?);
                    assert_eq!(
                        connection.query_row("SELECT count(*) FROM nodes", [], |row| row
                            .get::<_, i64>(0))?,
                        0
                    );
                    assert!(connection
                        .execute(
                            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                            params!["fixture", "true"]
                        )
                        .is_err());
                    Ok(())
                })
                .await
                .unwrap();
            database.close().await.unwrap();
        });
}
