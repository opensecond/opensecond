//! The inbound MCP gateway's clients and the owner's connector requests (ADR 0046 Sections 3
//! and 6, Server PR 4).
//!
//! - `inbound_mcp_clients`: one revocable grant per outside AI client that calls
//!   `/mcp/external`: its name, the Spaces and scopes it is bound to, and only the SHA-256 of
//!   its bearer token. A revoked grant stays, with `revoked_at_ms`, so its ledger rows still
//!   name a client the owner can recognize.
//! - `connector_requests`: a requested app or MCP server that isn't in the
//!   catalog yet ("Requested by you").
//!
//! New tables only: every existing reader keeps working. `down` drops both.

use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub(super) struct Migration;

const CREATE: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS inbound_mcp_clients (
        id              INTEGER PRIMARY KEY,
        name            TEXT    NOT NULL,
        client_id       TEXT    NOT NULL UNIQUE,
        space_ids_json  TEXT    NOT NULL,
        scopes_json     TEXT    NOT NULL,
        token_hash      TEXT    NOT NULL UNIQUE,
        created_at_ms   INTEGER NOT NULL,
        last_used_at_ms INTEGER,
        revoked_at_ms   INTEGER
    )",
    "CREATE TABLE IF NOT EXISTS connector_requests (
        id            INTEGER PRIMARY KEY,
        name          TEXT    NOT NULL,
        url           TEXT,
        notes         TEXT,
        category      TEXT,
        status        TEXT    NOT NULL DEFAULT 'requested'
                      CHECK (status IN ('requested','planned','available','declined')),
        created_at_ms INTEGER NOT NULL,
        updated_at_ms INTEGER NOT NULL
    )",
];

const DROP: &[&str] = &[
    "DROP TABLE IF EXISTS connector_requests",
    "DROP TABLE IF EXISTS inbound_mcp_clients",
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

#[cfg(test)]
mod tests {
    use sea_orm::Database;

    use super::*;
    use crate::migration::Migrator;

    #[tokio::test]
    async fn clients_and_requests_are_checked_and_down_takes_them_back() {
        let conn = Database::connect("sqlite::memory:").await.unwrap();
        Migrator::up(&conn, None).await.unwrap();
        let manager = SchemaManager::new(&conn);
        assert!(manager.has_table("inbound_mcp_clients").await.unwrap());
        assert!(manager.has_table("connector_requests").await.unwrap());
        conn.execute_unprepared(
            "INSERT INTO inbound_mcp_clients (name, client_id, space_ids_json, scopes_json, \
             token_hash, created_at_ms) VALUES ('Desk', 'c1', '[1]', '[]', 'h1', 1)",
        )
        .await
        .unwrap();
        conn.execute_unprepared(
            "INSERT INTO connector_requests (name, created_at_ms, updated_at_ms) \
             VALUES ('Linear', 1, 1)",
        )
        .await
        .unwrap();
        for refused in [
            // The same client id, or the same token, twice.
            "INSERT INTO inbound_mcp_clients (name, client_id, space_ids_json, scopes_json, \
             token_hash, created_at_ms) VALUES ('Other', 'c1', '[1]', '[]', 'h2', 1)",
            "INSERT INTO inbound_mcp_clients (name, client_id, space_ids_json, scopes_json, \
             token_hash, created_at_ms) VALUES ('Other', 'c2', '[1]', '[]', 'h1', 1)",
            "INSERT INTO connector_requests (name, status, created_at_ms, updated_at_ms) \
             VALUES ('Linear', 'maybe', 1, 1)",
        ] {
            assert!(conn.execute_unprepared(refused).await.is_err(), "{refused}");
        }
        Migrator::down(&conn, Some(15)).await.unwrap();
        assert!(!manager.has_table("inbound_mcp_clients").await.unwrap());
        assert!(!manager.has_table("connector_requests").await.unwrap());
        Migrator::up(&conn, None).await.unwrap();
        assert!(manager.has_table("connector_requests").await.unwrap());
    }
}
