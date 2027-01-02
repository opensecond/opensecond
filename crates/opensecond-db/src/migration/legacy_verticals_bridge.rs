//! One-time, per-plugin idempotent lossless migration copying rows and settings from legacy Core
//! vertical tables and settings keys into plugin-owned `plugin_*` tables and namespaced plugin
//! settings across Wave 1 (`notes`, `calendar`, `health`, `family`, `routines`), Wave 2/3
//! (`hands`, `provisioning`, `calls`, `voice`, `messaging`), and Wave 4/5 (`lab`, `memory`,
//! `theme`).
//!
//! Invoked by `PluginRegistry` immediately after a built-in plugin applies its migrations (or
//! initializes, for settings-only plugins like `provisioning`), both at `PluginRegistry::boot`
//! and when a built-in plugin is dynamically enabled at runtime. Each vertical is guarded
//! independently by its own `plugin:<id>:legacy_migrated` marker and `table_exists` check on
//! both legacy and target tables. Legacy tables are never dropped, and 0-plugin boots or
//! repeated boots are zero-cost no-ops.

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
/// Setting key recorded once legacy Chrome devices and hands settings have been copied into
/// `plugin_hands_*` and `plugin:hands:*` settings.
pub(crate) const HANDS_MIGRATED_KEY: &str = "plugin:hands:legacy_migrated";
/// Setting key recorded once legacy provisioning/cloud-VM settings have been copied into
/// `plugin:provisioning:*` settings.
pub(crate) const PROVISIONING_MIGRATED_KEY: &str = "plugin:provisioning:legacy_migrated";
/// Setting key recorded once legacy calls/lines/hints rows have been copied into
/// `plugin_calls_*`.
pub(crate) const CALLS_MIGRATED_KEY: &str = "plugin:calls:legacy_migrated";
/// Setting key recorded once legacy voice `lastCall` setting has been copied into
/// `plugin:voice:lastCall`.
pub(crate) const VOICE_MIGRATED_KEY: &str = "plugin:voice:legacy_migrated";
/// Setting key recorded once legacy messaging tables and settings have been copied into
/// `plugin_messaging_*` and `plugin:messaging:*` settings.
pub(crate) const MESSAGING_MIGRATED_KEY: &str = "plugin:messaging:legacy_migrated";
/// Setting key recorded once legacy `lab_labels` rows have been copied into `plugin_lab_labels`.
pub(crate) const LAB_MIGRATED_KEY: &str = "plugin:lab:legacy_migrated";
/// Setting key recorded once legacy `corrections` rows and `lessons` setting have been copied into
/// `plugin_memory_corrections` and `plugin:memory:lessons`.
pub(crate) const MEMORY_MIGRATED_KEY: &str = "plugin:memory:legacy_migrated";
/// Setting key recorded once legacy `theme` and `theme:*` settings have been copied into
/// `plugin:theme:*` settings.
pub(crate) const THEME_MIGRATED_KEY: &str = "plugin:theme:legacy_migrated";
/// Setting key recorded once all 9 legacy Core agent/delegation/scope-roster tables have been
/// copied into `plugin_agents_*`.
pub(crate) const AGENTS_MIGRATED_KEY: &str = "plugin:agents:legacy_migrated";
/// Setting key recorded once all 13 legacy proactive plugin tables (`wake`, `focus`, `perceive`,
/// `routines`, `briefings`, `dark`) have been losslessly archived into
/// `plugin_proactive_legacy_archive`.
pub(crate) const PROACTIVE_MIGRATED_KEY: &str = "plugin:proactive:legacy_migrated";

/// Canonical list of all 13 legacy proactive plugin tables copied losslessly into
/// `plugin_proactive_legacy_archive`.
pub(crate) const LEGACY_PROACTIVE_SOURCE_TABLES: &[&str] = &[
    "plugin_wake_receipts",
    "plugin_focus_candidate_meta",
    "plugin_focus_events",
    "plugin_focus_signals",
    "plugin_focus_snapshots",
    "plugin_perceive_decisions",
    "plugin_perceive_snapshots",
    "plugin_routines_kv",
    "plugin_routines_runs",
    "plugin_briefings_preps",
    "plugin_briefings_runs",
    "plugin_briefings_signals",
    "plugin_dark_policy_revisions",
];

/// Summary returned by [`crate::Database::migrate_legacy_verticals_to_plugin_tables`] and
/// [`crate::Database::migrate_legacy_provisioning_settings`].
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

async fn migrate_hands(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, HANDS_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_hands_chrome_devices").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = copy_if_both_exist(
        &txn,
        "chrome_devices",
        "plugin_hands_chrome_devices",
        "INSERT OR IGNORE INTO plugin_hands_chrome_devices (
            id, name, label, token, email, machine, os, version, agent, ext,
            created_at, last_seen_at, revoked_at
        )
        SELECT
            id, name, label, token, email, machine, os, version, agent, ext,
            created_at, seen_at, revoked_at
        FROM chrome_devices",
    )
    .await?;

    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:hands:' || key, value
                FROM settings
                WHERE key IN ('browserHold', 'macApps')"
                    .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, HANDS_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_calls(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, CALLS_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_calls_records").await?
        || !table_exists(conn, "plugin_calls_lines").await?
        || !table_exists(conn, "plugin_calls_hints").await?
    {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = copy_if_both_exist(
        &txn,
        "calls",
        "plugin_calls_records",
        "INSERT OR IGNORE INTO plugin_calls_records (
            id, title, task, room_id, status, tracks, source, transcript,
            error, seconds, at, done_at, audio_gone
        )
        SELECT
            id, title, task, room_id, status, tracks, source, transcript,
            error, seconds, at, done_at, audio_gone
        FROM calls",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "call_lines",
        "plugin_calls_lines",
        "INSERT OR IGNORE INTO plugin_calls_lines (
            id, call_id, track, t, text, lang, sure, at
        )
        SELECT id, call_id, track, t, text, lang, sure, at FROM call_lines",
    )
    .await?;

    rows_copied += copy_if_both_exist(
        &txn,
        "call_hints",
        "plugin_calls_hints",
        "INSERT OR IGNORE INTO plugin_calls_hints (id, call_id, t, text, at)
        SELECT id, call_id, t, text, at FROM call_hints",
    )
    .await?;

    stamp_migrated(&txn, CALLS_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_voice(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, VOICE_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_voice_sessions").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = 0_u64;
    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:voice:' || key, value
                FROM settings
                WHERE key = 'lastCall'"
                    .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, VOICE_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

const MESSAGING_TABLE_COPIES: &[(&str, &str, &str)] = &[
    (
        "slack",
        "plugin_messaging_slack",
        "INSERT OR IGNORE INTO plugin_messaging_slack (
            id, workspace, who, body, at, from_me, sender, channel
        )
        SELECT id, workspace, who, body, at, from_me, sender, channel FROM slack",
    ),
    (
        "mail",
        "plugin_messaging_mail",
        "INSERT OR IGNORE INTO plugin_messaging_mail (
            id, account, chat, who, sender, from_me, subject, body, at, got, loud, thread
        )
        SELECT id, account, chat, who, sender, from_me, subject, body, at, got, loud, thread
        FROM mail",
    ),
    (
        "voice_notes",
        "plugin_messaging_voice_notes",
        "INSERT OR IGNORE INTO plugin_messaging_voice_notes (
            id, source, ref, name, seconds, status, text, error, tries, next_at,
            chat, chat_name, sender, msg_at, msg, shown, at, done_at
        )
        SELECT
            id, source, ref, name, seconds, status, text, error, tries, next_at,
            chat, chat_name, sender, msg_at, msg, shown, at, done_at
        FROM voice_notes",
    ),
    (
        "wa_chats",
        "plugin_messaging_wa_chats",
        "INSERT OR IGNORE INTO plugin_messaging_wa_chats (
            jid, kind, name, status, via, task, room, topics, \"by\", added, updated
        )
        SELECT jid, kind, name, status, via, task, room, topics, \"by\", added, updated
        FROM wa_chats",
    ),
    (
        "wa_msgs",
        "plugin_messaging_wa_msgs",
        "INSERT OR IGNORE INTO plugin_messaging_wa_msgs (
            chat, id, sender, who, text, at, from_me, asked, answered
        )
        SELECT chat, id, sender, who, text, at, from_me, asked, answered FROM wa_msgs",
    ),
    (
        "wa_sent",
        "plugin_messaging_wa_sent",
        "INSERT OR IGNORE INTO plugin_messaging_wa_sent (
            id, chat, name, at, text, msg, reply_to, room
        )
        SELECT id, chat, name, at, text, msg, reply_to, room FROM wa_sent",
    ),
];

