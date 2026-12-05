#[path = "../../../../script/github.rs"]
mod github;
#[path = "../../../../script/manager.rs"]
mod manager;
#[cfg(test)]
mod oauth_config_tests;
pub mod service;

use ipnet::IpNet;
use pikalot_core::{
    history,
    settings::set_connection,
    storage::{
        initialize, migrations, open_read_only, open_writable, InitOptions, MAIN_DB_FILENAME,
    },
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

pub const PANEL_VERSION: &str = env!("PANEL_VERSION");

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    data_dir: String,
    channel: String,
    live_interval_secs: u64,
    avg_ping_count: u64,
    trusted_proxies: Vec<IpNet>,
    history_db_path: String,
    log_level: String,
    oauth2: BTreeMap<String, toml::Table>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            data_dir: "/var/lib/pikalot/master".into(),
            channel: "stable".into(),
            live_interval_secs: 3,
            avg_ping_count: 2,
            trusted_proxies: ["127.0.0.0/8", "::1/128"]
                .map(|cidr| cidr.parse().unwrap())
                .into(),
            history_db_path: String::new(),
            log_level: "info".into(),
            oauth2: BTreeMap::new(),
        }
    }
}
impl Config {
    fn history_path(&self, main: &Path) -> Result<Option<PathBuf>, String> {
        let path = if self.history_db_path.is_empty() {
            main.with_file_name("history.db")
        } else {
            PathBuf::from(&self.history_db_path)
        };
        history::validate_path(main, &path).map_err(|error| error.to_string())?;
        Ok(Some(path))
    }

