//! One-time, per-plugin idempotent lossless migration copying rows and settings from legacy Core
//! vertical tables (`notes`, `calendar_days`, `health`, `screentime`, `family_rooms`,
//! `family_devices`, and legacy vertical `settings` keys) into Wave 1 plugin-owned `plugin_*`
//! tables and namespaced plugin settings.
//!
//! Invoked by `PluginRegistry` immediately after a Wave 1 plugin applies its migrations (both at
//! `PluginRegistry::boot` and when a built-in plugin is dynamically enabled at runtime). Each
//! vertical is guarded independently by its own `plugin:<id>:legacy_migrated` marker and
//! `table_exists` check on both legacy and target tables. Legacy tables are never dropped, and
//! 0-plugin boots or repeated boots are zero-cost no-ops.

use sea_orm::{ConnectionTrait as _, DatabaseConnection, DbBackend, Statement};
use serde_json::Value;

use crate::{DbError, begin_write};

/// Setting key recorded once legacy notes rows and `notesSeen` have been copied into
/// `plugin_notes_*`.
pub(crate) const NOTES_MIGRATED_KEY: &str = "plugin:notes:legacy_migrated";
/// Setting key recorded once legacy calendar rows and settings have been copied into
/// `plugin_calendar_*`.
pub(crate) const CALENDAR_MIGRATED_KEY: &str = "plugin:calendar:legacy_migrated";
/// Setting key recorded once legacy health/screentime rows and settings have been copied into
/// `plugin_health_*`.
pub(crate) const HEALTH_MIGRATED_KEY: &str = "plugin:health:legacy_migrated";
/// Setting key recorded once legacy family rooms/devices have been copied into `plugin_family_*`.
pub(crate) const FAMILY_MIGRATED_KEY: &str = "plugin:family:legacy_migrated";
/// Setting key recorded once legacy routine settings have been copied into `plugin_routines_kv`.
pub(crate) const ROUTINES_MIGRATED_KEY: &str = "plugin:routines:legacy_migrated";

/// Summary returned by [`crate::Database::migrate_legacy_verticals_to_plugin_tables`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyVerticalsMigrationReport {
    /// Total rows copied across all legacy vertical tables and settings during this run.
    pub rows_copied: u64,
    /// Plugin identifiers that completed legacy migration during this run.
    pub migrated_plugins: Vec<String>,
    /// Plugin identifiers skipped because they had already completed migration earlier.
    pub already_migrated_plugins: Vec<String>,
    /// Plugin identifiers skipped because their `plugin_*` target tables are not present yet.
    pub absent_plugins: Vec<String>,
}

#[derive(Clone, Copy)]
enum VerticalOutcome {
    AlreadyMigrated,
    TablesAbsent,
    Migrated(u64),
}

async fn table_exists(conn: &impl sea_orm::ConnectionTrait, name: &str) -> Result<bool, DbError> {
    let row = conn
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?",
            vec![name.into()],
        ))
        .await?;
    Ok(row.is_some())
}

async fn is_marked_migrated(
    conn: &impl sea_orm::ConnectionTrait,
    marker_key: &str,
) -> Result<bool, DbError> {
    if !table_exists(conn, "settings").await? {
        return Ok(false);
    }
    let marker = conn
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT value FROM settings WHERE key = ?",
            vec![marker_key.into()],
        ))
        .await?;
    Ok(marker.is_some_and(|row| {
        let val: String = row.try_get_by_index(0).unwrap_or_default();
        val == "1" || val == "\"1\""
    }))
}

async fn stamp_migrated(
    conn: &impl sea_orm::ConnectionTrait,
    marker_key: &str,
) -> Result<(), DbError> {
    if table_exists(conn, "settings").await? {
        conn.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
            vec![marker_key.into(), "1".into()],
        ))
        .await?;
    }
    Ok(())
}

async fn copy_if_both_exist(
    conn: &impl sea_orm::ConnectionTrait,
    legacy_table: &str,
    plugin_table: &str,
    sql: &str,
) -> Result<u64, DbError> {
    if !table_exists(conn, legacy_table).await? || !table_exists(conn, plugin_table).await? {
        return Ok(0);
    }
    let res = conn
        .execute_raw(Statement::from_string(DbBackend::Sqlite, sql.to_owned()))
        .await?;
    Ok(res.rows_affected())
}

