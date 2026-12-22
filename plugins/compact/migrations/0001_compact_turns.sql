CREATE TABLE IF NOT EXISTS plugin_compact_turns (
    id INTEGER PRIMARY KEY,
    room_id INTEGER NOT NULL,
    session_id TEXT,
    turn_index INTEGER NOT NULL,
    message_id INTEGER,
    at_secs INTEGER NOT NULL,
    mode TEXT NOT NULL,
    model TEXT,
    input_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cache_write_tokens INTEGER NOT NULL,
    cache_write_1h_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    api_calls INTEGER NOT NULL,
    context_tokens INTEGER NOT NULL,
    tool_outputs_json TEXT NOT NULL,
    compacted INTEGER NOT NULL,
    fresh_session INTEGER NOT NULL,
    decision TEXT,
    action TEXT,
    net_saving_usd REAL,
    tokens_saved_per_turn INTEGER,
    receipt_json TEXT
);

CREATE INDEX IF NOT EXISTS plugin_compact_turns_room_idx
    ON plugin_compact_turns (room_id, id DESC);

CREATE INDEX IF NOT EXISTS plugin_compact_turns_time_idx
    ON plugin_compact_turns (at_secs DESC);
