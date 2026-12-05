use super::{open_read_only, Result};
use refinery::{Migration, Runner};
use rusqlite::Connection;
use std::path::Path;

refinery::embed_migrations!("migrations");

pub const CORE_HISTORY_TABLE: &str = "schema_migrations_core";

pub fn core() -> MigrationGroup {
    MigrationGroup::new(CORE_HISTORY_TABLE, migrations::runner())
}

/// 各模块持有自己的迁移文件，由装配层按顺序交给存储层。
pub struct MigrationGroup {
    table: &'static str,
    runner: Runner,
}

impl MigrationGroup {
    pub fn new(table: &'static str, mut runner: Runner) -> Self {
        runner.set_migration_table_name(table);
        Self { table, runner }
    }

    fn validate_files(&self) -> Result<()> {
        for (index, migration) in self.runner.get_migrations().iter().enumerate() {
            if usize::try_from(migration.version())? != index + 1 {
                return Err(format!("{} 的迁移版本不连续: {migration}", self.table).into());
            }
        }
        Ok(())
    }

    fn has_pending(&self, connection: &mut Connection) -> Result<bool> {
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
            [self.table],
            |row| row.get(0),
        )?;
        let migrations = self.runner.get_migrations();
        if !exists {
            return Ok(!migrations.is_empty());
        }
        let applied = self.runner.get_applied_migrations(connection)?;
        self.validate_history(&applied)?;
        Ok(applied.len() < migrations.len())
    }

    fn validate_history(&self, applied: &[Migration]) -> Result<()> {
        let migrations = self.runner.get_migrations();
        for (index, recorded) in applied.iter().enumerate() {
            if migrations.get(index) != Some(recorded) {
                return Err(format!("{} 的已执行迁移与文件不一致: {recorded}", self.table).into());
            }
        }
        Ok(())
    }
}

pub fn check(path: &Path, groups: &[MigrationGroup]) -> Result<bool> {
    for group in groups {
        group.validate_files()?;
    }
    if !path.try_exists()? {
        return Ok(groups
            .iter()
            .any(|group| !group.runner.get_migrations().is_empty()));
    }
    let mut connection = open_read_only(path)?;
    let mut pending = false;
    for group in groups {
        pending |= group.has_pending(&mut connection)?;
    }
    Ok(pending)
}

