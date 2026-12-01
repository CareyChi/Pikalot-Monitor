mod aggregate;

pub use aggregate::*;

use pikalot_ext_api::{MonitoringServiceDeleted, NodeDeleted};
use rusqlite::{Connection, Transaction};

refinery::embed_migrations!("migrations");

pub const HISTORY_TABLE: &str = "schema_migrations_netcard";

pub fn runner() -> refinery::Runner {
    let mut runner = migrations::runner();
    runner.set_migration_table_name(HISTORY_TABLE);
    runner
}

pub fn enabled(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT enabled FROM ext_netcard_module WHERE id = 1",
        [],
        |row| row.get(0),
    )
}

pub fn set_enabled(connection: &Connection, enabled: bool) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE ext_netcard_module SET enabled = ?1 WHERE id = 1",
        [enabled],
    )?;
    Ok(())
}

/// 卡片网络设置按监测服务关联，没有按节点持久化的数据。
pub fn delete_node(_: &Transaction<'_>, _: NodeDeleted) {}

pub fn delete_service(
    tx: &Transaction<'_>,
    MonitoringServiceDeleted(service_id): MonitoringServiceDeleted,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE ext_netcard_settings
         SET groups = (
             SELECT json_group_array(json_set(g.value, '$.service_ids', json(
                 (SELECT json_group_array(s.value ORDER BY s.key)
                  FROM json_each(g.value, '$.service_ids') s WHERE s.value <> ?1)
             )) ORDER BY g.key)
             FROM json_each(groups) g
         ),
         reference_service_id = CASE WHEN reference_service_id = ?1 THEN NULL ELSE reference_service_id END
         WHERE id = 1 AND (reference_service_id = ?1 OR EXISTS (
             SELECT 1 FROM json_each(groups) g, json_each(g.value, '$.service_ids') s
             WHERE s.value = ?1
         ))",
        [service_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runner_records_its_migration_and_initializes_enabled_state() {
        let mut connection = Connection::open_in_memory().unwrap();
        assert!(enabled(&connection).is_err());
        runner().run(&mut connection).unwrap();
        let applied: i64 = connection.query_row(
            "SELECT count(*) FROM schema_migrations_netcard WHERE version = 1 AND name = 'netcard'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(applied, 1);
        assert!(enabled(&connection).unwrap());
        set_enabled(&connection, false).unwrap();
        assert!(!enabled(&connection).unwrap());
        set_enabled(&connection, true).unwrap();
        assert!(enabled(&connection).unwrap());
    }
}
