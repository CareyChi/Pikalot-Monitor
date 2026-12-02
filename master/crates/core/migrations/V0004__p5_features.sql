CREATE TABLE notification_groups (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_notification_groups_owner_id ON notification_groups(owner_id);

CREATE TABLE notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    method TEXT NOT NULL DEFAULT 'GET' CHECK (method IN ('GET', 'POST', 'PATCH', 'DELETE', 'PUT')),
    content_type TEXT NOT NULL DEFAULT 'json' CHECK (content_type IN ('json', 'form')),
    headers TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(headers)),
    body TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(body)),
    verify_tls INTEGER NOT NULL DEFAULT 1 CHECK (verify_tls IN (0, 1)),
    format_units INTEGER NOT NULL DEFAULT 0 CHECK (format_units IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_notifications_owner_id ON notifications(owner_id);

CREATE TABLE notification_group_members (
    group_id INTEGER NOT NULL REFERENCES notification_groups(id) ON DELETE CASCADE,
    notification_id INTEGER NOT NULL REFERENCES notifications(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, notification_id)
);
CREATE INDEX idx_notification_group_members_notification_id ON notification_group_members(notification_id);

CREATE TABLE tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    type TEXT NOT NULL DEFAULT 'cron' CHECK (type IN ('cron', 'trigger')),
    schedule TEXT,
    command TEXT NOT NULL,
    cover TEXT NOT NULL DEFAULT 'include' CHECK (cover IN ('include', 'exclude', 'alert_node')),
    server_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(server_ids)),
    notification_group_id INTEGER,
    notify_success INTEGER NOT NULL DEFAULT 0 CHECK (notify_success IN (0, 1)),
    last_run_at INTEGER,
    last_success INTEGER CHECK (last_success IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK ((type = 'cron' AND schedule IS NOT NULL AND cover <> 'alert_node')
        OR (type = 'trigger' AND schedule IS NULL))
);
CREATE INDEX idx_tasks_owner_id ON tasks(owner_id);

CREATE TABLE alert_rules (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    rules TEXT NOT NULL CHECK (json_valid(rules)),
    notification_group_id INTEGER,
    trigger_mode TEXT NOT NULL DEFAULT 'always' CHECK (trigger_mode IN ('always', 'once')),
    failure_task_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(failure_task_ids)),
    recover_task_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(recover_task_ids)),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_alert_rules_owner_id ON alert_rules(owner_id);

CREATE TABLE alert_state (
    rule_id INTEGER NOT NULL REFERENCES alert_rules(id) ON DELETE CASCADE,
    node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    abnormal INTEGER NOT NULL DEFAULT 0 CHECK (abnormal IN (0, 1)),
    last_notified_at INTEGER,
    silence_secs INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (rule_id, node_id)
);
CREATE INDEX idx_alert_state_node_id ON alert_state(node_id);

CREATE TABLE ddns_profiles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    provider TEXT NOT NULL DEFAULT 'dummy' CHECK (provider IN ('dummy', 'webhook', 'cloudflare', 'tencentcloud', 'he')),
    domains TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(domains)),
    access_id TEXT,
    access_secret TEXT,
    max_retries INTEGER NOT NULL DEFAULT 3 CHECK (max_retries >= 1),
    enable_ipv4 INTEGER NOT NULL DEFAULT 1 CHECK (enable_ipv4 IN (0, 1)),
    enable_ipv6 INTEGER NOT NULL DEFAULT 0 CHECK (enable_ipv6 IN (0, 1)),
    webhook_url TEXT,
    webhook_method TEXT CHECK (webhook_method IS NULL OR webhook_method IN ('GET', 'POST', 'PATCH', 'DELETE', 'PUT')),
    webhook_content_type TEXT CHECK (webhook_content_type IS NULL OR webhook_content_type IN ('json', 'form')),
    webhook_headers TEXT CHECK (webhook_headers IS NULL OR json_valid(webhook_headers)),
    webhook_body TEXT CHECK (webhook_body IS NULL OR json_valid(webhook_body)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_ddns_profiles_owner_id ON ddns_profiles(owner_id);

CREATE TABLE nat_rules (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    server_id INTEGER NOT NULL,
    local_address TEXT NOT NULL,
    domain TEXT NOT NULL COLLATE NOCASE UNIQUE,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_nat_rules_owner_id ON nat_rules(owner_id);
CREATE INDEX idx_nat_rules_server_id ON nat_rules(server_id);

CREATE TABLE oauth_bindings (
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (provider, external_id)
);
CREATE INDEX idx_oauth_bindings_user_id ON oauth_bindings(user_id);

CREATE TABLE api_tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    scopes TEXT NOT NULL CHECK (json_valid(scopes)),
    server_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(server_ids)),
    expires_at INTEGER,
    last_used_at INTEGER
);
CREATE INDEX idx_api_tokens_user_id ON api_tokens(user_id);

CREATE TABLE mcp_audit (
    id INTEGER PRIMARY KEY,
    created_at INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    token_id INTEGER NOT NULL,
    tool TEXT NOT NULL,
    node_id INTEGER,
    args_sha256 TEXT NOT NULL,
    args_summary TEXT,
    result TEXT NOT NULL CHECK (result IN ('ok', 'error')),
    error_code TEXT,
    error_message TEXT,
    duration_ms INTEGER NOT NULL,
    ip TEXT NOT NULL
);
CREATE INDEX idx_mcp_audit_created_at ON mcp_audit(created_at);
