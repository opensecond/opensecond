CREATE TABLE IF NOT EXISTS plugin_perceive_snapshots (
    scope TEXT PRIMARY KEY NOT NULL,
    room_id INTEGER,
    snapshot_json TEXT NOT NULL,
    updated_at_secs INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS plugin_perceive_decisions (
    decision_id TEXT PRIMARY KEY NOT NULL,
    scope TEXT NOT NULL,
    room_id INTEGER,
    envelope_id TEXT NOT NULL,
    message_id INTEGER,
    social_tone TEXT NOT NULL,
    summary_notes TEXT NOT NULL,
    dialogue_act TEXT,
    modality TEXT,
    cascade_action TEXT NOT NULL,
    calibrated_confidence REAL NOT NULL,
    mutated_claims INTEGER NOT NULL,
    quarantined_claims INTEGER NOT NULL,
    requires_escalation INTEGER NOT NULL,
    saturated INTEGER NOT NULL,
    decision_json TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_perceive_decisions_room_time_idx
    ON plugin_perceive_decisions (room_id, created_at_secs DESC);

CREATE INDEX IF NOT EXISTS plugin_perceive_decisions_time_idx
    ON plugin_perceive_decisions (created_at_secs DESC);
