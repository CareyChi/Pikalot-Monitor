use super::tests::{migrated_database, TEST_NODE, TEST_USER};
use super::*;
use refinery::{Migration, Runner};
use rusqlite::ToSql;

fn texts(connection: &Connection, sql: &str, values: &[&dyn ToSql]) -> Vec<String> {
    connection
        .prepare(sql)
        .unwrap()
        .query_map(values, |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn p5_schema_matches_documented_columns_keys_and_indexes() {
    let directory = tempfile::tempdir().unwrap();
    let connection = migrated_database(&directory.path().join(MAIN_DB_FILENAME));
    let tables = [
        ("notification_groups", "id:I#1 owner_id:I! name:T! created_at:I! updated_at:I!",
         "owner_id:users:id:RESTRICT", "c:owner_id"),
        ("notifications", "id:I#1 owner_id:I! name:T! url:T! method:T!='GET' content_type:T!='json' headers:T!='{}' body:T!='{}' verify_tls:I!=1 format_units:I!=0 created_at:I! updated_at:I!",
         "owner_id:users:id:RESTRICT", "c:owner_id"),
        ("notification_group_members", "group_id:I!#1 notification_id:I!#2",
         "group_id:notification_groups:id:CASCADE notification_id:notifications:id:CASCADE",
         "c:notification_id pk:group_id,notification_id"),
        ("tasks", "id:I#1 owner_id:I! name:T! type:T!='cron' schedule:T command:T! cover:T!='include' server_ids:T!='[]' notification_group_id:I notify_success:I!=0 last_run_at:I last_success:I created_at:I! updated_at:I!",
         "owner_id:users:id:RESTRICT", "c:owner_id"),
        ("alert_rules", "id:I#1 owner_id:I! name:T! rules:T! notification_group_id:I trigger_mode:T!='always' failure_task_ids:T!='[]' recover_task_ids:T!='[]' enabled:I!=1 created_at:I! updated_at:I!",
         "owner_id:users:id:RESTRICT", "c:owner_id"),
        ("alert_state", "rule_id:I!#1 node_id:I!#2 abnormal:I!=0 last_notified_at:I silence_secs:I!=0",
         "node_id:nodes:id:CASCADE rule_id:alert_rules:id:CASCADE", "c:node_id pk:rule_id,node_id"),
        ("ddns_profiles", "id:I#1 owner_id:I! name:T! provider:T!='dummy' domains:T!='[]' access_id:T access_secret:T max_retries:I!=3 enable_ipv4:I!=1 enable_ipv6:I!=0 webhook_url:T webhook_method:T webhook_content_type:T webhook_headers:T webhook_body:T created_at:I! updated_at:I!",
         "owner_id:users:id:RESTRICT", "c:owner_id"),
        ("nat_rules", "id:I#1 owner_id:I! name:T! server_id:I! local_address:T! domain:T! enabled:I!=1 created_at:I! updated_at:I!",
         "owner_id:users:id:RESTRICT", "c:owner_id c:server_id u:domain"),
        ("oauth_bindings", "provider:T!#1 external_id:T!#2 user_id:I!",
         "user_id:users:id:CASCADE", "c:user_id pk:provider,external_id"),
        ("api_tokens", "id:I#1 user_id:I! name:T! token_hash:T! scopes:T! server_ids:T!='[]' expires_at:I last_used_at:I",
         "user_id:users:id:CASCADE", "c:user_id u:token_hash"),
        ("mcp_audit", "id:I#1 created_at:I! user_id:I! token_id:I! tool:T! node_id:I args_sha256:T! args_summary:T result:T! error_code:T error_message:T duration_ms:I! ip:T!",
         "", "c:created_at"),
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
             FROM pragma_foreign_key_list(?1) ORDER BY \"from\"",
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
}

#[test]
fn p5_upgrade_preserves_v3_data_and_changes_migration_check() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(MAIN_DB_FILENAME);
    let mut connection = open_writable(&path).unwrap();
    let previous = [
        Migration::unapplied(
            "V0001__p1_core",
            include_str!("../../migrations/V0001__p1_core.sql"),
        )
        .unwrap(),
        Migration::unapplied(
            "V0002__p2_monitor",
            include_str!("../../migrations/V0002__p2_monitor.sql"),
        )
        .unwrap(),
        Migration::unapplied(
            "V0003__p3_theme",
            include_str!("../../migrations/V0003__p3_theme.sql"),
        )
        .unwrap(),
    ];
    migrations::apply(
        &mut connection,
        &[migrations::MigrationGroup::new(
            migrations::CORE_HISTORY_TABLE,
            Runner::new(&previous),
        )],
    )
    .unwrap();
    connection.execute(TEST_USER, []).unwrap();
    connection.execute(TEST_NODE, []).unwrap();
    connection
        .execute(
            "INSERT INTO settings (key, value) VALUES ('fixture', 'true'), ('language', '\"en\"')",
            [],
        )
        .unwrap();
    let before = texts(
        &connection,
        "SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name",
        &[],
    );
    assert!(migrations::check(&path, &[migrations::core()]).unwrap());
    migrations::apply(&mut connection, &[migrations::core()]).unwrap();
    assert!(!migrations::check(&path, &[migrations::core()]).unwrap());
    assert_eq!(
        connection
            .query_row(
                "SELECT max(version) FROM schema_migrations_core",
                [],
                |row| { row.get::<_, i64>(0) }
            )
            .unwrap(),
        12
    );
    assert!(texts(
        &connection,
        "SELECT value FROM settings WHERE key = 'language'",
        &[]
    )
    .is_empty());
    let after = texts(
        &connection,
        "SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name",
        &[],
    );
    let added: Vec<_> = after
        .iter()
        .filter(|name| !before.contains(name))
        .map(String::as_str)
        .collect();
    assert_eq!(
        added,
        [
            "alert_rules",
            "alert_state",
            "api_tokens",
            "ddns_profiles",
            "mcp_audit",
            "nat_rules",
            "notification_group_members",
            "notification_groups",
            "notifications",
            "oauth_bindings",
            "tasks",
        ]
    );
    assert_eq!(
        texts(&connection, "SELECT username FROM users", &[]),
        ["fixture"]
    );
    assert_eq!(
        texts(&connection, "SELECT name FROM nodes", &[]),
        ["fixture"]
    );
    assert_eq!(
        texts(
            &connection,
            "SELECT value FROM settings WHERE key = 'fixture'",
            &[]
        ),
        ["true"]
    );
}

#[test]
fn p5_resource_owners_are_restricted_and_dependent_rows_cascade() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = migrated_database(&directory.path().join(MAIN_DB_FILENAME));
    connection.execute(TEST_USER, []).unwrap();
    connection.execute(TEST_NODE, []).unwrap();
    connection
        .execute_batch(
            "INSERT INTO users (username, password_hash, role, agent_secret)
                VALUES ('account', 'fixture-hash', 'member', '11111111111111111111111111111111');
             INSERT INTO notification_groups (owner_id, name, created_at, updated_at)
                VALUES (1, 'group', 0, 0);
             INSERT INTO notifications (owner_id, name, url, created_at, updated_at)
                VALUES (1, 'notify', 'https://example.com/hook', 0, 0);
             INSERT INTO notification_group_members VALUES (1, 1);
             INSERT INTO tasks (owner_id, name, type, command, created_at, updated_at)
                VALUES (1, 'task', 'trigger', 'echo fixture', 0, 0);
             INSERT INTO alert_rules (owner_id, name, rules, created_at, updated_at)
                VALUES (1, 'rule', '[]', 0, 0);
             INSERT INTO alert_state (rule_id, node_id) VALUES (1, 1);
             INSERT INTO ddns_profiles (owner_id, name, created_at, updated_at)
                VALUES (1, 'ddns', 0, 0);
             INSERT INTO nat_rules (owner_id, name, server_id, local_address, domain, created_at, updated_at)
                VALUES (1, 'nat', 1, '127.0.0.1:8080', 'fixture.example.com', 0, 0);
             INSERT INTO oauth_bindings VALUES ('mock', 'external-account', 2);
             INSERT INTO api_tokens (user_id, name, token_hash, scopes)
                VALUES (2, 'token', 'fixture-token-hash', '[\"inventory:read\"]');
             INSERT INTO sessions VALUES ('fixture-session-hash', 2, 'fixture-csrf', '192.0.2.1', 100);
             INSERT INTO mcp_audit (created_at, user_id, token_id, tool, node_id, args_sha256, result, duration_ms, ip)
                VALUES (0, 2, 1, 'server.get', 1, 'fixture-args-hash', 'ok', 1, '192.0.2.1');",
        )
        .unwrap();
    let tx = connection.transaction().unwrap();
    assert!(tx.execute("DELETE FROM users WHERE id = 1", []).is_err());
    tx.execute("DELETE FROM nodes WHERE id = 1", []).unwrap();
    assert_eq!(
        tx.query_row("SELECT count(*) FROM alert_state", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        tx.query_row("SELECT server_id FROM nat_rules WHERE id = 1", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap(),
        1
    );
    tx.execute("DELETE FROM users WHERE id = 2", []).unwrap();
    for table in ["oauth_bindings", "api_tokens", "sessions"] {
        assert_eq!(
            tx.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "{table}"
        );
    }
    assert_eq!(
        tx.query_row("SELECT count(*) FROM mcp_audit", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    tx.execute("DELETE FROM notifications WHERE id = 1", [])
        .unwrap();
    assert_eq!(
        tx.query_row(
            "SELECT count(*) FROM notification_group_members",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    tx.execute(
        "INSERT INTO notifications (owner_id, name, url, created_at, updated_at) VALUES (1, 'next', 'https://example.com/hook', 0, 0)",
        [],
    ).unwrap();
    let notification_id = tx.last_insert_rowid();
    assert!(notification_id > 1);
    tx.execute(
        "INSERT INTO notification_group_members VALUES (1, ?1)",
        [notification_id],
    )
    .unwrap();
    tx.execute("DELETE FROM notification_groups WHERE id = 1", [])
        .unwrap();
    assert_eq!(
        tx.query_row(
            "SELECT count(*) FROM notification_group_members",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    tx.execute(
        "INSERT INTO nodes (uuid, owner_id, name) VALUES ('00000000-0000-4000-8000-000000000002', 1, 'next')",
        [],
    ).unwrap();
    let node_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO alert_state (rule_id, node_id) VALUES (1, ?1)",
        [node_id],
    )
    .unwrap();
    tx.execute("DELETE FROM alert_rules WHERE id = 1", [])
        .unwrap();
    assert_eq!(
        tx.query_row("SELECT count(*) FROM alert_state", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    tx.commit().unwrap();
}

#[test]
fn p5_constraints_reject_invalid_schedule_values_and_duplicate_nat_hosts() {
    let directory = tempfile::tempdir().unwrap();
    let connection = migrated_database(&directory.path().join(MAIN_DB_FILENAME));
    connection.execute(TEST_USER, []).unwrap();
    for values in [
        "'cron', NULL, 'include'",
        "'cron', '* * * * * *', 'alert_node'",
        "'trigger', '* * * * * *', 'include'",
    ] {
        let sql = format!(
            "INSERT INTO tasks (owner_id, name, type, schedule, cover, command, created_at, updated_at)
             VALUES (1, 'invalid', {values}, 'echo fixture', 0, 0)"
        );
        assert!(connection.execute(&sql, []).is_err());
    }
    connection
        .execute(
            "INSERT INTO nat_rules (owner_id, name, server_id, local_address, domain, created_at, updated_at)
             VALUES (1, 'first', 1, '127.0.0.1:8080', 'fixture.example.com', 0, 0)",
            [],
        )
        .unwrap();
    assert!(connection
        .execute(
            "INSERT INTO nat_rules (owner_id, name, server_id, local_address, domain, created_at, updated_at)
             VALUES (1, 'duplicate', 1, '127.0.0.1:8081', 'FIXTURE.EXAMPLE.COM', 0, 0)",
            [],
        )
        .is_err());
    assert!(connection
        .execute(
            "INSERT INTO ddns_profiles (owner_id, name, max_retries, created_at, updated_at)
             VALUES (1, 'invalid', 0, 0, 0)",
            [],
        )
        .is_err());
}
