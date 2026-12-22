CREATE TABLE IF NOT EXISTS plugin_routines_runs (
    run_id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    scheduled_at TEXT,
    summary TEXT,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_routines_runs_time_idx
    ON plugin_routines_runs (created_at_secs DESC);
