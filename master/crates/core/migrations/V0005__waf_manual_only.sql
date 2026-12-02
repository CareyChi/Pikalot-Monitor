CREATE TABLE waf_records_new (
    ip TEXT NOT NULL PRIMARY KEY,
    blocked_at INTEGER NOT NULL
);
INSERT INTO waf_records_new (ip, blocked_at)
SELECT ip, last_blocked_at FROM waf_records WHERE block_identifier = 'manual';
DROP TABLE waf_records;
ALTER TABLE waf_records_new RENAME TO waf_records;