async fn migrate_notes(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, NOTES_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_notes_entries").await?
        || !table_exists(conn, "plugin_notes_kv").await?
    {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = copy_if_both_exist(
        &txn,
        "notes",
        "plugin_notes_entries",
        "INSERT OR IGNORE INTO plugin_notes_entries (
            id, uid, who, day, at, text, created, updated
        )
        SELECT id, uid, who, day, at, text, created, updated FROM notes",
    )
    .await?;

    // Legacy `settings['notesSeen']` is JSON-encoded (e.g. `"2026-10-21T10:00:00.000Z"`),
    // whereas `plugin_notes_kv` stores the plain ISO timestamp string directly.
    if table_exists(&txn, "settings").await? {
        let seen_row = txn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "SELECT value FROM settings WHERE key = ?",
                vec!["notesSeen".into()],
            ))
            .await?;
        if let Some(row) = seen_row {
            let raw: String = row.try_get_by_index(0).unwrap_or_default();
            let decoded = match serde_json::from_str::<Value>(&raw) {
                Ok(Value::String(s)) => Some(s),
                Ok(Value::Null) => None,
                _ if !raw.trim().is_empty() => Some(raw),
                _ => None,
            };
            if let Some(iso) = decoded {
                let res = txn
                    .execute_raw(Statement::from_sql_and_values(
                        DbBackend::Sqlite,
                        "INSERT OR IGNORE INTO plugin_notes_kv (key, value) VALUES (?, ?)",
                        vec!["notesSeen".into(), iso.into()],
                    ))
                    .await?;
                rows_copied += res.rows_affected();
            }
        }
    }

    stamp_migrated(&txn, NOTES_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_calendar(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, CALENDAR_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_calendar_days").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = copy_if_both_exist(
        &txn,
        "calendar_days",
        "plugin_calendar_days",
        "INSERT OR IGNORE INTO plugin_calendar_days (day, id, event, seen)
        SELECT day, id, event, seen FROM calendar_days",
    )
    .await?;

    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:calendar:' || key, value
                FROM settings
                WHERE key IN ('calendarBlocks', 'calendarFrom', 'reminders')
                   OR key LIKE 'calendar:%'"
                    .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, CALENDAR_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_health(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, HEALTH_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_health_days").await?
        || !table_exists(conn, "plugin_health_screentime").await?
    {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = copy_if_both_exist(
        &txn,
        "health",
        "plugin_health_days",
        "INSERT OR IGNORE INTO plugin_health_days (date, data, at)
        SELECT date, data, at FROM health",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "screentime",
        "plugin_health_screentime",
        "INSERT OR IGNORE INTO plugin_health_screentime (date, device, data, at)
        SELECT date, device, data, at FROM screentime",
    )
    .await?;

    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:health:' || key, value
                FROM settings
                WHERE key IN (
                    'healthAt', 'healthPhone', 'healthTz',
                    'stepsTarget', 'healthWalks', 'screentimeAt'
                )"
                .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, HEALTH_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_family(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, FAMILY_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_family_rooms").await?
        || !table_exists(conn, "plugin_family_devices").await?
    {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = copy_if_both_exist(
        &txn,
        "family_rooms",
        "plugin_family_rooms",
        "INSERT OR IGNORE INTO plugin_family_rooms (room_id, person)
        SELECT room_id, person FROM family_rooms",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "family_devices",
        "plugin_family_devices",
        "INSERT OR IGNORE INTO plugin_family_devices (token, env, person, registered_at)
        SELECT token, env, person, registered_at FROM family_devices",
    )
    .await?;

    stamp_migrated(&txn, FAMILY_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_routines(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, ROUTINES_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_routines_kv").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let rows_copied = copy_if_both_exist(
        &txn,
        "settings",
        "plugin_routines_kv",
        "INSERT OR IGNORE INTO plugin_routines_kv (key, value)
        SELECT key, value
        FROM settings
        WHERE key IN ('routines', 'quiet', 'newsWakes', 'news_wakes')",
    )
    .await?;

    stamp_migrated(&txn, ROUTINES_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

fn record_outcome(
    report: &mut LegacyVerticalsMigrationReport,
    plugin_id: &str,
    outcome: VerticalOutcome,
) {
    match outcome {
        VerticalOutcome::AlreadyMigrated => {
            report.already_migrated_plugins.push(plugin_id.to_owned());
        }
        VerticalOutcome::TablesAbsent => {
            report.absent_plugins.push(plugin_id.to_owned());
        }
        VerticalOutcome::Migrated(rows) => {
            report.rows_copied += rows;
            report.migrated_plugins.push(plugin_id.to_owned());
        }
    }
}

/// Copies any existing rows and settings from legacy Core vertical tables into Wave 1 plugin
/// tables (`notes`, `calendar`, `health`, `family`, `routines`).
///
/// Each vertical runs in its own atomic `BEGIN IMMEDIATE` transaction guarded by its own
/// `plugin:<id>:legacy_migrated` marker and target-table existence check.
///
/// # Errors
///
/// [`DbError`] if SQLite fails.
pub(crate) async fn migrate_legacy_verticals_to_plugin_tables(
    conn: &DatabaseConnection,
) -> Result<LegacyVerticalsMigrationReport, DbError> {
    let mut report = LegacyVerticalsMigrationReport::default();

    record_outcome(&mut report, "notes", migrate_notes(conn).await?);
    record_outcome(&mut report, "calendar", migrate_calendar(conn).await?);
    record_outcome(&mut report, "health", migrate_health(conn).await?);
    record_outcome(&mut report, "family", migrate_family(conn).await?);
    record_outcome(&mut report, "routines", migrate_routines(conn).await?);

    Ok(report)
}

#[cfg(test)]
mod tests {
    use sea_orm::{DatabaseConnection, DbBackend, Statement};
    use sea_orm_migration::MigratorTrait as _;

    use super::*;
    use crate::migration::Migrator;

    async fn scalar_i64(conn: &DatabaseConnection, sql: &str) -> i64 {
        conn.query_one_raw(Statement::from_string(DbBackend::Sqlite, sql.to_owned()))
            .await
            .unwrap()
            .unwrap()
            .try_get_by_index(0)
            .unwrap()
    }

    async fn scalar_str(conn: &DatabaseConnection, sql: &str) -> Option<String> {
        conn.query_one_raw(Statement::from_string(DbBackend::Sqlite, sql.to_owned()))
            .await
            .unwrap()
            .map(|row| row.try_get_by_index(0).unwrap())
    }

    async fn exec_all(conn: &DatabaseConnection, stmts: &[&str]) {
        for sql in stmts {
            conn.execute_unprepared(sql)
                .await
                .unwrap_or_else(|e| panic!("SQL failed:\n{sql}\nerror: {e}"));
        }
    }

    async fn create_all_plugin_tables(conn: &DatabaseConnection) {
        exec_all(
            conn,
            &[
                "CREATE TABLE plugin_notes_entries (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    uid TEXT NOT NULL UNIQUE,
                    who TEXT NOT NULL,
                    day TEXT NOT NULL,
                    at INTEGER NOT NULL,
                    text TEXT NOT NULL,
                    created INTEGER NOT NULL,
                    updated INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_notes_kv (
                    key TEXT PRIMARY KEY NOT NULL,
                    value TEXT NOT NULL
                )",
                "CREATE TABLE plugin_calendar_days (
                    day TEXT NOT NULL,
                    id TEXT NOT NULL,
                    event TEXT NOT NULL,
                    seen INTEGER,
                    PRIMARY KEY (day, id)
                )",
                "CREATE TABLE plugin_health_days (
                    date TEXT PRIMARY KEY NOT NULL,
                    data TEXT NOT NULL,
                    at INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_health_screentime (
                    date TEXT NOT NULL,
                    device TEXT NOT NULL,
                    data TEXT NOT NULL,
                    at INTEGER NOT NULL,
                    PRIMARY KEY (date, device)
                )",
                "CREATE TABLE plugin_family_rooms (
                    room_id INTEGER PRIMARY KEY NOT NULL,
                    person TEXT NOT NULL
                )",
                "CREATE TABLE plugin_family_devices (
                    token TEXT PRIMARY KEY NOT NULL,
                    env TEXT NOT NULL,
                    person TEXT NOT NULL,
                    registered_at INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_routines_kv (
                    key TEXT PRIMARY KEY NOT NULL,
                    value TEXT NOT NULL
                )",
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn zero_plugin_boot_skips_all_five_verticals_without_stamping_markers() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();

        let report = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(report.rows_copied, 0);
        assert_eq!(report.migrated_plugins, Vec::<String>::new());
        assert_eq!(report.already_migrated_plugins, Vec::<String>::new());
        assert_eq!(
            report.absent_plugins,
            vec!["notes", "calendar", "health", "family", "routines"]
        );

        for key in [
            NOTES_MIGRATED_KEY,
            CALENDAR_MIGRATED_KEY,
            HEALTH_MIGRATED_KEY,
            FAMILY_MIGRATED_KEY,
            ROUTINES_MIGRATED_KEY,
        ] {
            let marker = scalar_str(
                &conn,
                &format!("SELECT value FROM settings WHERE key = '{key}'"),
            )
            .await;
            assert!(marker.is_none(), "marker {key} must not be stamped");
        }
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "seeds and verifies lossless copy across all 5 Wave 1 verticals and idempotency"
    )]
    async fn migrates_all_five_verticals_losslessly_and_is_idempotent() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();

        // 1. Seed all legacy Core vertical tables and settings.
        exec_all(
            &conn,
            &[
                "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind)
                 VALUES (20, 'Home', 1000, 1, 1, 'private', 'ongoing')",
                "INSERT INTO notes (id, uid, who, day, at, text, created, updated)
                 VALUES (1, 'n-1', 'owner', '2026-10-20', 1000, 'Buy milk', 1000, 1500),
                        (2, 'diary:2026-10-20', 'assistant', '2026-10-20', 2000, 'Good day', 2000, 2000)",
                "INSERT INTO settings (key, value) VALUES
                    ('notesSeen', '\"2026-10-20T12:00:00.000Z\"'),
                    ('calendarBlocks', '[{\"title\":\"Focus\"}]'),
                    ('calendarFrom', '\"2026-10-20T00:00:00Z\"'),
                    ('reminders', '[{\"title\":\"Call\"}]'),
                    ('calendar:7', '{\"at\":\"2026-10-20T09:00:00Z\"}'),
                    ('healthAt', '\"2026-10-20T10:00:00Z\"'),
                    ('healthPhone', '\"iPhone\"'),
                    ('healthTz', '\"Europe/Paris\"'),
                    ('stepsTarget', '9000'),
                    ('healthWalks', '{\"2026-10-20\":1}'),
                    ('screentimeAt', '\"2026-10-20T11:00:00Z\"'),
                    ('routines', '[{\"at\":\"08:00\",\"what\":\"Brief\"}]'),
                    ('quiet', '{\"from\":\"22:00\",\"to\":\"07:00\"}'),
                    ('newsWakes', 'false')",
                "INSERT INTO calendar_days (day, id, event, seen)
                 VALUES ('2026-10-20', 'e-1', '{\"title\":\"Standup\"}', 1000),
                        ('2026-10-21', 'e-2', '{\"title\":\"Review\"}', 1100)",
                "INSERT INTO health (date, data, at)
                 VALUES ('2026-10-20', '{\"steps\":9500}', 1000)",
                "INSERT INTO screentime (date, device, data, at)
                 VALUES ('2026-10-20', 'Mac', '{\"totalMin\":120}', 1000)",
                "INSERT INTO family_rooms (room_id, person)
                 VALUES (20, 'sam')",
                "INSERT INTO family_devices (token, env, person, registered_at)
                 VALUES ('tok-sam', 'production', 'sam', 1000)",
            ],
        )
        .await;

        // 2. Create all 5 Wave 1 plugin target schemas.
        create_all_plugin_tables(&conn).await;

        // 3. First run copies all rows and settings losslessly.
        let first = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(
            first.migrated_plugins,
            vec!["notes", "calendar", "health", "family", "routines"]
        );
        assert_eq!(first.already_migrated_plugins, Vec::<String>::new());
        assert_eq!(first.absent_plugins, Vec::<String>::new());
        // notes: 2 entries + 1 notesSeen = 3
        // calendar: 2 days + 4 settings = 6
        // health: 1 health + 1 screentime + 6 settings = 8
        // family: 1 room + 1 device = 2
        // routines: 3 kv rows = 3
        // total = 22
        assert_eq!(first.rows_copied, 22);

        // Notes entries + unquoted notesSeen KV.
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_notes_entries").await,
            2
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT value FROM plugin_notes_kv WHERE key = 'notesSeen'"
            )
            .await
            .as_deref(),
            Some("2026-10-20T12:00:00.000Z")
        );

        // Calendar days + namespaced settings (including wildcard calendar:*).
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_calendar_days").await,
            2
        );
        for key in [
            "plugin:calendar:calendarBlocks",
            "plugin:calendar:calendarFrom",
            "plugin:calendar:reminders",
            "plugin:calendar:calendar:7",
        ] {
            assert!(
                scalar_str(
                    &conn,
                    &format!("SELECT value FROM settings WHERE key = '{key}'")
                )
                .await
                .is_some(),
                "missing migrated setting {key}"
            );
        }

        // Health days, screentime, and namespaced settings.
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_health_days").await,
            1
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_health_screentime").await,
            1
        );
        for key in [
            "plugin:health:healthAt",
            "plugin:health:healthPhone",
            "plugin:health:healthTz",
            "plugin:health:stepsTarget",
            "plugin:health:healthWalks",
            "plugin:health:screentimeAt",
        ] {
            assert!(
                scalar_str(
                    &conn,
                    &format!("SELECT value FROM settings WHERE key = '{key}'")
                )
                .await
                .is_some(),
                "missing migrated setting {key}"
            );
        }

        // Family rooms & devices.
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT person FROM plugin_family_rooms WHERE room_id = 20"
            )
            .await
            .as_deref(),
            Some("sam")
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT person FROM plugin_family_devices WHERE token = 'tok-sam'"
            )
            .await
            .as_deref(),
            Some("sam")
        );

        // Routines KV.
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_routines_kv").await,
            3
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT value FROM plugin_routines_kv WHERE key = 'newsWakes'"
            )
            .await
            .as_deref(),
            Some("false")
        );

        // Legacy tables are preserved intact (never dropped).
        assert_eq!(scalar_i64(&conn, "SELECT COUNT(*) FROM notes").await, 2);
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM calendar_days").await,
            2
        );
        assert_eq!(scalar_i64(&conn, "SELECT COUNT(*) FROM health").await, 1);
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM screentime").await,
            1
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM family_rooms").await,
            1
        );

        // 4. Second run is an idempotent zero-cost no-op across all 5 verticals.
        let second = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(second.rows_copied, 0);
        assert_eq!(second.migrated_plugins, Vec::<String>::new());
        assert_eq!(second.absent_plugins, Vec::<String>::new());
        assert_eq!(
            second.already_migrated_plugins,
            vec!["notes", "calendar", "health", "family", "routines"]
        );
    }

    #[tokio::test]
    async fn partial_enable_migrates_only_present_verticals_then_migrates_rest_later() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();

        exec_all(
            &conn,
            &[
                "INSERT INTO notes (id, uid, who, day, at, text, created, updated)
                 VALUES (1, 'n-1', 'owner', '2026-10-20', 1000, 'Remember', 1000, 1000)",
                "INSERT INTO settings (key, value) VALUES ('routines', '[{\"at\":\"08:00\",\"what\":\"Hi\"}]')",
                "CREATE TABLE plugin_notes_entries (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    uid TEXT NOT NULL UNIQUE,
                    who TEXT NOT NULL,
                    day TEXT NOT NULL,
                    at INTEGER NOT NULL,
                    text TEXT NOT NULL,
                    created INTEGER NOT NULL,
                    updated INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_notes_kv (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)",
            ],
        )
        .await;

        let first = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(first.migrated_plugins, vec!["notes"]);
        assert_eq!(
            first.absent_plugins,
            vec!["calendar", "health", "family", "routines"]
        );
        assert_eq!(first.rows_copied, 1);

        // Later dynamically enabling `routines` migrates only `routines` while skipping `notes`.
        exec_all(
            &conn,
            &["CREATE TABLE plugin_routines_kv (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)"],
        )
        .await;
        let second = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(second.already_migrated_plugins, vec!["notes"]);
        assert_eq!(second.migrated_plugins, vec!["routines"]);
        assert_eq!(second.absent_plugins, vec!["calendar", "health", "family"]);
        assert_eq!(second.rows_copied, 1);
    }
}
