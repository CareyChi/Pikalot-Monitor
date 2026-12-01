CREATE TABLE themes (
    id TEXT PRIMARY KEY,
    version TEXT NOT NULL,
    revision TEXT NOT NULL,
    manifest TEXT NOT NULL,
    settings TEXT,
    builtin INTEGER NOT NULL DEFAULT 0
);

