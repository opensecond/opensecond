CREATE TABLE IF NOT EXISTS plugin_jisr_connections (
    connection_id TEXT PRIMARY KEY NOT NULL,
    connector_id TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    config_json TEXT NOT NULL,
    updated_at_secs INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_jisr_connections_connector_idx
    ON plugin_jisr_connections (connector_id, updated_at_secs DESC);
