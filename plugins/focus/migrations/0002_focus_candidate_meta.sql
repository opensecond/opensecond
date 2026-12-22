CREATE TABLE IF NOT EXISTS plugin_focus_candidate_meta (
    scope_id TEXT NOT NULL,
    candidate_id TEXT NOT NULL,
    confidence REAL NOT NULL,
    goal_summary TEXT NOT NULL,
    steps_json TEXT NOT NULL,
    updated_at_secs INTEGER NOT NULL,
    PRIMARY KEY (scope_id, candidate_id)
);
