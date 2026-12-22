CREATE TABLE IF NOT EXISTS plugin_beliefs_state (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    state_json TEXT NOT NULL,
    updated_at_secs INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS plugin_beliefs_receipts (
    event_id TEXT PRIMARY KEY NOT NULL,
    task_id INTEGER NOT NULL,
    outcome TEXT NOT NULL,
    label TEXT NOT NULL,
    note TEXT NOT NULL,
    at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_beliefs_receipts_time_idx
    ON plugin_beliefs_receipts (at_secs DESC);
