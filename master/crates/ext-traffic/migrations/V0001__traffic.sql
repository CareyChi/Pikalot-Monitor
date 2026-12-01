CREATE TABLE ext_traffic_module (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    enabled INTEGER NOT NULL DEFAULT 1
);
INSERT INTO ext_traffic_module (id) VALUES (1);

CREATE TABLE ext_traffic_config (
    node_id INTEGER PRIMARY KEY,
    quota_bytes INTEGER CHECK (quota_bytes > 0),
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out', 'both')),
    reset_day INTEGER NOT NULL CHECK (reset_day BETWEEN 1 AND 31),
    expires_on TEXT,
    count_from INTEGER NOT NULL
);

CREATE TABLE ext_traffic_records (
    node_id INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    in_bytes INTEGER NOT NULL DEFAULT 0,
    out_bytes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (node_id, ts)
) WITHOUT ROWID;

CREATE TABLE ext_traffic_baselines (
    node_id INTEGER PRIMARY KEY,
    boot_time INTEGER NOT NULL,
    rx_total INTEGER NOT NULL,
    tx_total INTEGER NOT NULL
);

CREATE TABLE ext_traffic_calibrations (
    node_id INTEGER PRIMARY KEY,
    entered_used_bytes INTEGER NOT NULL CHECK (entered_used_bytes >= 0),
    measured_bytes INTEGER NOT NULL,
    period_start TEXT NOT NULL
);
