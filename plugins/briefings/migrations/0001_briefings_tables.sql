CREATE TABLE IF NOT EXISTS plugin_briefings_runs (
    run_id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    room_id INTEGER,
    task_id INTEGER,
    include_in_context INTEGER NOT NULL DEFAULT 0,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_briefings_runs_kind_idx
    ON plugin_briefings_runs (kind, created_at_secs DESC);

CREATE TABLE IF NOT EXISTS plugin_briefings_preps (
    dedup_key TEXT PRIMARY KEY NOT NULL,
    meeting_title TEXT NOT NULL,
    meeting_start TEXT NOT NULL,
    local_time TEXT NOT NULL,
    location TEXT,
    people_count INTEGER,
    task_id INTEGER,
    status TEXT NOT NULL,
    brief_text TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL,
    updated_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_briefings_preps_status_idx
    ON plugin_briefings_preps (status, updated_at_secs DESC);

CREATE TABLE IF NOT EXISTS plugin_briefings_signals (
    signal_id TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL,
    kind TEXT NOT NULL,
    room_id INTEGER,
    urgency TEXT NOT NULL,
    summary TEXT NOT NULL,
    classified_as TEXT NOT NULL,
    received_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_briefings_signals_time_idx
    ON plugin_briefings_signals (received_at_secs DESC);