async fn migrate_messaging(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, MESSAGING_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    for &(_, plugin_table, _) in MESSAGING_TABLE_COPIES {
        if !table_exists(conn, plugin_table).await? {
            return Ok(VerticalOutcome::TablesAbsent);
        }
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = 0_u64;
    for &(legacy_table, plugin_table, sql) in MESSAGING_TABLE_COPIES {
        rows_copied += copy_if_both_exist(&txn, legacy_table, plugin_table, sql).await?;
    }

    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:messaging:' || key, value
                FROM settings
                WHERE key IN (
                    'gmail', 'waOn', 'waState', 'waLink', 'waQr',
                    'waPending', 'waSent', 'slackSaved', 'macAt',
                    'slackPending', 'slackSent', 'newsWakes', 'mailAt'
                )"
                .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, MESSAGING_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_lab(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, LAB_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_lab_labels").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let rows_copied = copy_if_both_exist(
        &txn,
        "lab_labels",
        "plugin_lab_labels",
        "INSERT OR IGNORE INTO plugin_lab_labels (receipt_id, verdict, note, labeled_at)
        SELECT receipt_id, verdict, note, labeled_at FROM lab_labels",
    )
    .await?;

    stamp_migrated(&txn, LAB_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_memory(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, MEMORY_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_memory_corrections").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = copy_if_both_exist(
        &txn,
        "corrections",
        "plugin_memory_corrections",
        "INSERT OR IGNORE INTO plugin_memory_corrections (
            id, at, said, wrong, lesson, source, trial, trial_by, trial_at,
            rule, lesson_to_owner, triaged
        )
        SELECT
            id, at, said, wrong, lesson, source, trial, trial_by, trial_at,
            rule, lesson_to_owner, triaged
        FROM corrections",
    )
    .await?;

    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:memory:' || key, value
                FROM settings
                WHERE key = 'lessons'"
                    .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, MEMORY_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_theme(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, THEME_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_theme_changes").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = 0_u64;
    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:theme:' || key, value
                FROM settings
                WHERE key = 'theme' OR key LIKE 'theme:%'"
                    .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, THEME_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

const AGENTS_TABLE_COPIES: &[(&str, &str, &str)] = &[
    (
        "configured_agents",
        "plugin_agents_configured",
        "INSERT OR IGNORE INTO plugin_agents_configured (
            id, name, role, avatar, accent, persona, principal, dm_room_id,
            project_id, spend_cap_cents, spend_currency, enabled, worker_shell,
            created_at, updated_at, session_scope, home_space, principal_kind,
            reports_to, budget_limit_cents, budget_spent_cents, visibility_mode,
            escalation_policy, escalation_note, max_concurrent_threads, notification_mode
        )
        SELECT
            id, name, role, avatar, accent, persona, principal, dm_room_id,
            project_id, spend_cap_cents, spend_currency, enabled, worker_shell,
            created_at, updated_at, session_scope, home_space, principal_kind,
            reports_to, budget_limit_cents, budget_spent_cents, visibility_mode,
            escalation_policy, escalation_note, max_concurrent_threads, notification_mode
        FROM configured_agents",
    ),
    (
        "agent_channels",
        "plugin_agents_channels",
        "INSERT OR IGNORE INTO plugin_agents_channels (
            id, agent_id, position, kind, workspace, address, token_secret
        )
        SELECT id, agent_id, position, kind, workspace, address, token_secret
        FROM agent_channels",
    ),
    (
        "agent_tools",
        "plugin_agents_tools",
        "INSERT OR IGNORE INTO plugin_agents_tools (
            id, agent_id, position, kind, name, config
        )
        SELECT id, agent_id, position, kind, name, config FROM agent_tools",
    ),
    (
        "agent_accounts",
        "plugin_agents_accounts",
        "INSERT OR IGNORE INTO plugin_agents_accounts (
            id, agent_id, position, label, secret
        )
        SELECT id, agent_id, position, label, secret FROM agent_accounts",
    ),
    (
        "agent_threads",
        "plugin_agents_threads",
        "INSERT OR IGNORE INTO plugin_agents_threads (
            agent_id, channel, thread, last_seen, last_speaker, workspace
        )
        SELECT agent_id, channel, thread, last_seen, last_speaker, workspace
        FROM agent_threads",
    ),
    (
        "agent_cursors",
        "plugin_agents_cursors",
        "INSERT OR IGNORE INTO plugin_agents_cursors (
            scope_id, agent, last_seen_msg_id, updated_at
        )
        SELECT scope_id, agent, last_seen_msg_id, updated_at FROM agent_cursors",
    ),
    (
        "agent_spend",
        "plugin_agents_spend",
        "INSERT OR IGNORE INTO plugin_agents_spend (
            id, agent_id, request_id, amount_cents, month, at
        )
        SELECT id, agent_id, request_id, amount_cents, month, at FROM agent_spend",
    ),
    (
        "scope_agents",
        "plugin_agents_scope_roster",
        "INSERT OR IGNORE INTO plugin_agents_scope_roster (
            scope_id, agent, mode, lane_policy, role, added_by, added_at,
            share_past_messages, history_cutoff_message_id
        )
        SELECT
            scope_id, agent, mode, lane_policy, role, added_by, added_at,
            share_past_messages, history_cutoff_message_id
        FROM scope_agents",
    ),
    (
        "thread_delegation_groups",
        "plugin_agents_delegation_groups",
        "INSERT OR IGNORE INTO plugin_agents_delegation_groups (
            id, parent_thread_id, delegated_by_agent_id, rollup_policy,
            dependency_failure_policy, fail_fast, expected_count, summary_title,
            total_reserved_cents, rollup_claimed_at, rollup_message_id,
            rollup_wake_acked_at, created_at, closed_at
        )
        SELECT
            id, parent_thread_id, delegated_by_agent_id, rollup_policy,
            dependency_failure_policy, fail_fast, expected_count, summary_title,
            total_reserved_cents, rollup_claimed_at, rollup_message_id,
            rollup_wake_acked_at, created_at, closed_at
        FROM thread_delegation_groups",
    ),
];

