ALTER TABLE nodes ADD COLUMN update_channel TEXT NOT NULL DEFAULT 'default' CHECK (update_channel IN ('default', 'stable', 'dev'));

INSERT OR IGNORE INTO settings (key, value)
SELECT 'default_agent_update_channel', '"stable"'
WHERE EXISTS (SELECT 1 FROM settings WHERE key = 'site_name');

INSERT OR IGNORE INTO settings (key, value)
SELECT 'github_mirrors', '["https://gh-proxy.org/"]'
WHERE EXISTS (SELECT 1 FROM settings WHERE key = 'site_name');
