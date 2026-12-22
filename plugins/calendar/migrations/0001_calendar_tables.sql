CREATE TABLE IF NOT EXISTS plugin_calendar_sync_log (
    event_id TEXT PRIMARY KEY NOT NULL,
    action TEXT NOT NULL,
    detail TEXT,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_calendar_sync_log_time_idx
    ON plugin_calendar_sync_log (created_at_secs DESC);
