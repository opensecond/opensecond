CREATE TABLE IF NOT EXISTS plugin_family_audit (
    event_id TEXT PRIMARY KEY NOT NULL,
    person TEXT NOT NULL,
    action TEXT NOT NULL,
    room_id INTEGER,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_family_audit_time_idx
    ON plugin_family_audit (created_at_secs DESC);
