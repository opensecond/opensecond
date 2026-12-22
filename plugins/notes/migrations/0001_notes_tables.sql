CREATE TABLE IF NOT EXISTS plugin_notes_activity (
    entry_id TEXT PRIMARY KEY NOT NULL,
    action TEXT NOT NULL,
    day TEXT,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_notes_activity_time_idx
    ON plugin_notes_activity (created_at_secs DESC);