pub fn apply(connection: &mut Connection, groups: &[MigrationGroup]) -> Result<()> {
    for group in groups {
        group.validate_files()?;
        group.runner.run(connection)?;
        if group.table == CORE_HISTORY_TABLE
            && group
                .runner
                .get_migrations()
                .iter()
                .any(|migration| migration.version() == 3)
        {
            crate::theme::register_builtin(connection)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{open_writable, MAIN_DB_FILENAME};

    fn group(table: &'static str, files: &[(&str, &str)]) -> MigrationGroup {
        let migrations: Vec<_> = files
            .iter()
            .map(|(name, sql)| Migration::unapplied(name, sql).unwrap())
            .collect();
        MigrationGroup::new(table, Runner::new(&migrations))
    }

    #[test]
    fn check_is_read_only_and_reports_pending_core_migration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let groups = [core()];
        let embedded = groups[0]
            .runner
            .get_migrations()
            .iter()
            .map(|migration| (migration.version(), migration.name()))
            .collect::<Vec<_>>();
        assert_eq!(
            embedded,
            [
                (1, "p1_core"),
                (2, "p2_monitor"),
                (3, "p3_theme"),
                (4, "p5_features"),
                (5, "waf_manual_only"),
                (6, "monitor_service_classification"),
                (7, "backfill_monitor_operators"),
                (8, "hide_footer"),
                (9, "remove_language"),
                (10, "default_probe_mode"),
                (11, "default_probe_interval"),
                (12, "update_channels"),
                (13, "probe_defaults"),
            ]
        );
        assert!(check(&path, &groups).unwrap());
        assert!(!path.exists());

        let mut connection = open_writable(&path).unwrap();
        assert!(check(&path, &groups).unwrap());
        let tables: i64 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0);
        apply(&mut connection, &groups).unwrap();
        assert!(!check(&path, &groups).unwrap());
        let applied = connection
            .prepare("SELECT version, name FROM schema_migrations_core ORDER BY version")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            applied,
            [
                (1, "p1_core".to_owned()),
                (2, "p2_monitor".to_owned()),
                (3, "p3_theme".to_owned()),
                (4, "p5_features".to_owned()),
                (5, "waf_manual_only".to_owned()),
                (6, "monitor_service_classification".to_owned()),
                (7, "backfill_monitor_operators".to_owned()),
                (8, "hide_footer".to_owned()),
                (9, "remove_language".to_owned()),
                (10, "default_probe_mode".to_owned()),
                (11, "default_probe_interval".to_owned()),
                (12, "update_channels".to_owned()),
                (13, "probe_defaults".to_owned()),
            ]
        );

        let altered_sql = group(CORE_HISTORY_TABLE, &[("V0001__p1_core", "SELECT 1;")]);
        assert!(check(&path, std::slice::from_ref(&altered_sql)).is_err());
        assert!(apply(&mut connection, &[altered_sql]).is_err());
    }

    #[test]
    fn waf_upgrade_preserves_only_manual_blocks() {
        let directory = tempfile::tempdir().unwrap();
        let mut connection = open_writable(&directory.path().join(MAIN_DB_FILENAME)).unwrap();
        let current = core();
        let previous = MigrationGroup::new(
            CORE_HISTORY_TABLE,
            Runner::new(&current.runner.get_migrations()[..4]),
        );
        apply(&mut connection, &[previous]).unwrap();
        connection
            .execute_batch(
                "INSERT INTO waf_records VALUES ('192.0.2.1', 'manual', 0, 'manual', 123),
             ('192.0.2.1', 'token', 20, 'token_invalid', 456),
             ('192.0.2.2', 'unknown_user', 5, 'login_failed', 789);",
            )
            .unwrap();
        apply(&mut connection, &[core()]).unwrap();
        let records = connection
            .prepare("SELECT ip, blocked_at FROM waf_records")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(records, [("192.0.2.1".to_owned(), 123)]);
    }

    #[test]
    fn p3_upgrades_v2_and_registers_the_embedded_default_theme() {
        use crate::theme::{self, ThemeManifest};
        use serde_json::json;

        let directory = tempfile::tempdir().unwrap();
        let mut connection = open_writable(&directory.path().join(MAIN_DB_FILENAME)).unwrap();
        let mut previous = core();
        previous = MigrationGroup::new(
            CORE_HISTORY_TABLE,
            Runner::new(&previous.runner.get_migrations()[..2]),
        );
        apply(&mut connection, &[previous]).unwrap();
        connection
            .execute(
                "INSERT INTO settings (key, value) VALUES ('active_theme_id', '\"default\"')",
                [],
            )
            .unwrap();
        apply(&mut connection, &[core()]).unwrap();
        let id = theme::active_theme_id(&connection).unwrap();
        let record = theme::read_theme(&connection, &id).unwrap().unwrap();
        assert!(record.builtin);
        assert_eq!(record.manifest, theme::builtin_theme().manifest);
        let manifest: ThemeManifest = serde_json::from_str(&record.manifest).unwrap();
        assert_eq!(
            theme::settings_with_defaults(&manifest.settings_schema, None)["cardRadius"],
            16
        );

        let settings = json!({"cardRadius": 12}).as_object().unwrap().clone();
        assert!(theme::write_theme_settings(&connection, &id, Some(&settings)).unwrap());
        apply(&mut connection, &[core()]).unwrap();
        assert_eq!(
            theme::read_theme(&connection, &id)
                .unwrap()
                .unwrap()
                .settings,
            Some(settings)
        );
    }

    #[test]
    fn classifies_existing_services_without_overriding_explicit_operators() {
        let directory = tempfile::tempdir().unwrap();
        let mut connection = open_writable(&directory.path().join(MAIN_DB_FILENAME)).unwrap();
        let current = core();
        let previous = MigrationGroup::new(
            CORE_HISTORY_TABLE,
            Runner::new(&current.runner.get_migrations()[..6]),
        );
        apply(&mut connection, &[previous]).unwrap();
        connection
            .execute_batch(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
             VALUES (1, 'admin', 'fixture', 'admin', 'fixture');
             INSERT INTO services (owner_id, name, target, operator, created_at, updated_at)
             VALUES (1, '上海电信', 'example.com', 'other', 0, 0),
                    (1, '北京联通', 'example.com', 'other', 0, 0),
                    (1, 'China Mobile', 'example.com', 'other', 0, 0),
                    (1, '电信联通', 'example.com', 'other', 0, 0),
                    (1, '移动', 'example.com', 'ct', 0, 0),
                    (1, 'unclassified', 'example.com', 'other', 0, 0);",
            )
            .unwrap();
        apply(&mut connection, &[current]).unwrap();
        let operators = connection
            .prepare("SELECT operator FROM services ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(operators, ["ct", "cu", "cm", "other", "ct", "other"]);
    }

    #[test]
    fn hide_footer_migration_preserves_existing_settings() {
        let directory = tempfile::tempdir().unwrap();
        let mut connection = open_writable(&directory.path().join(MAIN_DB_FILENAME)).unwrap();
        let current = core();
        let previous = MigrationGroup::new(
            CORE_HISTORY_TABLE,
            Runner::new(&current.runner.get_migrations()[..7]),
        );
        apply(&mut connection, &[previous]).unwrap();
        connection
            .execute(
                "INSERT INTO settings (key, value) VALUES ('site_name', '\"example\"')",
                [],
            )
            .unwrap();
        apply(&mut connection, &[current]).unwrap();
        let hide: String = connection
            .query_row(
                "SELECT value FROM settings WHERE key = 'hide_footer'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(hide, "false");
        connection
            .execute(
                "UPDATE settings SET value = 'true' WHERE key = 'hide_footer'",
                [],
            )
            .unwrap();
        apply(&mut connection, &[core()]).unwrap();
        let hide: String = connection
            .query_row(
                "SELECT value FROM settings WHERE key = 'hide_footer'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(hide, "true");
    }

    #[test]
    fn default_probe_mode_migration_preserves_existing_services_certificates_and_history() {
        let directory = tempfile::tempdir().unwrap();
        let mut connection = open_writable(&directory.path().join(MAIN_DB_FILENAME)).unwrap();
        let current = core();
        let previous = MigrationGroup::new(
            CORE_HISTORY_TABLE,
            Runner::new(&current.runner.get_migrations()[..9]),
        );
        apply(&mut connection, &[previous]).unwrap();
        connection.execute_batch(
            "INSERT INTO users (id, username, password_hash, role, agent_secret)
             VALUES (1, 'admin', 'fixture', 'admin', 'fixture');
             INSERT INTO settings (key, value) VALUES ('default_probe_mode', '\"large\"');
             INSERT INTO services (id, owner_id, name, type, target, probe_mode, created_at, updated_at, operator, ip_family)
             VALUES (1, 1, 'large', 'tcp', 'example.com:443', 'large', 0, 0, 'ct', 'ipv6'),
                    (2, 1, 'small', 'tcp', 'example.com:443', 'small', 0, 0, 'cu', 'ipv4'),
                    (3, 1, 'https', 'http', 'https://example.com', NULL, 0, 0, 'other', 'ipv4'),
                    (9, 1, 'deleted', 'http', 'https://example.com', NULL, 0, 0, 'other', 'ipv4');
             DELETE FROM services WHERE id = 9;
             INSERT INTO service_certificates VALUES (3, 123, 'issuer', 'fingerprint', 0);
             INSERT INTO probe_records VALUES (1, 123, 1, 25, 0);",
        ).unwrap();
        apply(&mut connection, &[current]).unwrap();
        let services = connection
            .prepare("SELECT probe_mode FROM services ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get::<_, Option<String>>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(services, [Some("large".into()), Some("small".into()), None]);
        assert_eq!(
            connection
                .query_row(
                    "SELECT operator || ':' || ip_family FROM services WHERE id=1",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "ct:ipv6"
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT sha256 FROM service_certificates WHERE service_id=3",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "fingerprint"
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT latency_ms FROM probe_records WHERE service_id=1",
                    [],
                    |row| row.get::<_, f64>(0)
                )
                .unwrap(),
            25.0
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT value FROM settings WHERE key='default_probe_mode'",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "\"small\""
        );
        connection.execute("INSERT INTO services(owner_id,name,type,target,probe_mode,created_at,updated_at) VALUES(1,'inherit','tcp','example.com:443','default',0,0)", []).unwrap();
        assert_eq!(connection.last_insert_rowid(), 10);
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            0
        );
        connection
            .execute("DELETE FROM services WHERE id=3", [])
            .unwrap();
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM service_certificates", [], |row| row
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            0
        );
    }

    #[test]
    fn probe_defaults_migration_updates_legacy_defaults_and_keeps_independent_intervals() {
        for (old_interval, expected_interval, expected_inherit) in [(30, 6, 1), (9, 9, 0)] {
            let directory = tempfile::tempdir().unwrap();
            let mut connection = open_writable(&directory.path().join(MAIN_DB_FILENAME)).unwrap();
            let current = core();
            let previous = MigrationGroup::new(
                CORE_HISTORY_TABLE,
                Runner::new(&current.runner.get_migrations()[..12]),
            );
            apply(&mut connection, &[previous]).unwrap();
            connection.execute_batch(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (1, 'admin', 'fixture', 'admin', 'fixture');
                 INSERT INTO settings (key, value) VALUES ('default_probe_mode', '\"large\"');
                 INSERT INTO services (owner_id, name, type, target, interval_secs, probe_mode, use_default_interval, created_at, updated_at)
                 VALUES (1, 'legacy', 'tcp', 'example.com:443', 30, 'large', 0, 0, 0),
                        (1, 'custom', 'tcp', 'example.com:443', 12, 'small', 0, 0, 0),
                        (1, 'inherited', 'tcp', 'example.com:443', 45, 'default', 1, 0, 0);",
            ).unwrap();
            connection.execute(
                "INSERT INTO settings (key, value) VALUES ('default_probe_interval_secs', ?1)",
                [old_interval.to_string()],
            ).unwrap();
            apply(&mut connection, &[current]).unwrap();
            let settings: (String, String) = connection.query_row(
                "SELECT (SELECT value FROM settings WHERE key='default_probe_mode'),
                        (SELECT value FROM settings WHERE key='default_probe_interval_secs')",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap();
            assert_eq!(settings, ("\"small\"".into(), expected_interval.to_string()));
            let services = connection.prepare(
                "SELECT interval_secs, use_default_interval, probe_mode FROM services ORDER BY id",
            ).unwrap().query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?)))
                .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
            assert_eq!(services, [(30, expected_inherit, "large".into()), (12, 0, "small".into()), (45, 1, "default".into())]);
        }
    }

    #[test]
    fn each_migration_commits_independently_and_a_failing_migration_rolls_back() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let extension = "schema_migrations_fixture";
        let groups = [
            core(),
            group(
                extension,
                &[
                    (
                        "V0001__first",
                        "CREATE TABLE fixture (id INTEGER PRIMARY KEY REFERENCES nodes(id));",
                    ),
                    (
                        "V0002__second",
                        "CREATE TABLE partial (id INTEGER); INSERT INTO absent VALUES (0);",
                    ),
                ],
            ),
        ];
        let mut connection = open_writable(&path).unwrap();
        assert!(apply(&mut connection, &groups).is_err());
        let count: i64 = connection
            .query_row(
                "SELECT count(*) FROM schema_migrations_fixture",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
        let partial: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'partial')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!partial);
        assert!(check(&path, &groups).unwrap());
        let gap = group(extension, &[("V0002__second", "SELECT 1;")]);
        assert!(apply(&mut connection, &[gap]).is_err());
    }
}
