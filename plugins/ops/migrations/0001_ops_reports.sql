CREATE TABLE IF NOT EXISTS plugin_ops_config (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS plugin_ops_reports (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_room_id INTEGER NOT NULL,
    source_message_id INTEGER NOT NULL,
    target_room_id INTEGER NOT NULL,
    target_room_name TEXT NOT NULL,
    report_message_id INTEGER NOT NULL,
    status TEXT NOT NULL,
    client_report_id TEXT,
    client_reported_at INTEGER,
    previous_report_id INTEGER,
    picked_up_by TEXT,
    picked_up_at INTEGER,
    resolved_at INTEGER,
    resolution TEXT,
    note TEXT,
    incident_json TEXT NOT NULL,
    receipt_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS plugin_ops_idx_reports_active_source_target
    ON plugin_ops_reports (source_message_id, target_room_id)
    WHERE status != 'resolved';

CREATE UNIQUE INDEX IF NOT EXISTS plugin_ops_idx_reports_client_id
    ON plugin_ops_reports (client_report_id)
    WHERE client_report_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS plugin_ops_idx_reports_created_at
    ON plugin_ops_reports (created_at DESC, id DESC);
