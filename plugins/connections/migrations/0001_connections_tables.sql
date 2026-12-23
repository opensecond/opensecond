CREATE TABLE IF NOT EXISTS plugin_connections_events (
    id TEXT PRIMARY KEY NOT NULL,
    connection_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT,
    recorded_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_connections_events_recorded_idx
    ON plugin_connections_events (recorded_at DESC);
