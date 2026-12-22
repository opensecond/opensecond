CREATE TABLE IF NOT EXISTS plugin_health_sync_events (
    event_id TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL,
    days_saved INTEGER NOT NULL,
    note TEXT,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_health_sync_events_time_idx
    ON plugin_health_sync_events (created_at_secs DESC);

CREATE TABLE IF NOT EXISTS plugin_health_walk_closures (
    closure_id TEXT PRIMARY KEY NOT NULL,
    day TEXT NOT NULL,
    task_id INTEGER NOT NULL,
    action TEXT NOT NULL,
    evidence TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_health_walk_closures_day_idx
    ON plugin_health_walk_closures (day DESC, created_at_secs DESC);
