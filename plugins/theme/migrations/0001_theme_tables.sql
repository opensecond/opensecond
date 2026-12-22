CREATE TABLE IF NOT EXISTS plugin_theme_changes (
    change_id TEXT PRIMARY KEY NOT NULL,
    preset TEXT NOT NULL,
    appearance TEXT NOT NULL,
    accent TEXT,
    source TEXT NOT NULL,
    created_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_theme_changes_time_idx
    ON plugin_theme_changes (created_at_secs DESC);