async fn migrate_legacy_agents(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, AGENTS_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    for &(_, plugin_table, _) in AGENTS_TABLE_COPIES {
        if !table_exists(conn, plugin_table).await? {
            return Ok(VerticalOutcome::TablesAbsent);
        }
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = 0_u64;
    for &(legacy_table, plugin_table, sql) in AGENTS_TABLE_COPIES {
        rows_copied += copy_if_both_exist(&txn, legacy_table, plugin_table, sql).await?;
    }

    stamp_migrated(&txn, AGENTS_MIGRATED_KEY).await?;
    txn.commit().await?;
    Ok(VerticalOutcome::Migrated(rows_copied))
}

async fn migrate_provisioning(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, PROVISIONING_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }

    let txn = begin_write(conn).await?;
    let mut rows_copied = 0_u64;
    if table_exists(&txn, "settings").await? {
        let res = txn
            .execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT OR IGNORE INTO settings (key, value)
                SELECT 'plugin:provisioning:' || key, value
                FROM settings
                WHERE key IN ('provisioningRuns', 'cloudVms')"
                    .to_owned(),
            ))
            .await?;
        rows_copied += res.rows_affected();
    }

    stamp_migrated(&txn, PROVISIONING_MIGRATED_KEY).await?;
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

/// Copies any existing rows and settings from legacy Core vertical tables into plugin-owned
/// tables and namespaced settings for all 12 table-backed verticals (`notes`, `calendar`,
/// `health`, `family`, `routines`, `hands`, `calls`, `voice`, `messaging`, `lab`, `memory`,
/// `theme`).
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
    record_outcome(&mut report, "hands", migrate_hands(conn).await?);
    record_outcome(&mut report, "calls", migrate_calls(conn).await?);
    record_outcome(&mut report, "voice", migrate_voice(conn).await?);
    record_outcome(&mut report, "messaging", migrate_messaging(conn).await?);
    record_outcome(&mut report, "lab", migrate_lab(conn).await?);
    record_outcome(&mut report, "memory", migrate_memory(conn).await?);
    record_outcome(&mut report, "theme", migrate_theme(conn).await?);
    record_outcome(&mut report, "agents", migrate_legacy_agents(conn).await?);
    record_outcome(
        &mut report,
        "proactive",
        migrate_legacy_proactive(conn).await?,
    );

    Ok(report)
}

/// Losslessly copies 100% of rows from any existing legacy proactive plugin tables (`wake`,
/// `focus`, `perceive`, `routines`, `briefings`, `dark`) into `plugin_proactive_legacy_archive`
/// inside an atomic `BEGIN IMMEDIATE` transaction guarded by `plugin:proactive:legacy_migrated`.
async fn migrate_legacy_proactive(conn: &DatabaseConnection) -> Result<VerticalOutcome, DbError> {
    if is_marked_migrated(conn, PROACTIVE_MIGRATED_KEY).await? {
        return Ok(VerticalOutcome::AlreadyMigrated);
    }
    if !table_exists(conn, "plugin_proactive_legacy_archive").await? {
        return Ok(VerticalOutcome::TablesAbsent);
    }

    let tx = begin_write(conn).await?;
    if is_marked_migrated(&tx, PROACTIVE_MIGRATED_KEY).await? {
        tx.commit().await?;
        return Ok(VerticalOutcome::AlreadyMigrated);
    }

    let now_secs = jiff::Timestamp::now().as_second();
    let mut total_copied: u64 = 0;

    for &source_table in LEGACY_PROACTIVE_SOURCE_TABLES {
        if !table_exists(&tx, source_table).await? {
            continue;
        }
        // Inspect column names dynamically via PRAGMA table_info so every column is archived
        // losslessly into a JSON object without hardcoding per-table schemas.
        let pragma_sql = format!("PRAGMA table_info(\"{source_table}\")");
        let col_rows = tx
            .query_all_raw(Statement::from_string(DbBackend::Sqlite, pragma_sql))
            .await?;
        let mut cols: Vec<String> = Vec::with_capacity(col_rows.len());
        for row in col_rows {
            if let Ok(name) = row.try_get::<String>("", "name") {
                cols.push(name);
            }
        }
        if cols.is_empty() {
            continue;
        }

        let json_args: String = cols
            .iter()
            .map(|c| {
                let escaped_lit = c.replace('\'', "''");
                let escaped_id = c.replace('"', "\"\"");
                format!("'{escaped_lit}', \"{escaped_id}\"")
            })
            .collect::<Vec<_>>()
            .join(", ");

        let insert_sql = format!(
            "INSERT OR IGNORE INTO plugin_proactive_legacy_archive (source_table, row_key, row_json, migrated_at)
             SELECT ?, CAST(rowid AS TEXT), json_object({json_args}), ?
             FROM \"{source_table}\""
        );
        let res = tx
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                insert_sql,
                vec![source_table.into(), now_secs.into()],
            ))
            .await?;
        total_copied = total_copied.saturating_add(res.rows_affected());
    }

    stamp_migrated(&tx, PROACTIVE_MIGRATED_KEY).await?;
    tx.commit().await?;
    Ok(VerticalOutcome::Migrated(total_copied))
}

