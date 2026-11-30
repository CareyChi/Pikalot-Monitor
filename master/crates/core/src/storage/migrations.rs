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
        let (version, name): (i32, String) = connection
            .query_row(
                "SELECT version, name FROM schema_migrations_core",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((version, name.as_str()), (1, "p1_core"));

        let altered_sql = group(CORE_HISTORY_TABLE, &[("V0001__p1_core", "SELECT 1;")]);
        assert!(check(&path, std::slice::from_ref(&altered_sql)).is_err());
        assert!(apply(&mut connection, &[altered_sql]).is_err());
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
