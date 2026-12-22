CREATE TABLE IF NOT EXISTS plugin_calls_events (
    id TEXT PRIMARY KEY NOT NULL,
    call_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT,
    recorded_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_calls_events_recorded_idx
    ON plugin_calls_events (recorded_at DESC);
