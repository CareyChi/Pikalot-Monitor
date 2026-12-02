ALTER TABLE ext_netcard_settings ADD COLUMN auto_by_operator INTEGER NOT NULL DEFAULT 1 CHECK (auto_by_operator IN (0, 1));
