ALTER TABLE services RENAME TO services_v9;
ALTER TABLE service_certificates RENAME TO service_certificates_v9;

CREATE TABLE services (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name TEXT NOT NULL,
    weight INTEGER NOT NULL DEFAULT 0,
    type TEXT NOT NULL DEFAULT 'http' CHECK (type IN ('http', 'icmp', 'tcp')),
    target TEXT NOT NULL,
    interval_secs INTEGER NOT NULL DEFAULT 30 CHECK (interval_secs >= 1),
    probe_mode TEXT CHECK (probe_mode IS NULL OR probe_mode IN ('default', 'large', 'small')),
    packet_size INTEGER CHECK (packet_size IS NULL OR packet_size BETWEEN 40 AND 1400),
    cover TEXT NOT NULL DEFAULT 'exclude' CHECK (cover IN ('exclude', 'include')),
    server_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(server_ids)),
    hidden_for_guest INTEGER NOT NULL DEFAULT 0 CHECK (hidden_for_guest IN (0, 1)),
    notification_group_id INTEGER,
    notify_failure INTEGER NOT NULL DEFAULT 0 CHECK (notify_failure IN (0, 1)),
    notify_latency INTEGER NOT NULL DEFAULT 0 CHECK (notify_latency IN (0, 1)),
    enable_trigger_tasks INTEGER NOT NULL DEFAULT 0 CHECK (enable_trigger_tasks IN (0, 1)),
    max_latency_ms INTEGER NOT NULL DEFAULT 0 CHECK (max_latency_ms >= 0),
    min_latency_ms INTEGER NOT NULL DEFAULT 0 CHECK (min_latency_ms >= 0),
    failure_task_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(failure_task_ids)),
    recover_task_ids TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(recover_task_ids)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    operator TEXT NOT NULL DEFAULT 'other' CHECK (operator IN ('ct', 'cu', 'cm', 'other')),
    ip_family TEXT NOT NULL DEFAULT 'ipv4' CHECK (ip_family IN ('ipv4', 'ipv6')),
    CHECK (
        (type = 'tcp' AND probe_mode IS NOT NULL)
        OR (type <> 'tcp' AND probe_mode IS NULL)
    )
);
INSERT INTO services SELECT * FROM services_v9;

UPDATE sqlite_sequence
SET seq = max(seq, (SELECT seq FROM sqlite_sequence WHERE name = 'services_v9'))
WHERE name = 'services' AND EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'services_v9');
INSERT INTO sqlite_sequence (name, seq)
SELECT 'services', seq FROM sqlite_sequence
WHERE name = 'services_v9' AND NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = 'services');

CREATE TABLE service_certificates (
    service_id INTEGER PRIMARY KEY REFERENCES services(id) ON DELETE CASCADE,
    not_after INTEGER NOT NULL,
    issuer TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
INSERT INTO service_certificates SELECT * FROM service_certificates_v9;

DROP TABLE service_certificates_v9;
DROP TABLE services_v9;
CREATE INDEX idx_services_owner_id ON services(owner_id);
