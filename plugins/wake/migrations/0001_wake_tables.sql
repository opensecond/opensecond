CREATE TABLE IF NOT EXISTS plugin_wake_receipts (
    receipt_id TEXT PRIMARY KEY NOT NULL,
    room_id INTEGER NOT NULL,
    created_at_secs INTEGER NOT NULL,
    mode TEXT NOT NULL,
    verdict TEXT NOT NULL,
    applied TEXT NOT NULL,
    event_count INTEGER NOT NULL,
    kinds TEXT NOT NULL,
    benefit REAL NOT NULL,
    measured_cost REAL NOT NULL,
    base_cost REAL NOT NULL,
    quiet INTEGER NOT NULL,
    detail_json TEXT NOT NULL,
    message_id INTEGER,
    outcome TEXT,
    tool_count INTEGER,
    outcome_at_secs INTEGER
);

CREATE INDEX IF NOT EXISTS plugin_wake_receipts_time_idx
    ON plugin_wake_receipts (created_at_secs DESC);

CREATE INDEX IF NOT EXISTS plugin_wake_receipts_message_idx
    ON plugin_wake_receipts (message_id);
