CREATE TABLE ext_netcard_module (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    enabled INTEGER NOT NULL DEFAULT 1
);
INSERT INTO ext_netcard_module (id) VALUES (1);

CREATE TABLE ext_netcard_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    groups TEXT NOT NULL,
    window_start TEXT NOT NULL DEFAULT '14:00',
    window_hours INTEGER NOT NULL DEFAULT 12 CHECK (window_hours BETWEEN 1 AND 24),
    reference_service_id INTEGER
);
INSERT INTO ext_netcard_settings (id, groups) VALUES
    (1, '[{"key":"ct","name":"电信","service_ids":[]},{"key":"cu","name":"联通","service_ids":[]},{"key":"cm","name":"移动","service_ids":[]}]');
