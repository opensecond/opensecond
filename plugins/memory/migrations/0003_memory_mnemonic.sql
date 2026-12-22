ALTER TABLE plugin_memory_cues ADD COLUMN space_id INTEGER;
ALTER TABLE plugin_memory_cues ADD COLUMN shared INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS plugin_memory_cues_space_idx
    ON plugin_memory_cues (space_id, shared, include_in_context, priority DESC);

CREATE TABLE IF NOT EXISTS plugin_memory_concepts (
    scope_id TEXT NOT NULL,
    concept_id TEXT NOT NULL,
    space_id INTEGER,
    shared INTEGER NOT NULL DEFAULT 0,
    fact_id TEXT,
    title TEXT NOT NULL,
    intuition TEXT NOT NULL,
    formal_anchor TEXT,
    where_it_breaks TEXT,
    topics_json TEXT NOT NULL DEFAULT '[]',
    sources_json TEXT NOT NULL DEFAULT '[]',
    created_at_secs INTEGER NOT NULL,
    updated_at_secs INTEGER NOT NULL,
    PRIMARY KEY (scope_id, concept_id)
);

CREATE INDEX IF NOT EXISTS plugin_memory_concepts_space_idx
    ON plugin_memory_concepts (space_id, shared, updated_at_secs DESC);

CREATE INDEX IF NOT EXISTS plugin_memory_concepts_fact_idx
    ON plugin_memory_concepts (fact_id);

CREATE TABLE IF NOT EXISTS plugin_memory_concept_links (
    scope_id TEXT NOT NULL,
    from_concept_id TEXT NOT NULL,
    to_concept_id TEXT NOT NULL,
    link_kind TEXT NOT NULL,
    weight REAL NOT NULL DEFAULT 1.0,
    rationale TEXT,
    space_id INTEGER,
    shared INTEGER NOT NULL DEFAULT 0,
    created_at_secs INTEGER NOT NULL,
    updated_at_secs INTEGER NOT NULL,
    PRIMARY KEY (scope_id, from_concept_id, to_concept_id, link_kind)
);

CREATE INDEX IF NOT EXISTS plugin_memory_concept_links_space_idx
    ON plugin_memory_concept_links (space_id, shared);

CREATE INDEX IF NOT EXISTS plugin_memory_concept_links_from_idx
    ON plugin_memory_concept_links (scope_id, from_concept_id);

CREATE INDEX IF NOT EXISTS plugin_memory_concept_links_to_idx
    ON plugin_memory_concept_links (scope_id, to_concept_id);

CREATE TABLE IF NOT EXISTS plugin_memory_retention_states (
    item_id TEXT PRIMARY KEY NOT NULL,
    scope_id TEXT NOT NULL,
    space_id INTEGER,
    shared INTEGER NOT NULL DEFAULT 0,
    fact_id TEXT,
    title TEXT NOT NULL,
    difficulty REAL,
    stability REAL,
    last_retrievability REAL,
    last_review_at_secs INTEGER,
    next_due_at_secs INTEGER,
    review_count INTEGER NOT NULL DEFAULT 0,
    lapses INTEGER NOT NULL DEFAULT 0,
    ignore_count INTEGER NOT NULL DEFAULT 0,
    manual_boost_count INTEGER NOT NULL DEFAULT 0,
    priority_floor REAL NOT NULL DEFAULT 0.50,
    below_threshold INTEGER NOT NULL DEFAULT 0,
    last_outcome TEXT,
    updated_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_memory_retention_states_space_idx
    ON plugin_memory_retention_states (space_id, shared, below_threshold);

CREATE INDEX IF NOT EXISTS plugin_memory_retention_states_due_idx
    ON plugin_memory_retention_states (scope_id, next_due_at_secs ASC);

CREATE TABLE IF NOT EXISTS plugin_memory_retention_reviews (
    review_id TEXT PRIMARY KEY NOT NULL,
    item_id TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    space_id INTEGER,
    outcome TEXT NOT NULL,
    rating TEXT NOT NULL,
    elapsed_days REAL NOT NULL,
    retrievability_before REAL NOT NULL,
    difficulty_after REAL NOT NULL,
    stability_after REAL NOT NULL,
    scheduled_interval_days REAL NOT NULL,
    note TEXT,
    reviewed_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_memory_retention_reviews_item_idx
    ON plugin_memory_retention_reviews (item_id, reviewed_at_secs DESC);
