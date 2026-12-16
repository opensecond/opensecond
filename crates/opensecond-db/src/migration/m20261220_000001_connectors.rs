//! Connections, PR 2 (ADR 0046): the store of the connections the connector library runs (apps
//! signed in through OAuth and MCP servers), their sealed secrets and their sync cursors.
//!
//! - `connector_connections`: one row per library connection (`gmail:work`, `mcp:linear`):
//!   its connector, account, label, non-secret configuration (JSON), sign-in state, health,
//!   and, for an MCP server, the hash of its tool list and each tool's group.
//! - `connection_secrets`: every secret of a connection (OAuth tokens and client registrations,
//!   API keys), each sealed by `opensecond-vault` before it is written. No plaintext secret is
//!   ever stored.
//! - `connector_cursors`: each connection's sync cursor (Gmail's history id, a calendar's sync
//!   token), as the connector library serializes it.
//!
//! New tables only: existing databases gain them empty.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const CREATE: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS connector_connections (
        id             TEXT    NOT NULL PRIMARY KEY,
        connector      TEXT    NOT NULL,
        account        TEXT,
        label          TEXT,
        config         TEXT    NOT NULL DEFAULT '{}',
        auth           TEXT    NOT NULL DEFAULT 'needs_setup'
                         CHECK (auth IN ('connected','expired','needs_setup')),
        tools_hash     TEXT,
        tool_groups    TEXT,
        last_ok_at     INTEGER,
        failures       INTEGER NOT NULL DEFAULT 0,
        last_error     TEXT,
        created_at     INTEGER NOT NULL,
        updated_at     INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_connector_connections_connector
        ON connector_connections (connector)",
    "CREATE TABLE IF NOT EXISTS connection_secrets (
        connection_id TEXT    NOT NULL,
        name          TEXT    NOT NULL,
        sealed        TEXT    NOT NULL,
        updated_at    INTEGER NOT NULL,
        PRIMARY KEY (connection_id, name)
    )",
    "CREATE TABLE IF NOT EXISTS connector_cursors (
        connection_id TEXT    NOT NULL PRIMARY KEY,
        cursor        TEXT    NOT NULL,
        updated_at    INTEGER NOT NULL
    )",
];

const DROP: &[&str] = &[
    "DROP TABLE IF EXISTS connector_cursors",
    "DROP TABLE IF EXISTS connection_secrets",
    "DROP INDEX IF EXISTS idx_connector_connections_connector",
    "DROP TABLE IF EXISTS connector_connections",
];

#[async_trait]
#[expect(
    elided_lifetimes_in_paths,
    reason = "async_trait matches the trait's signature, which elides SchemaManager's lifetime"
)]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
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
        Ok(())
    }
}
