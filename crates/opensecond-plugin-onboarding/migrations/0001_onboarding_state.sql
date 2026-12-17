CREATE TABLE IF NOT EXISTS plugin_onboarding_state (
    id INTEGER PRIMARY KEY NOT NULL,
    step_overrides_json TEXT NOT NULL DEFAULT '{}',
    dismissed_at TEXT,
    completed_at TEXT,
    first_chat_seeded_at TEXT,
    how_tasks_work_shown_at TEXT,
    updated_at TEXT NOT NULL
);