/// Copies legacy Core `provisioningRuns` and `cloudVms` settings into `plugin:provisioning:*`
/// once in an atomic `BEGIN IMMEDIATE` transaction guarded by `plugin:provisioning:legacy_migrated`.
///
/// Invoked explicitly when the `provisioning` plugin initializes (since it owns no custom SQL
/// tables), ensuring 0-plugin boots never touch or stamp provisioning settings.
///
/// # Errors
///
/// [`DbError`] if SQLite fails.
pub(crate) async fn migrate_legacy_provisioning_settings(
    conn: &DatabaseConnection,
) -> Result<LegacyVerticalsMigrationReport, DbError> {
    let mut report = LegacyVerticalsMigrationReport::default();
    record_outcome(
        &mut report,
        "provisioning",
        migrate_provisioning(conn).await?,
    );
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

    #[expect(
        clippy::too_many_lines,
        reason = "creates all 12 table-backed vertical plugin schemas for end-to-end migration verification"
    )]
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
                "CREATE TABLE plugin_hands_chrome_devices (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL,
                    label TEXT,
                    token TEXT NOT NULL,
                    email TEXT,
                    machine TEXT,
                    os TEXT,
                    version TEXT,
                    agent TEXT,
                    ext TEXT,
                    created_at INTEGER NOT NULL,
                    last_seen_at INTEGER,
                    revoked_at INTEGER
                )",
                "CREATE TABLE plugin_calls_records (
                    id TEXT PRIMARY KEY NOT NULL,
                    title TEXT NOT NULL,
                    task INTEGER,
                    room_id INTEGER NOT NULL,
                    status TEXT NOT NULL,
                    tracks TEXT NOT NULL DEFAULT '[]',
                    source TEXT,
                    transcript TEXT,
                    error TEXT,
                    seconds REAL,
                    at INTEGER NOT NULL,
                    done_at INTEGER,
                    audio_gone INTEGER NOT NULL DEFAULT 0
                )",
                "CREATE TABLE plugin_calls_lines (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    call_id TEXT NOT NULL,
                    track TEXT NOT NULL,
                    t REAL NOT NULL,
                    text TEXT NOT NULL,
                    lang TEXT,
                    sure INTEGER NOT NULL DEFAULT 0,
                    at INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_calls_hints (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    call_id TEXT NOT NULL,
                    t REAL,
                    text TEXT NOT NULL,
                    at INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_voice_sessions (
                    session_id TEXT PRIMARY KEY NOT NULL,
                    kind TEXT NOT NULL,
                    room_id INTEGER,
                    seconds REAL,
                    summary TEXT,
                    created_at_secs INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_messaging_slack (
                    id TEXT PRIMARY KEY NOT NULL,
                    workspace TEXT NOT NULL,
                    who TEXT NOT NULL,
                    body TEXT NOT NULL,
                    at INTEGER NOT NULL,
                    from_me INTEGER NOT NULL DEFAULT 0,
                    sender TEXT,
                    channel TEXT
                )",
                "CREATE TABLE plugin_messaging_mail (
                    id TEXT PRIMARY KEY NOT NULL,
                    account TEXT NOT NULL,
                    chat TEXT NOT NULL,
                    who TEXT NOT NULL,
                    sender TEXT NOT NULL,
                    from_me INTEGER NOT NULL DEFAULT 0,
                    subject TEXT NOT NULL,
                    body TEXT NOT NULL,
                    at INTEGER NOT NULL,
                    got INTEGER NOT NULL,
                    loud INTEGER NOT NULL DEFAULT 1,
                    thread TEXT
                )",
                "CREATE TABLE plugin_messaging_voice_notes (
                    id TEXT PRIMARY KEY NOT NULL,
                    source TEXT NOT NULL,
                    ref TEXT NOT NULL,
                    name TEXT,
                    seconds REAL,
                    status TEXT NOT NULL DEFAULT 'new',
                    text TEXT,
                    error TEXT,
                    tries INTEGER NOT NULL DEFAULT 0,
                    next_at INTEGER,
                    chat TEXT,
                    chat_name TEXT,
                    sender TEXT,
                    msg_at INTEGER,
                    msg TEXT,
                    shown TEXT,
                    at INTEGER NOT NULL,
                    done_at INTEGER
                )",
                "CREATE TABLE plugin_messaging_wa_chats (
                    jid TEXT PRIMARY KEY NOT NULL,
                    kind TEXT NOT NULL,
                    name TEXT,
                    status TEXT NOT NULL DEFAULT 'pending',
                    via TEXT,
                    task INTEGER,
                    room INTEGER,
                    topics TEXT,
                    \"by\" TEXT,
                    added INTEGER NOT NULL,
                    updated INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_messaging_wa_msgs (
                    chat TEXT NOT NULL,
                    id TEXT NOT NULL,
                    sender TEXT,
                    who TEXT,
                    text TEXT,
                    at INTEGER NOT NULL,
                    from_me INTEGER NOT NULL DEFAULT 0,
                    asked INTEGER NOT NULL DEFAULT 0,
                    answered INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (chat, id)
                )",
                "CREATE TABLE plugin_messaging_wa_sent (
                    id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
                    chat TEXT NOT NULL,
                    name TEXT,
                    at INTEGER NOT NULL,
                    text TEXT NOT NULL,
                    msg TEXT,
                    reply_to TEXT,
                    room INTEGER
                )",
                "CREATE TABLE plugin_lab_labels (
                    receipt_id TEXT PRIMARY KEY NOT NULL,
                    verdict TEXT NOT NULL,
                    note TEXT,
                    labeled_at INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_memory_corrections (
                    id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
                    at INTEGER NOT NULL,
                    said TEXT NOT NULL,
                    wrong TEXT NOT NULL,
                    lesson TEXT,
                    source TEXT NOT NULL,
                    trial TEXT,
                    trial_by TEXT,
                    trial_at INTEGER,
                    rule INTEGER,
                    lesson_to_owner TEXT,
                    triaged TEXT
                )",
                "CREATE TABLE plugin_theme_changes (
                    change_id TEXT PRIMARY KEY NOT NULL,
                    preset TEXT NOT NULL,
                    appearance TEXT NOT NULL,
                    accent TEXT,
                    source TEXT NOT NULL,
                    created_at_secs INTEGER NOT NULL
                )",
            ],
        )
        .await;
        create_agents_plugin_tables(conn).await;
    }

    #[expect(
        clippy::too_many_lines,
        reason = "creates all 9 agents plugin target tables for end-to-end migration verification"
    )]
    async fn create_agents_plugin_tables(conn: &DatabaseConnection) {
        exec_all(
            conn,
            &[
                "CREATE TABLE plugin_agents_configured (
                    id TEXT PRIMARY KEY NOT NULL,
                    name TEXT NOT NULL,
                    role TEXT,
                    avatar TEXT,
                    accent TEXT,
                    persona TEXT,
                    principal TEXT NOT NULL,
                    dm_room_id INTEGER,
                    project_id INTEGER,
                    spend_cap_cents INTEGER,
                    spend_currency TEXT,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    worker_shell INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    session_scope TEXT NOT NULL DEFAULT 'per_channel',
                    home_space INTEGER NOT NULL DEFAULT 1,
                    principal_kind TEXT NOT NULL DEFAULT 'internal_specialist',
                    reports_to TEXT,
                    budget_limit_cents INTEGER,
                    budget_spent_cents INTEGER NOT NULL DEFAULT 0,
                    visibility_mode TEXT NOT NULL DEFAULT 'auto',
                    escalation_policy TEXT NOT NULL DEFAULT 'one_hop',
                    escalation_note TEXT,
                    max_concurrent_threads INTEGER NOT NULL DEFAULT 4,
                    notification_mode TEXT NOT NULL DEFAULT 'all'
                )",
                "CREATE TABLE plugin_agents_channels (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    agent_id TEXT NOT NULL,
                    position INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    workspace TEXT,
                    address TEXT NOT NULL,
                    token_secret TEXT
                )",
                "CREATE TABLE plugin_agents_tools (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    agent_id TEXT NOT NULL,
                    position INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    name TEXT NOT NULL,
                    config TEXT
                )",
                "CREATE TABLE plugin_agents_accounts (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    agent_id TEXT NOT NULL,
                    position INTEGER NOT NULL,
                    label TEXT NOT NULL,
                    secret TEXT NOT NULL
                )",
                "CREATE TABLE plugin_agents_threads (
                    agent_id TEXT NOT NULL,
                    channel TEXT NOT NULL,
                    thread TEXT NOT NULL,
                    last_seen INTEGER NOT NULL,
                    last_speaker TEXT,
                    workspace TEXT,
                    PRIMARY KEY (agent_id, channel, thread)
                )",
                "CREATE TABLE plugin_agents_cursors (
                    scope_id INTEGER NOT NULL,
                    agent TEXT NOT NULL,
                    last_seen_msg_id INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (scope_id, agent)
                )",
                "CREATE TABLE plugin_agents_spend (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    agent_id TEXT NOT NULL,
                    request_id INTEGER NOT NULL UNIQUE,
                    amount_cents INTEGER NOT NULL,
                    month TEXT NOT NULL,
                    at INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_agents_scope_roster (
                    scope_id INTEGER NOT NULL,
                    agent TEXT NOT NULL,
                    mode TEXT NOT NULL,
                    lane_policy TEXT NOT NULL DEFAULT 'per_channel',
                    role TEXT NOT NULL DEFAULT 'member',
                    added_by TEXT,
                    added_at INTEGER NOT NULL,
                    share_past_messages INTEGER NOT NULL DEFAULT 1,
                    history_cutoff_message_id INTEGER,
                    PRIMARY KEY (scope_id, agent)
                )",
                "CREATE TABLE plugin_agents_delegation_groups (
                    id TEXT PRIMARY KEY NOT NULL,
                    parent_thread_id INTEGER NOT NULL,
                    delegated_by_agent_id TEXT NOT NULL,
                    rollup_policy TEXT NOT NULL DEFAULT 'on_all_siblings_terminal',
                    dependency_failure_policy TEXT NOT NULL DEFAULT 'cancel_dependents',
                    fail_fast INTEGER NOT NULL DEFAULT 0,
                    expected_count INTEGER NOT NULL,
                    summary_title TEXT,
                    total_reserved_cents INTEGER NOT NULL DEFAULT 0,
                    rollup_claimed_at INTEGER,
                    rollup_message_id INTEGER,
                    rollup_wake_acked_at INTEGER,
                    created_at INTEGER NOT NULL,
                    closed_at INTEGER
                )",
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn zero_plugin_boot_skips_all_thirteen_verticals_without_stamping_markers() {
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
            vec![
                "notes",
                "calendar",
                "health",
                "family",
                "routines",
                "hands",
                "calls",
                "voice",
                "messaging",
                "lab",
                "memory",
                "theme",
                "agents",
                "proactive",
            ]
        );

        for key in [
            NOTES_MIGRATED_KEY,
            CALENDAR_MIGRATED_KEY,
            HEALTH_MIGRATED_KEY,
            FAMILY_MIGRATED_KEY,
            ROUTINES_MIGRATED_KEY,
            HANDS_MIGRATED_KEY,
            PROVISIONING_MIGRATED_KEY,
            CALLS_MIGRATED_KEY,
            VOICE_MIGRATED_KEY,
            MESSAGING_MIGRATED_KEY,
            LAB_MIGRATED_KEY,
            MEMORY_MIGRATED_KEY,
            THEME_MIGRATED_KEY,
            AGENTS_MIGRATED_KEY,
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
        reason = "seeds and verifies lossless copy across all 13 verticals and idempotency"
    )]
    async fn migrates_all_thirteen_verticals_losslessly_and_is_idempotent() {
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
                    ('newsWakes', 'false'),
                    ('browserHold', '{\"until\":\"2026-10-20T15:00:00Z\"}'),
                    ('macApps', '[\"Safari\",\"Notes\"]'),
                    ('provisioningRuns', '[{\"id\":\"run-1\"}]'),
                    ('cloudVms', '[{\"id\":\"vm-1\"}]'),
                    ('lastCall', '{\"report\":\"Ten minutes\",\"transcript\":\"Hi\"}'),
                    ('gmail', '{\"work\":{\"email\":\"work@example.com\"}}'),
                    ('waOn', 'true'),
                    ('waState', '{\"state\":\"open\"}'),
                    ('waLink', '{\"code\":\"1234\"}'),
                    ('waQr', '{\"svg\":\"<svg/>\"}'),
                    ('waPending', '{}'),
                    ('waSent', '{}'),
                    ('slackSaved', '{\"acme\":null}'),
                    ('macAt', '\"2026-10-20T10:00:00Z\"'),
                    ('slackPending', '{}'),
                    ('slackSent', '{}'),
                    ('context', '{\"at\":\"2026-10-20T10:00:00Z\"}'),
                    ('mailAt', '\"2026-10-20T10:00:00Z\"'),
                    ('lessons', '[{\"id\":1,\"text\":\"Check first\",\"at\":\"2026-10-20T10:00:00Z\"}]'),
                    ('theme', '{\"preset\":\"green\",\"appearance\":\"dark\"}'),
                    ('theme:sam', '{\"preset\":\"blue\",\"appearance\":\"light\"}')",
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
                "INSERT INTO chrome_devices (
                    id, name, label, token, email, machine, os, version, agent, ext,
                    created_at, seen_at, revoked_at
                 )
                 VALUES (
                    1, 'work', 'Work Chrome', 'tok-hash', 'owner@example.com',
                    'macbook', 'macOS', '1.0', 'Chrome/130', 'ext-1', 1000, 2000, NULL
                 )",
                "INSERT INTO calls (
                    id, title, task, room_id, status, tracks, source, transcript,
                    error, seconds, at, done_at, audio_gone
                 )
                 VALUES (
                    'call-0001', 'Weekly Sync', NULL, 1, 'done', '[]', NULL,
                    'calls/call-0001.md', NULL, 180.5, 1000, 2000, 0
                 )",
                "INSERT INTO call_lines (id, call_id, track, t, text, lang, sure, at)
                 VALUES (1, 'call-0001', 'mic', 12.5, 'Hello team', 'en', 1, 1500)",
                "INSERT INTO call_hints (id, call_id, t, text, at)
                 VALUES (1, 'call-0001', 15.0, 'Ask about timeline', 1600)",
                "INSERT INTO slack (id, workspace, who, body, at, from_me, sender, channel)
                 VALUES ('acme:C1:1.0', 'acme', '#eng', 'Shipped', 1000, 0, 'Dev', 'C1')",
                "INSERT INTO mail (
                    id, account, chat, who, sender, from_me, subject, body, at, got, loud, thread
                 )
                 VALUES (
                    'work:m1', 'work', 'email:work:ops@example.com', 'Ops',
                    'Ops <ops@example.com>', 0, 'Status', 'All green', 1000, 1100, 1, 'th-1'
                 )",
                "INSERT INTO voice_notes (
                    id, source, ref, name, seconds, status, text, error, tries, next_at,
                    chat, chat_name, sender, msg_at, msg, shown, at, done_at
                 )
                 VALUES (
                    'wa:vn-1', 'whatsapp', 'msg-1', 'audio.ogg', 10.0, 'done',
                    'Bring snacks', NULL, 1, NULL, 'wa:1', 'Family', 'Alex', 900,
                    'm1', 'shown', 1000, 1200
                 )",
                "INSERT INTO wa_chats (
                    jid, kind, name, status, via, task, room, topics, \"by\", added, updated
                 )
                 VALUES (
                    'group123@example.com', 'group', 'Book Club', 'allowed', '123', NULL, 1,
                    'books', 'owner', 1000, 1100
                 )",
                "INSERT INTO wa_msgs (chat, id, sender, who, text, at, from_me, asked, answered)
                 VALUES ('group123@example.com', 'm-1', 'Alex', 'Alex', 'Friday?', 1000, 0, 1, 0)",
                "INSERT INTO wa_sent (id, chat, name, at, text, msg, reply_to, room)
                 VALUES (1, 'group123@example.com', 'Book Club', 1200, 'Yes!', 'm-2', 'm-1', 1)",
                "INSERT INTO lab_labels (receipt_id, verdict, note, labeled_at)
                 VALUES ('perceive:d-1', 'right', 'solid call', 1500)",
                "INSERT INTO corrections (
                    id, at, said, wrong, lesson, source, trial, trial_by, trial_at,
                    rule, lesson_to_owner, triaged
                 )
                 VALUES (
                    1, 1000, 'check first', 'guessed', 'Always check first.', 'assistant',
                    'kept', 'owner', 2000, 1, 'I check first now.', 'correction'
                 )",
            ],
        )
        .await;

        // 2. Create all 12 table-backed plugin target schemas.
        create_all_plugin_tables(&conn).await;

        // 3. First run copies all 12 table-backed verticals + provisioning losslessly.
        let first = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(
            first.migrated_plugins,
            vec![
                "notes",
                "calendar",
                "health",
                "family",
                "routines",
                "hands",
                "calls",
                "voice",
                "messaging",
                "lab",
                "memory",
                "theme",
                "agents",
            ]
        );
        assert_eq!(first.already_migrated_plugins, Vec::<String>::new());
        assert_eq!(first.absent_plugins, vec!["proactive"]);
        // Wave 1: notes (3) + calendar (6) + health (8) + family (2) + routines (3) = 22
        // Wave 2/3 table-backed:
        //   hands: 1 chrome_device + 2 settings = 3
        //   calls: 1 call + 1 line + 1 hint = 3
        //   voice: 1 setting = 1
        //   messaging: 6 table rows + 13 settings = 19
        // Wave 4/5 table-backed:
        //   lab: 1 lab_label = 1
        //   memory: 1 correction + 1 lessons setting = 2
        //   theme: 2 settings (theme, theme:sam) = 2
        // Agents: seeded default `main` row in configured_agents (+ any seeded scope_agents)
        let agents_seeded = scalar_i64(&conn, "SELECT COUNT(*) FROM configured_agents").await
            + scalar_i64(&conn, "SELECT COUNT(*) FROM scope_agents").await;
        assert_eq!(
            first.rows_copied,
            53 + u64::try_from(agents_seeded).unwrap()
        );

        // Provisioning runs explicitly on plugin init (2 settings: provisioningRuns + cloudVms).
        let prov_first = migrate_legacy_provisioning_settings(&conn).await.unwrap();
        assert_eq!(prov_first.migrated_plugins, vec!["provisioning"]);
        assert_eq!(prov_first.rows_copied, 2);

        // Verify Wave 1 migrated rows.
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
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_calendar_days").await,
            2
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_health_days").await,
            1
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_health_screentime").await,
            1
        );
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
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_routines_kv").await,
            3
        );

        // Verify Wave 2/3 Hands migrated rows + settings (including seen_at -> last_seen_at).
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT last_seen_at FROM plugin_hands_chrome_devices WHERE id = 1"
            )
            .await,
            2000
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT email FROM plugin_hands_chrome_devices WHERE id = 1"
            )
            .await
            .as_deref(),
            Some("owner@example.com")
        );
        for key in ["plugin:hands:browserHold", "plugin:hands:macApps"] {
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

        // Verify Wave 2/3 Provisioning settings.
        for key in [
            "plugin:provisioning:provisioningRuns",
            "plugin:provisioning:cloudVms",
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

        // Verify Wave 2/3 Calls rows.
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_calls_records").await,
            1
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_calls_lines").await,
            1
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_calls_hints").await,
            1
        );

        // Verify Wave 2/3 Voice setting.
        assert!(
            scalar_str(
                &conn,
                "SELECT value FROM settings WHERE key = 'plugin:voice:lastCall'"
            )
            .await
            .is_some()
        );

        // Verify Wave 2/3 Messaging tables & settings.
        for table in [
            "plugin_messaging_slack",
            "plugin_messaging_mail",
            "plugin_messaging_voice_notes",
            "plugin_messaging_wa_chats",
            "plugin_messaging_wa_msgs",
            "plugin_messaging_wa_sent",
        ] {
            assert_eq!(
                scalar_i64(&conn, &format!("SELECT COUNT(*) FROM {table}")).await,
                1,
                "missing migrated row in {table}"
            );
        }
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT \"by\" FROM plugin_messaging_wa_chats WHERE jid = 'group123@example.com'"
            )
            .await
            .as_deref(),
            Some("owner")
        );
        for key in [
            "plugin:messaging:gmail",
            "plugin:messaging:waOn",
            "plugin:messaging:waState",
            "plugin:messaging:waLink",
            "plugin:messaging:waQr",
            "plugin:messaging:waPending",
            "plugin:messaging:waSent",
            "plugin:messaging:slackSaved",
            "plugin:messaging:macAt",
            "plugin:messaging:slackPending",
            "plugin:messaging:slackSent",
            "plugin:messaging:newsWakes",
            "plugin:messaging:mailAt",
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

        // Verify Wave 4/5 Lab, Memory, and Theme rows & settings.
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT verdict FROM plugin_lab_labels WHERE receipt_id = 'perceive:d-1'"
            )
            .await
            .as_deref(),
            Some("right")
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT note FROM plugin_lab_labels WHERE receipt_id = 'perceive:d-1'"
            )
            .await
            .as_deref(),
            Some("solid call")
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT labeled_at FROM plugin_lab_labels WHERE receipt_id = 'perceive:d-1'"
            )
            .await,
            1500
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_memory_corrections").await,
            1
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT triaged FROM plugin_memory_corrections WHERE id = 1"
            )
            .await
            .as_deref(),
            Some("correction")
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT lesson_to_owner FROM plugin_memory_corrections WHERE id = 1"
            )
            .await
            .as_deref(),
            Some("I check first now.")
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT rule FROM plugin_memory_corrections WHERE id = 1"
            )
            .await,
            1
        );
        for key in [
            "plugin:memory:lessons",
            "plugin:theme:theme",
            "plugin:theme:theme:sam",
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

        // Legacy tables are preserved intact (never dropped).
        for table in [
            "notes",
            "calendar_days",
            "health",
            "screentime",
            "family_rooms",
            "chrome_devices",
            "calls",
            "call_lines",
            "call_hints",
            "slack",
            "mail",
            "voice_notes",
            "wa_chats",
            "wa_msgs",
            "wa_sent",
            "lab_labels",
            "corrections",
        ] {
            assert!(
                scalar_i64(&conn, &format!("SELECT COUNT(*) FROM {table}")).await >= 1,
                "legacy table {table} must remain intact"
            );
        }

        // 4. Second run is an idempotent zero-cost no-op across all 13 verticals.
        let second = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(second.rows_copied, 0);
        assert_eq!(second.migrated_plugins, Vec::<String>::new());
        assert_eq!(second.absent_plugins, vec!["proactive"]);
        assert_eq!(
            second.already_migrated_plugins,
            vec![
                "notes",
                "calendar",
                "health",
                "family",
                "routines",
                "hands",
                "calls",
                "voice",
                "messaging",
                "lab",
                "memory",
                "theme",
                "agents",
            ]
        );

        let prov_second = migrate_legacy_provisioning_settings(&conn).await.unwrap();
        assert_eq!(prov_second.rows_copied, 0);
        assert_eq!(prov_second.already_migrated_plugins, vec!["provisioning"]);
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
                "INSERT INTO settings (key, value) VALUES
                    ('routines', '[{\"at\":\"08:00\",\"what\":\"Hi\"}]'),
                    ('lastCall', '{\"report\":\"Done\",\"transcript\":\"Ok\"}')",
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
            vec![
                "calendar",
                "health",
                "family",
                "routines",
                "hands",
                "calls",
                "voice",
                "messaging",
                "lab",
                "memory",
                "theme",
                "agents",
                "proactive",
            ]
        );
        assert_eq!(first.rows_copied, 1);

        // Later dynamically enabling `routines`, `voice`, and `theme` migrates only those three.
        exec_all(
            &conn,
            &[
                "INSERT INTO settings (key, value) VALUES ('theme', '{\"preset\":\"paper\"}')",
                "CREATE TABLE plugin_routines_kv (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)",
                "CREATE TABLE plugin_voice_sessions (
                    session_id TEXT PRIMARY KEY NOT NULL,
                    kind TEXT NOT NULL,
                    room_id INTEGER,
                    seconds REAL,
                    summary TEXT,
                    created_at_secs INTEGER NOT NULL
                )",
                "CREATE TABLE plugin_theme_changes (
                    change_id TEXT PRIMARY KEY NOT NULL,
                    preset TEXT NOT NULL,
                    appearance TEXT NOT NULL,
                    accent TEXT,
                    source TEXT NOT NULL,
                    created_at_secs INTEGER NOT NULL
                )",
            ],
        )
        .await;
        let second = migrate_legacy_verticals_to_plugin_tables(&conn)
            .await
            .unwrap();
        assert_eq!(second.already_migrated_plugins, vec!["notes"]);
        assert_eq!(second.migrated_plugins, vec!["routines", "voice", "theme"]);
        assert_eq!(
            second.absent_plugins,
            vec![
                "calendar",
                "health",
                "family",
                "hands",
                "calls",
                "messaging",
                "lab",
                "memory",
                "agents",
                "proactive",
            ]
        );
        assert_eq!(second.rows_copied, 3);
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "seeds and verifies 100% lossless 9-table copy, idempotency, and 0-plugin no-op for agents"
    )]
    async fn migrates_all_nine_agents_tables_losslessly_and_is_idempotent() {
        let conn = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        conn.execute_unprepared("PRAGMA foreign_keys = ON;")
            .await
            .unwrap();
        Migrator::up(&conn, None).await.unwrap();

        // 0-plugin boot: plugin_agents_* tables absent -> zero-op, marker not stamped.
        let absent = migrate_legacy_agents(&conn).await.unwrap();
        assert!(matches!(absent, VerticalOutcome::TablesAbsent));
        assert!(
            scalar_str(
                &conn,
                &format!("SELECT value FROM settings WHERE key = '{AGENTS_MIGRATED_KEY}'")
            )
            .await
            .is_none()
        );

        // Seed all 9 legacy Core agent / roster / delegation tables with rich columns.
        exec_all(
            &conn,
            &[
                "INSERT INTO rooms (id, name, created_at, parent, space_id, visibility, kind)
                 VALUES (40, 'Scout DM', 1000, NULL, 1, 'private', 'ongoing'),
                        (41, 'Delegation Parent', 1100, 1, 1, 'private', 'bounded')",
                "INSERT INTO messages (id, room_id, author, text, created_at)
                 VALUES (100, 41, 'assistant', 'Rollup ready', 1200)",
                "INSERT INTO configured_agents (
                    id, name, role, avatar, accent, persona, principal, dm_room_id,
                    project_id, spend_cap_cents, spend_currency, enabled, worker_shell,
                    created_at, updated_at, session_scope, home_space, principal_kind,
                    reports_to, budget_limit_cents, budget_spent_cents, visibility_mode,
                    escalation_policy, escalation_note, max_concurrent_threads, notification_mode
                 ) VALUES (
                    'scout', 'Scout', 'Research lead', 'compass', '#10b981',
                    'Stay concise and verify sources.', 'the owner', 40,
                    NULL, 5000, 'USD', 1, 1,
                    1000, 2000, 'per_channel', 1, 'internal_specialist',
                    'main', 10000, 250, 'team_drawer',
                    'one_hop', 'watching budget', 6, 'mentions'
                 )",
                "INSERT INTO agent_channels (
                    id, agent_id, position, kind, workspace, address, token_secret
                 ) VALUES (1, 'scout', 0, 'slack', 'T123', 'C999', 'agent-scout-slack')",
                "INSERT INTO agent_tools (id, agent_id, position, kind, name, config)
                 VALUES (1, 'scout', 0, 'server', 'watch', '{\"limit\":5}')",
                "INSERT INTO agent_accounts (id, agent_id, position, label, secret)
                 VALUES (1, 'scout', 0, 'github', 'scout-gh-token')",
                "INSERT INTO agent_threads (
                    agent_id, channel, thread, last_seen, last_speaker, workspace
                 ) VALUES ('scout', 'C999', '1700000000.000100', 1500, 'U123', 'T123')",
                "INSERT INTO agent_cursors (scope_id, agent, last_seen_msg_id, updated_at)
                 VALUES (41, 'scout', 100, 1600)",
                "INSERT INTO approval_requests (
                    id, agent_id, kind, target, summary, text, payload_hash, approver,
                    amount_cents, task_id, state, created_at
                 ) VALUES (
                    77, 'scout', 'payment', 'vendor@example.com', 'Buy domain', NULL,
                    X'01020304', 'owner', 1200, NULL, 'used', 1300
                 )",
                "INSERT INTO agent_spend (id, agent_id, request_id, amount_cents, month, at)
                 VALUES (1, 'scout', 77, 1200, '2026-10', 1400)",
                "INSERT INTO scope_agents (
                    scope_id, agent, mode, lane_policy, role, added_by, added_at,
                    share_past_messages, history_cutoff_message_id
                 ) VALUES (41, 'scout', 'active', 'per_channel', 'member', 'owner', 1150, 0, 100)",
                "INSERT INTO thread_delegation_groups (
                    id, parent_thread_id, delegated_by_agent_id, rollup_policy,
                    dependency_failure_policy, fail_fast, expected_count, summary_title,
                    total_reserved_cents, rollup_claimed_at, rollup_message_id,
                    rollup_wake_acked_at, created_at, closed_at
                 ) VALUES (
                    'grp-1', 41, 'main', 'on_all_siblings_terminal',
                    'cancel_dependents', 1, 2, 'Parallel Audit',
                    500, 1700, 100, 1800, 1250, 1900
                 )",
            ],
        )
        .await;

        // Create all 9 plugin_agents_* target tables and run lossless migrator.
        create_agents_plugin_tables(&conn).await;
        let first = migrate_legacy_agents(&conn).await.unwrap();
        let expected_agents = scalar_i64(&conn, "SELECT COUNT(*) FROM configured_agents").await;
        let expected_rosters = scalar_i64(&conn, "SELECT COUNT(*) FROM scope_agents").await;
        let expected_total = u64::try_from(expected_agents + expected_rosters + 7).unwrap();
        assert!(
            matches!(first, VerticalOutcome::Migrated(n) if n == expected_total),
            "expected {expected_total} copied rows"
        );

        // Verify exact row counts and key column fidelity across all 9 plugin tables.
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_agents_configured").await,
            expected_agents
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT avatar || '|' || accent || '|' || reports_to || '|' || notification_mode
                 FROM plugin_agents_configured WHERE id = 'scout'"
            )
            .await
            .as_deref(),
            Some("compass|#10b981|main|mentions")
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT budget_limit_cents FROM plugin_agents_configured WHERE id = 'scout'"
            )
            .await,
            10000
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT address FROM plugin_agents_channels WHERE id = 1"
            )
            .await
            .as_deref(),
            Some("C999")
        );
        assert_eq!(
            scalar_str(&conn, "SELECT name FROM plugin_agents_tools WHERE id = 1")
                .await
                .as_deref(),
            Some("watch")
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT secret FROM plugin_agents_accounts WHERE id = 1"
            )
            .await
            .as_deref(),
            Some("scout-gh-token")
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT workspace FROM plugin_agents_threads WHERE agent_id = 'scout'"
            )
            .await
            .as_deref(),
            Some("T123")
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT last_seen_msg_id FROM plugin_agents_cursors WHERE scope_id = 41 AND agent = 'scout'"
            )
            .await,
            100
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT amount_cents FROM plugin_agents_spend WHERE request_id = 77"
            )
            .await,
            1200
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT history_cutoff_message_id FROM plugin_agents_scope_roster WHERE scope_id = 41 AND agent = 'scout'"
            )
            .await,
            100
        );
        assert_eq!(
            scalar_str(
                &conn,
                "SELECT summary_title FROM plugin_agents_delegation_groups WHERE id = 'grp-1'"
            )
            .await
            .as_deref(),
            Some("Parallel Audit")
        );

        // Marker is stamped and second run is an idempotent no-op.
        assert_eq!(
            scalar_str(
                &conn,
                &format!("SELECT value FROM settings WHERE key = '{AGENTS_MIGRATED_KEY}'")
            )
            .await
            .as_deref(),
            Some("1")
        );
        let second = migrate_legacy_agents(&conn).await.unwrap();
        assert!(matches!(second, VerticalOutcome::AlreadyMigrated));
        assert_eq!(
            scalar_i64(&conn, "SELECT COUNT(*) FROM plugin_agents_configured").await,
            expected_agents
        );
    }
}
