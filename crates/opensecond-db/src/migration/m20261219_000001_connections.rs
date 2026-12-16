//! Connections, PR 1 (ADR 0046): what the server composes over the connector and runtime
//! libraries, and nothing those libraries already keep.
//!
//! - `spaces` gains `slug`, `description`, `accent` and `default_model`, each optional.
//! - `space_bindings`: the `opensecond-rebac` tuples that bind a connection, a Chrome profile,
//!   a device or a provider account to a Space (`<object>#space@space:<id>`), one row per tuple.
//!   "All Spaces" is one row per Space, never a wildcard, so a new Space widens nothing.
//! - `connection_policies`: each connection's `opensecond-capability` scoped rule per action group
//!   (`allow`, `ask` or `never`), kept apart from any credential so signing in again keeps it.
//! - `connection_states`: the lifecycle (pause, snooze, label, scope) of connections whose own
//!   subsystem keeps none (Chrome profiles, the Mac helper, the legacy messaging accounts).
//! - `action_ledger`: one append-only row per gate decision. Triggers refuse every `UPDATE` and
//!   `DELETE`, so a row, once written, stays as written.
//!
//! New tables and nullable columns only: existing databases gain them empty, and every existing
//! connection keeps working as before (no binding reads as the Personal Space, no policy as the
//! group's default).

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::{string_null, text_null};

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const CREATE: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS space_bindings (
        object      TEXT    NOT NULL,
        space_id    INTEGER NOT NULL REFERENCES spaces (id) ON DELETE CASCADE,
        created_at  INTEGER NOT NULL,
        PRIMARY KEY (object, space_id)
    )",
    "CREATE INDEX IF NOT EXISTS idx_space_bindings_space ON space_bindings (space_id)",
    "CREATE TABLE IF NOT EXISTS connection_policies (
        connection_id TEXT    NOT NULL,
        action_group  TEXT    NOT NULL,
        policy        TEXT    NOT NULL CHECK (policy IN ('allow','ask','never')),
        rule          TEXT    NOT NULL,
        updated_at    INTEGER NOT NULL,
        PRIMARY KEY (connection_id, action_group)
    )",
    "CREATE TABLE IF NOT EXISTS connection_states (
        connection_id TEXT    NOT NULL PRIMARY KEY,
        label         TEXT,
        paused_at     INTEGER,
        paused_by     TEXT,
        snoozed_until INTEGER,
        scope         TEXT,
        updated_at    INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS action_ledger (
        id             INTEGER PRIMARY KEY,
        at_ms          INTEGER NOT NULL,
        connection_id  TEXT    NOT NULL,
        kind           TEXT    NOT NULL CHECK (kind IN ('app','mcp','ai','device')),
        action_group   TEXT    NOT NULL,
        tool           TEXT    NOT NULL,
        space_id       TEXT    NOT NULL,
        scope_id       TEXT,
        task_id        TEXT,
        agent_id       TEXT    NOT NULL,
        inbound_client TEXT,
        decision       TEXT    NOT NULL CHECK (decision IN
                         ('allowed','asked','approved','declined','never','paused','auth_expired','space_denied')),
        approval_id    TEXT,
        standing_ok    INTEGER NOT NULL DEFAULT 0,
        as_owner       INTEGER NOT NULL DEFAULT 0,
        outcome        TEXT    CHECK (outcome IN ('ok','error')),
        error          TEXT,
        payload_digest BLOB
    )",
    "CREATE INDEX IF NOT EXISTS action_ledger_by_connection ON action_ledger (connection_id, at_ms)",
    "CREATE INDEX IF NOT EXISTS action_ledger_by_time ON action_ledger (at_ms)",
    "CREATE TRIGGER IF NOT EXISTS action_ledger_no_update BEFORE UPDATE ON action_ledger
        BEGIN SELECT RAISE(ABORT, 'action_ledger is append-only'); END",
    "CREATE TRIGGER IF NOT EXISTS action_ledger_no_delete BEFORE DELETE ON action_ledger
        BEGIN SELECT RAISE(ABORT, 'action_ledger is append-only'); END",
];

const DROP: &[&str] = &[
    "DROP TRIGGER IF EXISTS action_ledger_no_delete",
    "DROP TRIGGER IF EXISTS action_ledger_no_update",
    "DROP INDEX IF EXISTS action_ledger_by_time",
    "DROP INDEX IF EXISTS action_ledger_by_connection",
    "DROP TABLE IF EXISTS action_ledger",
    "DROP TABLE IF EXISTS connection_states",
    "DROP TABLE IF EXISTS connection_policies",
    "DROP INDEX IF EXISTS idx_space_bindings_space",
    "DROP TABLE IF EXISTS space_bindings",
];

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // SQLite takes one column per ALTER TABLE.
        for column in [
            string_null(Spaces::Slug),
            text_null(Spaces::Description),
            string_null(Spaces::Accent),
            string_null(Spaces::DefaultModel),
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Spaces::Table)
                        .add_column(column)
                        .to_owned(),
                )
                .await?;
        }
        let conn = manager.get_connection();
        for statement in CREATE {
            conn.execute_unprepared(statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for statement in DROP {
            conn.execute_unprepared(statement).await?;
        }
        for column in [
            Spaces::DefaultModel,
            Spaces::Accent,
            Spaces::Description,
            Spaces::Slug,
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Spaces::Table)
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Spaces {
    Table,
    Slug,
    Description,
    Accent,
    DefaultModel,
}