    fn parse(input: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(input).map_err(|_| "配置解析失败")?;
        if config.data_dir.is_empty()
            || !matches!(config.channel.as_str(), "stable" | "dev")
            || config.live_interval_secs == 0
            || config.avg_ping_count == 0
            || !matches!(
                config.log_level.as_str(),
                "error" | "warn" | "info" | "debug" | "trace"
            )
        {
            return Err("配置值无效".into());
        }
        service::oauth::validate_config(&config.oauth2).map_err(|_| "OAuth2 提供方配置无效")?;
        Ok(config)
    }
}
fn run(args: &[String]) -> Result<(), String> {
    if args == ["--version"] {
        println!(
            "主控版本: {}\n网页版本: {}\n协议版本: {}",
            PANEL_VERSION,
            env!("WEB_VERSION"),
            env!("PROTOCOL_VERSION")
        );
        return Ok(());
    }
    let command = args.first().ok_or("缺少子命令")?.as_str();
    if !matches!(
        command,
        "serve"
            | "init"
            | "migrate"
            | "set-connection"
            | "panel-port"
            | "reset-admin"
            | "update-channel"
            | "github-mirrors"
    ) {
        return Err("未知子命令".into());
    }
    let mut values = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut index = 1;
    while index < args.len() {
        let option = args[index].as_str();
        if !seen.insert(option) {
            return Err(format!("重复参数: {option}"));
        }
        let takes_value = match (command, option) {
            (_, "--config") => true,
            ("set-connection", "--port" | "--agent-address") => true,
            ("set-connection", "--agent-tls" | "--no-agent-tls") => false,
            (
                "init",
                "--port"
                | "--agent-address"
                | "--site-name"
                | "--admin-user"
                | "--admin-password-file",
            ) => true,
            ("reset-admin", "--admin-user") | ("update-channel", "--channel") => true,
            ("reset-admin", "--admin-password-stdin") => false,
            ("init", "--agent-tls") | ("migrate", "--check") => false,
            _ => return Err(format!("未知参数: {option}")),
        };
        if takes_value {
            index += 1;
            let value = args
                .get(index)
                .filter(|v| !v.starts_with("--"))
                .ok_or_else(|| format!("参数缺少值: {option}"))?;
            values.insert(option, value.as_str());
        }
        index += 1;
    }
    let path = values.get("--config").ok_or("缺少 --config")?;
    if command == "init" && !values.contains_key("--agent-address") {
        return Err("init 缺少 --agent-address".into());
    }
    let agent_tls = match (
        seen.contains("--agent-tls"),
        seen.contains("--no-agent-tls"),
    ) {
        (true, true) => return Err("--agent-tls 与 --no-agent-tls 互斥".into()),
        (true, false) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    };
    let port = values
        .get("--port")
        .map(|value| value.parse::<u16>())
        .transpose()
        .map_err(|_| "端口无效")?;
    let agent_address = values.get("--agent-address").copied();
    if command == "set-connection"
        && port.is_none()
        && agent_address.is_none()
        && agent_tls.is_none()
    {
        return Err("set-connection 至少需要一项连接设置".into());
    }
    let content = fs::read_to_string(path).map_err(|e| format!("读取配置失败: {e}"))?;
    let config = Config::parse(&content)?;
    let database = PathBuf::from(&config.data_dir).join(MAIN_DB_FILENAME);
    match command {
        "init" => {
            let password = values
                .get("--admin-password-file")
                .map(fs::read_to_string)
                .transpose()
                .map_err(|error| format!("读取管理员口令文件失败: {error}"))?;
            let options = InitOptions {
                panel_port: port.unwrap_or(8008),
                agent_address: values["--agent-address"],
                agent_tls: seen.contains("--agent-tls"),
                site_name: values
                    .get("--site-name")
                    .copied()
                    .unwrap_or("Pikalot Monitor"),
                admin_user: values.get("--admin-user").copied().unwrap_or("admin"),
                password: password.as_deref().map(password_from_file),
            };
            if let Some(history_path) = config.history_path(&database)? {
                let migrate = || -> pikalot_core::storage::Result<()> {
                    migrations::apply(
                        &mut open_writable(&database)?,
                        &service::extensions::migration_groups(),
                    )?;
                    history::validate_path(&database, &history_path)?;
                    history::migrate(&history_path)
                };
                migrate().map_err(|error| format!("初始化历史库失败: {error}"))?;
            }
            if let Some(generated) =
                initialize(&database, &service::extensions::migration_groups(), options)
                    .map_err(|error| format!("初始化失败: {error}"))?
            {
                println!("管理员口令: {generated}");
            }
            Ok(())
        }
        "migrate" => {
            let groups = service::extensions::migration_groups();
            let history_path = config.history_path(&database)?;
            let migrate = || -> pikalot_core::storage::Result<()> {
                if seen.contains("--check") {
                    if migrations::check(&database, &groups)? {
                        println!("{}", database.display());
                    }
                    if let Some(path) = &history_path {
                        // 新建默认历史库无需备份，旧版升级脚本也不认识该隐式路径。
                        // 已存在的默认库和显式配置的历史库仍纳入迁移检查。
                        if (!config.history_db_path.is_empty() || path.try_exists()?)
                            && history::check(path)?
                        {
                            println!("{}", path.display());
                        }
                    }
                    return Ok(());
                }
                migrations::apply(&mut open_writable(&database)?, &groups)?;
                if let Some(path) = &history_path {
                    history::validate_path(&database, path)?;
                    history::migrate(path)?;
                }
                Ok(())
            };
            migrate().map_err(|error| format!("数据库迁移失败: {error}"))
        }
        "serve" => service::run(config, database).map_err(|error| error.to_string()),
        "set-connection" => set_connection(&database, port, agent_address, agent_tls)
            .map_err(|error| format!("修改连接设置失败: {error}")),
        "reset-admin" => {
            use std::io::Read;
            let mut password = String::new();
            let password = if seen.contains("--admin-password-stdin") {
                std::io::stdin()
                    .read_to_string(&mut password)
                    .map_err(|error| format!("读取新密码失败: {error}"))?;
                Some(password.as_str())
            } else {
                None
            };
            pikalot_core::account::reset_admin(
                &database,
                values.get("--admin-user").copied(),
                password,
            )
            .map_err(|error| format!("修改管理员账户失败: {error}"))?;
            println!("管理员账户已更新，原有登录会话已注销。");
            Ok(())
        }
        "github-mirrors" => {
            let connection = open_read_only(&database).map_err(|error| error.to_string())?;
            let mirrors = pikalot_core::settings::update_channels::read_mirrors(&connection)
                .map_err(|error| error.to_string())?;
            for mirror in mirrors {
                println!("{mirror}");
            }
            Ok(())
        }
        "update-channel" => {
            use pikalot_core::settings::update_channels;
            if let Some(channel) = values.get("--channel") {
                update_channels::set_master_channel(
                    &open_writable(&database).map_err(|error| error.to_string())?,
                    channel,
                )
                .map_err(|error| error.to_string())?;
            }
            let connection = open_read_only(&database).map_err(|error| error.to_string())?;
            let channels = update_channels::read(&connection, &config.channel)
                .map_err(|error| error.to_string())?;
            println!("{}", channels.master);
            Ok(())
        }
        "panel-port" => {
            print!("{}", panel_port_output(&database)?);
            Ok(())
        }
        _ => unreachable!(),
    }
}

