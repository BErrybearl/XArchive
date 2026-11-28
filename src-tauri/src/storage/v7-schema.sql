BEGIN IMMEDIATE;

CREATE INDEX IF NOT EXISTS sources_by_target_type ON media_sources(target_user_id, media_type, entity_id);
CREATE INDEX IF NOT EXISTS sources_by_target_entity ON media_sources(target_user_id, entity_id);
CREATE INDEX IF NOT EXISTS retries_by_target_status ON archive_retries(target_user_id, status, tweet_id);

CREATE TABLE IF NOT EXISTS run_history (
    run_id INTEGER PRIMARY KEY AUTOINCREMENT,
    target_user_id TEXT REFERENCES users(user_id) ON DELETE SET NULL,
    screen_name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('archive', 'export', 'verify', 'layout', 'import')),
    mode TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER NOT NULL,
    outcome TEXT NOT NULL,
    pages INTEGER NOT NULL DEFAULT 0,
    added INTEGER NOT NULL DEFAULT 0,
    reused INTEGER NOT NULL DEFAULT 0,
    skipped INTEGER NOT NULL DEFAULT 0,
    pending INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    bytes INTEGER NOT NULL DEFAULT 0,
    summary TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS run_history_by_time ON run_history(finished_at DESC);
CREATE INDEX IF NOT EXISTS run_history_by_target ON run_history(target_user_id, finished_at DESC);

CREATE TABLE IF NOT EXISTS ui_preferences (
    key TEXT PRIMARY KEY CHECK (length(key) > 0),
    value TEXT NOT NULL
);

PRAGMA user_version = 7;
COMMIT;
