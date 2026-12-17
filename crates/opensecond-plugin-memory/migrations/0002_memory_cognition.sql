CREATE TABLE IF NOT EXISTS plugin_memory_cognition_state (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    state_json TEXT NOT NULL,
    updated_at_secs INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS plugin_memory_grounding_receipts (
    receipt_id TEXT PRIMARY KEY NOT NULL,
    fact_id TEXT,
    claim_id TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    slot_key TEXT NOT NULL,
    speaker TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    authority TEXT NOT NULL,
    polarity TEXT NOT NULL,
    grounding_status TEXT NOT NULL,
    confidence REAL NOT NULL,
    value TEXT NOT NULL,
    decision_id TEXT,
    at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_memory_grounding_receipts_time_idx
    ON plugin_memory_grounding_receipts (at_secs DESC, receipt_id DESC);

CREATE INDEX IF NOT EXISTS plugin_memory_grounding_receipts_fact_idx
    ON plugin_memory_grounding_receipts (fact_id, at_secs DESC);

CREATE TABLE IF NOT EXISTS plugin_memory_revision_receipts (
    receipt_id TEXT PRIMARY KEY NOT NULL,
    fact_id TEXT,
    claim_id TEXT NOT NULL,
    slot_key TEXT NOT NULL,
    outcome TEXT NOT NULL,
    authority TEXT NOT NULL,
    speaker TEXT NOT NULL,
    source_ref TEXT NOT NULL,
    superseded_by TEXT,
    superseded_ids_json TEXT NOT NULL DEFAULT '[]',
    incumbent_id TEXT,
    conflict_id TEXT,
    reason TEXT NOT NULL,
    at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_memory_revision_receipts_time_idx
    ON plugin_memory_revision_receipts (at_secs DESC, receipt_id DESC);

CREATE INDEX IF NOT EXISTS plugin_memory_revision_receipts_fact_idx
    ON plugin_memory_revision_receipts (fact_id, at_secs DESC);
