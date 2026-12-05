ALTER TABLE services ADD COLUMN use_default_interval INTEGER NOT NULL DEFAULT 0 CHECK (use_default_interval IN (0, 1));

INSERT OR IGNORE INTO settings (key, value)
SELECT 'default_probe_interval_secs', '30'
WHERE EXISTS (SELECT 1 FROM settings WHERE key = 'site_name');
