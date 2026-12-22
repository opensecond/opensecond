CREATE TABLE IF NOT EXISTS plugin_dark_policy_revisions (
    revision_id TEXT PRIMARY KEY NOT NULL,
    prefer_local INTEGER NOT NULL,
    allow_cloud_fallback INTEGER NOT NULL,
    local_temperature REAL NOT NULL,
    local_top_k INTEGER NOT NULL,
    local_repeat_penalty REAL NOT NULL,
    local_max_tokens INTEGER NOT NULL,
    updated_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_dark_policy_revisions_time_idx
    ON plugin_dark_policy_revisions (updated_at_secs DESC);
