UPDATE services
SET use_default_interval = 1
WHERE use_default_interval = 0 AND interval_secs = 30
  AND EXISTS (SELECT 1 FROM settings WHERE key = 'default_probe_interval_secs' AND value = '30');

UPDATE settings SET value = '6'
WHERE key = 'default_probe_interval_secs' AND value = '30';

UPDATE settings SET value = '"small"'
WHERE key = 'default_probe_mode' AND value = '"large"';
