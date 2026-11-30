CREATE TABLE users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('admin', 'member')),
    reject_password INTEGER NOT NULL DEFAULT 0 CHECK (reject_password IN (0, 1)),
    agent_secret TEXT NOT NULL UNIQUE,
    last_login_at INTEGER
);

CREATE TABLE sessions (
    token_hash TEXT NOT NULL PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    csrf_token TEXT NOT NULL,
    ip TEXT NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX idx_sessions_user_id ON sessions(user_id);
CREATE INDEX idx_sessions_expires_at ON sessions(expires_at);

CREATE TABLE nodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uuid TEXT NOT NULL UNIQUE CHECK (uuid = lower(uuid)),
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    weight INTEGER NOT NULL DEFAULT 0,
    hidden_for_guest INTEGER NOT NULL DEFAULT 0 CHECK (hidden_for_guest IN (0, 1)),
    private_note TEXT NOT NULL DEFAULT '',
    public_note TEXT NOT NULL DEFAULT '',
    region_manual TEXT,
    enable_ddns INTEGER NOT NULL DEFAULT 0 CHECK (enable_ddns IN (0, 1)),
    ddns_profile_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(ddns_profile_ids)),
    ddns_domain_override TEXT CHECK (ddns_domain_override IS NULL OR json_valid(ddns_domain_override)),
    host_info TEXT CHECK (host_info IS NULL OR json_valid(host_info)),
    supports_terminal INTEGER NOT NULL DEFAULT 0 CHECK (supports_terminal IN (0, 1)),
    supports_large_packet INTEGER NOT NULL DEFAULT 0 CHECK (supports_large_packet IN (0, 1)),
    ipv4 TEXT,
    ipv6 TEXT,
    use_ipv6_for_region INTEGER NOT NULL DEFAULT 0 CHECK (use_ipv6_for_region IN (0, 1)),
    agent_version TEXT,
    protocol_version INTEGER,
    connected_address TEXT,
    connected_tls INTEGER CHECK (connected_tls IN (0, 1)),
    force_update_disabled INTEGER NOT NULL DEFAULT 0 CHECK (force_update_disabled IN (0, 1)),
    remote_uninstall_disabled INTEGER NOT NULL DEFAULT 0 CHECK (remote_uninstall_disabled IN (0, 1)),
    update_error TEXT CHECK (update_error IS NULL OR json_valid(update_error)),
    uninstall_pending INTEGER NOT NULL DEFAULT 0 CHECK (uninstall_pending IN (0, 1)),
    uninstall_error TEXT CHECK (uninstall_error IS NULL OR json_valid(uninstall_error)),
    uninstall_request_id INTEGER,
    last_seen_at INTEGER,
    last_metrics TEXT CHECK (last_metrics IS NULL OR json_valid(last_metrics))
);
CREATE INDEX idx_nodes_owner_id ON nodes(owner_id);

CREATE TABLE node_geo (
    node_id INTEGER PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
    region TEXT,
    ip TEXT NOT NULL,
    checked_at INTEGER NOT NULL
);

CREATE TABLE settings (
    key TEXT NOT NULL PRIMARY KEY,
    value TEXT NOT NULL CHECK (json_valid(value))
);

CREATE TABLE endpoint_migration (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    seq INTEGER NOT NULL,
    panel_port INTEGER NOT NULL,
    agent_address TEXT NOT NULL,
    agent_tls INTEGER NOT NULL CHECK (agent_tls IN (0, 1)),
    started_at INTEGER NOT NULL
);

CREATE TABLE endpoint_migration_nodes (
    node_id INTEGER PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    done INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1)),
    dispatched_at INTEGER,
    detail TEXT
);

CREATE TABLE endpoint_old_ports (
    port INTEGER PRIMARY KEY CHECK (port BETWEEN 1 AND 65535),
    opened_at INTEGER NOT NULL
);

CREATE TABLE transfer_records (
    node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    ts INTEGER NOT NULL,
    rx_bytes INTEGER NOT NULL DEFAULT 0,
    tx_bytes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (node_id, ts)
) WITHOUT ROWID;

CREATE TABLE transfer_baselines (
    node_id INTEGER PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
    boot_time INTEGER NOT NULL,
    rx_total INTEGER NOT NULL,
    tx_total INTEGER NOT NULL
);

CREATE TABLE waf_records (
    ip TEXT NOT NULL,
    block_identifier TEXT NOT NULL CHECK (
        block_identifier IN ('unknown_user', 'token', 'agent', 'manual')
        OR (
            block_identifier GLOB 'user:[1-9]*'
            AND substr(block_identifier, 6) NOT GLOB '*[^0-9]*'
        )
    ),
    count INTEGER NOT NULL DEFAULT 0,
    last_reason TEXT NOT NULL CHECK (
        last_reason IN ('login_failed', 'token_invalid', 'agent_auth_failed', 'manual', 'oauth2_failed')
    ),
    last_blocked_at INTEGER NOT NULL,
    PRIMARY KEY (ip, block_identifier)
);
CREATE INDEX idx_waf_records_last_blocked_at ON waf_records(last_blocked_at);
