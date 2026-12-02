CREATE TABLE node_metrics (
    node_id INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    cpu REAL,
    mem_used INTEGER,
    swap_used INTEGER,
    disk_used INTEGER,
    process_count INTEGER,
    net_up_speed REAL,
    net_down_speed REAL,
    tcp_count INTEGER,
    udp_count INTEGER,
    PRIMARY KEY (node_id, ts)
) WITHOUT ROWID;
