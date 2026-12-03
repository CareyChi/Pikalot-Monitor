INSERT OR IGNORE INTO settings (key, value)
SELECT 'hide_footer', 'false'
WHERE EXISTS (SELECT 1 FROM settings WHERE key = 'site_name');
