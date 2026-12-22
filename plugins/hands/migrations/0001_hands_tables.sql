CREATE TABLE IF NOT EXISTS plugin_hands_events (
    id TEXT PRIMARY KEY NOT NULL,
    surface TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT,
    recorded_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_hands_events_recorded_idx
    ON plugin_hands_events (recorded_at DESC);
