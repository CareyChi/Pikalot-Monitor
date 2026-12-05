ALTER TABLE nodes ADD COLUMN auto_update_mode TEXT NOT NULL DEFAULT 'default' CHECK (auto_update_mode IN ('default', 'enabled', 'disabled'));
