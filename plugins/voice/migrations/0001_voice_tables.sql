CREATE TABLE IF NOT EXISTS plugin_voice_sessions (
    session_id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    room_id INTEGER,
    seconds REAL,
    summary TEXT,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_voice_sessions_time_idx
    ON plugin_voice_sessions (created_at_secs DESC);
