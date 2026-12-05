use pikalot_core::storage::{open_read_only, open_writable, MAIN_DB_FILENAME};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(config: &Path, command: &str, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pikalot-master"))
        .arg(command)
        .arg("--config")
        .arg(config)
        .args(extra)
        .env("NO_PROXY", "*")
        .env("no_proxy", "*")
        .output()
        .unwrap()
}
fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn config(dir: &Path, history: Option<&Path>) -> std::path::PathBuf {
    let path = dir.join("master.toml");
    let mut value = format!(
        "data_dir = {}\n",
        serde_json::to_string(dir.to_str().unwrap()).unwrap()
    );
    if let Some(history) = history {
        value += &format!(
            "history_db_path = {}\n",
            serde_json::to_string(history.to_str().unwrap()).unwrap()
        );
    }
    fs::write(&path, value).unwrap();
    path
}
#[test]
fn p5_cli_check_lists_each_pending_database_without_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(MAIN_DB_FILENAME);
    let history = dir.path().join("history.db");
    let config = config(dir.path(), Some(&history));
    let first = invoke(&config, "migrate", &["--check"]);
    success(&first);
    let lines = String::from_utf8(first.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(
        lines,
        vec![main.display().to_string(), history.display().to_string()]
    );
    assert!(!main.exists());
    assert!(!history.exists());
    success(&invoke(&config, "migrate", &[]));
    let after = invoke(&config, "migrate", &["--check"]);
    success(&after);
    assert!(after.stdout.is_empty());
    let connection = open_read_only(&main).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT max(version) FROM schema_migrations_core", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        13
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='node_metrics'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    let connection = open_read_only(&history).unwrap();
    assert_eq!(
        connection
            .query_row(
                "SELECT max(version) FROM schema_migrations_history",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}
#[test]
fn p5_cli_upgrade_from_v3_preserves_old_schema_and_reports_only_main() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(MAIN_DB_FILENAME);
    let config = config(dir.path(), None);
    success(&invoke(&config, "migrate", &[]));
    {
        let connection = open_writable(&main).unwrap();
        for table in [
            "notification_group_members",
            "alert_state",
            "notifications",
            "notification_groups",
            "tasks",
            "alert_rules",
            "ddns_profiles",
            "nat_rules",
            "oauth_bindings",
            "api_tokens",
            "mcp_audit",
        ] {
            connection
                .execute_batch(&format!("DROP TABLE {table};"))
                .unwrap();
        }
        connection.execute_batch("DROP TABLE waf_records;").unwrap();
        let (_, legacy_waf) = include_str!("../../core/migrations/V0001__p1_core.sql")
            .split_once("CREATE TABLE waf_records")
            .unwrap();
        connection
            .execute_batch(&format!("CREATE TABLE waf_records{legacy_waf}"))
            .unwrap();
        connection
            .execute("DELETE FROM schema_migrations_core WHERE version>=4", [])
            .unwrap();
        connection.execute_batch("ALTER TABLE nodes DROP COLUMN auto_update_mode; ALTER TABLE nodes DROP COLUMN update_channel; ALTER TABLE services DROP COLUMN use_default_interval; ALTER TABLE services DROP COLUMN operator; ALTER TABLE services DROP COLUMN ip_family; ALTER TABLE probe_records DROP COLUMN packet_loss;").unwrap();
        connection.execute("INSERT INTO users(id,username,password_hash,role,agent_secret) VALUES(1,'fixture','fixture','admin','fake')",[]).unwrap();
    }
    let before = invoke(&config, "migrate", &["--check"]);
    success(&before);
    assert_eq!(
        String::from_utf8(before.stdout).unwrap().trim(),
        main.display().to_string()
    );
    success(&invoke(&config, "migrate", &[]));
    let after = invoke(&config, "migrate", &["--check"]);
    success(&after);
    assert!(after.stdout.is_empty());
    let connection = open_read_only(&main).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT username FROM users WHERE id=1", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "fixture"
    );
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM api_tokens", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn implicit_history_creation_is_compatible_with_legacy_upgrade_manager() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(MAIN_DB_FILENAME);
    let history = dir.path().join("history.db");
    let config_path = config(dir.path(), None);
    success(&invoke(&config_path, "migrate", &[]));
    fs::remove_file(&history).unwrap();
    {
        let connection = open_writable(&main).unwrap();
        connection
            .execute("DELETE FROM schema_migrations_core WHERE version >= 8", [])
            .unwrap();
        connection
            .execute_batch("ALTER TABLE nodes DROP COLUMN auto_update_mode; ALTER TABLE nodes DROP COLUMN update_channel; ALTER TABLE services DROP COLUMN use_default_interval;")
            .unwrap();
    }

    let check = invoke(&config_path, "migrate", &["--check"]);
    success(&check);
    assert_eq!(
        String::from_utf8(check.stdout).unwrap().trim(),
        main.display().to_string()
    );
    assert!(!history.exists());

    success(&invoke(&config_path, "migrate", &[]));
    assert!(history.is_file());
    let check = invoke(&config_path, "migrate", &["--check"]);
    success(&check);
    assert!(check.stdout.is_empty());
}