fn panel_port_output(database: &Path) -> Result<String, String> {
    let connection =
        open_read_only(database).map_err(|error| format!("打开主数据库失败: {error}"))?;
    let value = connection
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            ["panel_port"],
            |row| row.get::<_, String>(0),
        )
        .map_err(|error| format!("读取面板端口失败: {error}"))?;
    let port = serde_json::from_str::<std::num::NonZeroU16>(&value)
        .map_err(|error| format!("面板端口值无效: {error}"))?
        .get();
    Ok(format!("{port}\n"))
}

fn password_from_file(contents: &str) -> &str {
    contents
        .strip_suffix("\r\n")
        .or_else(|| contents.strip_suffix('\n'))
        .unwrap_or(contents)
}
fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|arg| arg == "manage") {
        return manager::run(&args[1..]);
    }
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use pikalot_core::storage::open_writable;

    fn panel_port_database(directory: &Path, value: Option<&str>) -> PathBuf {
        let database = directory.join(MAIN_DB_FILENAME);
        if let Some(value) = value {
            let connection = open_writable(&database).unwrap();
            connection
                .execute_batch(&format!(
                    "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                     INSERT INTO settings (key, value) VALUES ('panel_port', '{value}');"
                ))
                .unwrap();
            connection
                .pragma_update(None, "journal_mode", "DELETE")
                .unwrap();
        }
        database
    }

    fn directory_entries(directory: &Path) -> Vec<String> {
        let mut entries = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        entries.sort();
        entries
    }

    #[test]
    fn config_defaults_and_values() {
        let defaults = Config::parse("").unwrap();
        assert_eq!(defaults.live_interval_secs, 3);
        assert_eq!(defaults.avg_ping_count, 2);
        let custom =
            Config::parse("channel = 'dev'\ntrusted_proxies = ['192.0.2.0/24']\n").unwrap();
        assert_eq!(custom.channel, "dev");
    }
    #[test]
    fn invalid_config_and_arguments() {
        for input in [
            "live_interval_secs = 0",
            "avg_ping_count = -1",
            "trusted_proxies = ['192.0.2.1/33']",
            "unknown = true",
            "channel = 'bad'",
        ] {
            assert!(Config::parse(input).is_err());
        }
        assert!(run(&["serve".into()]).is_err());
        assert!(run(&["init".into(), "--config".into(), "x".into()]).is_err());
    }

    #[test]
    fn password_file_ignores_only_one_line_ending() {
        assert_eq!(password_from_file(" example \r\n"), " example ");
        assert_eq!(password_from_file("example\n\n"), "example\n");
        assert_eq!(password_from_file("example"), "example");
    }

    #[test]
    fn panel_port_output_prints_the_configured_port() {
        let directory = tempfile::tempdir().unwrap();
        let database = panel_port_database(directory.path(), Some("8008"));

        assert_eq!(panel_port_output(&database).unwrap(), "8008\n");
    }

    #[test]
    fn panel_port_output_reports_missing_database_without_creating_files() {
        let directory = tempfile::tempdir().unwrap();
        let database = panel_port_database(directory.path(), None);
        let before = directory_entries(directory.path());

        let error = panel_port_output(&database).unwrap_err();

        assert!(error.starts_with("打开主数据库失败:"));
        assert_eq!(directory_entries(directory.path()), before);
        assert!(!database.exists());
    }

    #[test]
    fn panel_port_output_reports_missing_setting_without_writing() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join(MAIN_DB_FILENAME);
        let connection = open_writable(&database).unwrap();
        connection
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();
        connection
            .pragma_update(None, "journal_mode", "DELETE")
            .unwrap();
        drop(connection);
        let before = fs::read(&database).unwrap();
        let entries_before = directory_entries(directory.path());

        let error = panel_port_output(&database).unwrap_err();

        assert!(error.starts_with("读取面板端口失败:"));
        assert_eq!(fs::read(&database).unwrap(), before);
        assert_eq!(directory_entries(directory.path()), entries_before);
    }

    #[test]
    fn panel_port_output_reports_invalid_value_without_writing() {
        let directory = tempfile::tempdir().unwrap();
        let database = panel_port_database(directory.path(), Some("0"));
        let before = fs::read(&database).unwrap();
        let entries_before = directory_entries(directory.path());

        let error = panel_port_output(&database).unwrap_err();

        assert!(error.starts_with("面板端口值无效:"));
        assert_eq!(fs::read(&database).unwrap(), before);
        assert_eq!(directory_entries(directory.path()), entries_before);
    }

    #[test]
    fn migrate_checks_and_applies_all_groups_on_empty_and_core_only_databases() {
        for core_only in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let config = dir.path().join("master.toml");
            let data_dir = toml::Value::String(dir.path().to_str().unwrap().into());
            fs::write(&config, format!("data_dir = {data_dir}\n")).unwrap();
            let path = dir.path().join(MAIN_DB_FILENAME);
            if core_only {
                migrations::apply(&mut open_writable(&path).unwrap(), &[migrations::core()])
                    .unwrap();
                assert!(!migrations::check(&path, &[migrations::core()]).unwrap());
            }
            let groups = service::extensions::migration_groups();
            let args = vec![
                "migrate".to_owned(),
                "--config".to_owned(),
                config.to_str().unwrap().to_owned(),
            ];
            let mut check = args.clone();
            check.push("--check".into());
            run(&check).unwrap();
            assert!(migrations::check(&path, &groups).unwrap());
            assert_eq!(path.exists(), core_only);

            run(&args).unwrap();
            run(&check).unwrap();
            assert!(!migrations::check(&path, &groups).unwrap());
            let connection = open_read_only(&path).unwrap();
            for (table, expected) in [
                ("schema_migrations_core", 13),
                ("schema_migrations_traffic", 2),
                ("schema_migrations_netcard", 2),
            ] {
                let version: i64 = connection
                    .query_row(&format!("SELECT max(version) FROM {table}"), [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert_eq!(version, expected);
            }
        }
    }

    #[test]
    fn init_default_port_and_set_connection() {
        use pikalot_core::storage::open_read_only;

        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("master.toml");
        let data_dir = toml::Value::String(dir.path().to_str().unwrap().into());
        fs::write(&config, format!("data_dir = {data_dir}\n")).unwrap();
        let invoke = |command: &str, options: &[&str]| {
            let args = [command, "--config", config.to_str().unwrap()]
                .into_iter()
                .chain(options.iter().copied())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            run(&args)
        };
        let db = dir.path().join(MAIN_DB_FILENAME);
        let password = dir.path().join("password");
        fs::write(&password, "test-password").unwrap();
        invoke(
            "init",
            &[
                "--agent-address",
                "example.com:8008",
                "--admin-password-file",
                password.to_str().unwrap(),
            ],
        )
        .unwrap();
        assert!(!migrations::check(&db, &service::extensions::migration_groups()).unwrap());
        let connection = open_read_only(&db).unwrap();
        let setting = |key: &str| {
            connection
                .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap()
        };
        assert_eq!(setting("panel_port"), "8008");
        assert!(invoke("set-connection", &[]).is_err());
        assert!(invoke("set-connection", &["--agent-tls", "--no-agent-tls"]).is_err());
        invoke("set-connection", &["--agent-tls"]).unwrap();
        assert_eq!(setting("agent_tls"), "true");
        assert_eq!(setting("panel_port"), "8008");
        assert_eq!(setting("agent_address"), r#""example.com:8008""#);
        let count = |sql| {
            connection
                .query_row(sql, [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(count("SELECT COUNT(*) FROM endpoint_migration"), 0);

        open_writable(&db)
            .unwrap()
            .execute_batch(
                "INSERT INTO nodes (id, uuid, owner_id, name)
                 VALUES (1, '00000000-0000-0000-0000-000000000001', 1, '节点');
                 INSERT INTO endpoint_migration VALUES (1, 7, 8008, 'example.com:8008', 1, 10);
                 INSERT INTO endpoint_migration_nodes (node_id, seq) VALUES (1, 7);
                 INSERT INTO endpoint_old_ports VALUES (8080, 10);",
            )
            .unwrap();
        assert!(invoke(
            "set-connection",
            &["--port", "9000", "--agent-address", "invalid"]
        )
        .is_err());
        assert_eq!(setting("panel_port"), "8008");
        assert_eq!(count("SELECT seq FROM endpoint_migration"), 7);
        assert_eq!(count("SELECT COUNT(*) FROM endpoint_migration_nodes"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM endpoint_old_ports"), 1);

        invoke("set-connection", &["--port", "9000"]).unwrap();
        assert_eq!(setting("panel_port"), "9000");
        let migration = connection
            .query_row(
                "SELECT seq, panel_port, agent_address, agent_tls FROM endpoint_migration",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, u16>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(migration, (8, 9000, "example.com:8008".into(), true));
        assert_eq!(count("SELECT COUNT(*) FROM endpoint_migration_nodes"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM endpoint_old_ports"), 0);
    }
}
