CREATE TABLE IF NOT EXISTS plugin_messaging_events (
    id TEXT PRIMARY KEY NOT NULL,
    channel TEXT NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT,
    recorded_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_messaging_events_recorded_idx
    ON plugin_messaging_events (recorded_at DESC);