#[test]
fn existing_implicit_history_with_pending_migration_is_reported_for_backup() {
    let dir = tempfile::tempdir().unwrap();
    let history = dir.path().join("history.db");
    let config_path = config(dir.path(), None);
    success(&invoke(&config_path, "migrate", &[]));
    {
        let connection = open_writable(&history).unwrap();
        connection
            .execute_batch("DROP TABLE node_metrics; DROP TABLE schema_migrations_history;")
            .unwrap();
    }
    let check = invoke(&config_path, "migrate", &["--check"]);
    success(&check);
    assert_eq!(
        String::from_utf8(check.stdout).unwrap().trim(),
        history.display().to_string()
    );
}

#[test]
fn p5_cli_init_migrates_history_and_serve_rejects_invalid_history_before_listening() {
    let dir = tempfile::tempdir().unwrap();
    let history = dir.path().join("history.db");
    let config = config(dir.path(), Some(&history));
    let password = dir.path().join("password");
    fs::write(&password, "fake-password").unwrap();
    success(&invoke(
        &config,
        "init",
        &[
            "--agent-address",
            "localhost:8008",
            "--admin-password-file",
            password.to_str().unwrap(),
        ],
    ));
    let check = invoke(&config, "migrate", &["--check"]);
    success(&check);
    assert!(check.stdout.is_empty());
    fs::write(&history, b"invalid history database").unwrap();
    let serve = invoke(&config, "serve", &[]);
    assert!(!serve.status.success());
    let stderr = String::from_utf8(serve.stderr).unwrap();
    assert!(stderr.contains("not a database"), "{stderr}");
    assert!(!stderr.contains("面板开始监听"), "{stderr}");
}
#[test]
fn p5_cli_rejects_same_database_and_defaults_to_history_in_data_directory() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(MAIN_DB_FILENAME);
    let config_path = config(dir.path(), Some(&main));
    let result = invoke(&config_path, "migrate", &[]);
    assert!(!result.status.success());
    assert!(!main.exists());
    let config_path = config(dir.path(), None);
    success(&invoke(&config_path, "migrate", &[]));
    assert!(dir.path().join("history.db").is_file());
}

#[test]
fn p5_cli_rejects_existing_history_hard_link_before_migration() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(MAIN_DB_FILENAME);
    let config_path = config(dir.path(), None);
    success(&invoke(&config_path, "migrate", &[]));
    let history = dir.path().join("linked-history.db");
    fs::hard_link(&main, &history).unwrap();
    let config_path = config(dir.path(), Some(&history));
    for arguments in [vec![], vec!["--check"]] {
        let output = invoke(&config_path, "migrate", &arguments);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("资源历史库不能与主库使用同一文件")
        );
    }
    let connection = open_read_only(&main).unwrap();
    assert_eq!(
        connection.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('node_metrics','schema_migrations_history')",
            [], |row| row.get::<_, i64>(0)
        ).unwrap(),
        0
    );
}

#[cfg(windows)]
#[test]
fn p5_cli_rejects_missing_case_alias_for_init_and_migrate_without_creating_database() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(MAIN_DB_FILENAME);
    let history = dir.path().join(MAIN_DB_FILENAME.to_ascii_uppercase());
    let config_path = config(dir.path(), Some(&history));
    for (command, arguments) in [
        ("migrate", vec![]),
        ("init", vec!["--agent-address", "localhost:8008"]),
    ] {
        let output = invoke(&config_path, command, &arguments);
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("资源历史库不能与主库使用同一文件")
        );
        assert!(!main.exists());
        assert!(!history.exists());
    }
}
