use pikalot_ext_api::NodeDeleted;
use rusqlite::{Connection, Transaction};

mod config;
mod engine;

pub use config::{
    clear_calibration, delete_config, load_config, save_calibration, save_config, usage,
    Calibration, Config, Usage,
};

pub use engine::{
    cleanup_node_batch, current_period_measurement, current_period_start, next_cleanup_node,
    Direction, TrafficAccumulator, TrafficBatch,
};

refinery::embed_migrations!("migrations");

pub const HISTORY_TABLE: &str = "schema_migrations_traffic";

pub fn runner() -> refinery::Runner {
    let mut runner = migrations::runner();
    runner.set_migration_table_name(HISTORY_TABLE);
    runner
}

pub fn enabled(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT enabled FROM ext_traffic_module WHERE id = 1",
        [],
        |row| row.get(0),
    )
}

pub fn set_enabled(connection: &Connection, enabled: bool) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE ext_traffic_module SET enabled = ?1 WHERE id = 1",
        [enabled],
    )?;
    Ok(())
}

pub fn delete_node(
    tx: &Transaction<'_>,
    NodeDeleted(node_id): NodeDeleted,
) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM ext_traffic_config WHERE node_id = ?1",
        [node_id],
    )?;
    tx.execute(
        "DELETE FROM ext_traffic_records WHERE node_id = ?1",
        [node_id],
    )?;
    tx.execute(
        "DELETE FROM ext_traffic_baselines WHERE node_id = ?1",
        [node_id],
    )?;
    tx.execute(
        "DELETE FROM ext_traffic_calibrations WHERE node_id = ?1",
        [node_id],
    )?;
    tx.execute(
        "DELETE FROM ext_traffic_retention WHERE node_id = ?1",
        [node_id],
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
            "SELECT count(*) FROM schema_migrations_traffic WHERE version = 1 AND name = 'traffic'",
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
