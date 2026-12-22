CREATE TABLE IF NOT EXISTS plugin_memory_cues (
    cue_id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    fact_id TEXT,
    room_id INTEGER,
    priority INTEGER NOT NULL DEFAULT 80,
    include_in_context INTEGER NOT NULL DEFAULT 1,
    source TEXT NOT NULL DEFAULT 'manual',
    created_at_secs INTEGER NOT NULL,
    updated_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_memory_cues_context_idx
    ON plugin_memory_cues (include_in_context, priority DESC, updated_at_secs DESC);

CREATE TABLE IF NOT EXISTS plugin_memory_observations (
    observation_id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    room_id INTEGER,
    task_id INTEGER,
    summary TEXT NOT NULL,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_memory_observations_kind_idx
    ON plugin_memory_observations (kind, created_at_secs DESC);

CREATE TABLE IF NOT EXISTS plugin_memory_profile_snapshots (
    snapshot_id TEXT PRIMARY KEY NOT NULL,
    day TEXT NOT NULL,
    fact_count INTEGER NOT NULL,
    estimated_tokens INTEGER NOT NULL,
    profile_markdown TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_memory_profile_snapshots_time_idx
    ON plugin_memory_profile_snapshots (created_at_secs DESC);
