CREATE TABLE IF NOT EXISTS plugin_focus_snapshots (
    scope_id TEXT PRIMARY KEY NOT NULL,
    room_id INTEGER,
    schema_version INTEGER NOT NULL,
    snapshot_json TEXT NOT NULL,
    active_frame_id TEXT,
    frame_count INTEGER NOT NULL DEFAULT 0,
    candidate_count INTEGER NOT NULL DEFAULT 0,
    updated_at_secs INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS plugin_focus_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scope_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    summary TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_focus_events_scope_idx
    ON plugin_focus_events (scope_id, created_at_secs DESC);

CREATE TABLE IF NOT EXISTS plugin_focus_signals (
    signal_id TEXT PRIMARY KEY NOT NULL,
    scope_id TEXT NOT NULL,
    source TEXT NOT NULL,
    kind TEXT NOT NULL,
    urgency TEXT NOT NULL,
    top_frame_id TEXT,
    top_affinity REAL NOT NULL,
    summary TEXT NOT NULL,
    scored_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_focus_signals_scope_idx
    ON plugin_focus_signals (scope_id, scored_at_secs DESC);
