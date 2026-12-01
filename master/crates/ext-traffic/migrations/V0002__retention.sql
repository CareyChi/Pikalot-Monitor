CREATE TABLE ext_traffic_retention (
    node_id INTEGER PRIMARY KEY,
    reset_day INTEGER NOT NULL CHECK (reset_day BETWEEN 1 AND 31)
);
