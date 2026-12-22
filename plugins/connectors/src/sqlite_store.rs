//! Multi-tenant `sqlx` SQLite implementation of `opensecond_connector_core::{StateStore, EventSink}`.
//!
//! Uses the workspace `sea_orm::sqlx` SQLite pool (`libsqlite3-sys 0.40.0`) with the canonical
//! Jisr v1 schema (`jisr_cursors`, `jisr_dedupe`, `jisr_leases`, `jisr_health`, `jisr_events`,
//! and `schema_migrations`) so checkpoints, dedupe markers, leases, health, and events persist
//! durably without pulling a second SQLite driver (`rusqlite`) into the dependency tree.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use opensecond_connector_core::{
    AttachmentRef, BoxFuture, ConnectionHealth, Cursor, EventSink, ExternalIdentity, HealthStatus,
    Lease, ScopeId, SignalEvent, SignalKind, SinkError, StateStore, StoreError, TenantKey,
    Timestamp,
};
use sea_orm::sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteRow,
    SqliteSynchronous,
};
use sea_orm::sqlx::{self, Row as _};
use serde_json::Value;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const MIGRATION_V1_SQL: &str = r"
CREATE TABLE IF NOT EXISTS jisr_cursors (
    scope TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    token TEXT NOT NULL,
    updated_at_utc INTEGER NOT NULL,
    PRIMARY KEY (scope, connection_id)
);

CREATE TABLE IF NOT EXISTS jisr_dedupe (
    scope TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    source TEXT NOT NULL,
    account TEXT NOT NULL,
    external_id TEXT NOT NULL,
    seen_at_utc INTEGER NOT NULL,
    PRIMARY KEY (scope, connection_id, source, account, external_id)
);

CREATE INDEX IF NOT EXISTS idx_jisr_dedupe_scope_seen
    ON jisr_dedupe (scope, connection_id, seen_at_utc);

CREATE TABLE IF NOT EXISTS jisr_leases (
    scope TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    owner_id TEXT,
    fencing_token INTEGER NOT NULL DEFAULT 0,
    expires_at_utc INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope, connection_id)
);

CREATE TABLE IF NOT EXISTS jisr_health (
    scope TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('ok', 'warn', 'down', 'off')),
    last_error TEXT,
    last_synced_at_utc INTEGER,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    next_retry_at_utc INTEGER,
    PRIMARY KEY (scope, connection_id)
);

CREATE TABLE IF NOT EXISTS jisr_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    scope TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    source TEXT NOT NULL,
    account TEXT NOT NULL,
    external_id TEXT NOT NULL,
    thread_key TEXT,
    sender_key TEXT,
    occurred_at_utc INTEGER NOT NULL,
    received_at_utc INTEGER NOT NULL,
    kind_json TEXT NOT NULL,
    headers_json TEXT NOT NULL,
    body TEXT NOT NULL,
    attachments_json TEXT NOT NULL,
    metadata_json TEXT NOT NULL,
    UNIQUE (scope, connection_id, source, account, external_id)
);

CREATE INDEX IF NOT EXISTS idx_jisr_events_tenant_seq
    ON jisr_events (scope, connection_id, seq);

CREATE INDEX IF NOT EXISTS idx_jisr_events_scope_thread
    ON jisr_events (scope, thread_key);
";

/// Async `sqlx` SQLite store implementing both [`StateStore`] and [`EventSink`].
#[derive(Clone, Debug)]
pub(crate) struct JisrSqliteStore {
    pool: SqlitePool,
}

impl JisrSqliteStore {
    /// Opens or creates a WAL-mode SQLite database at `path`, creating parent directories if
    /// needed, and applies pending Jisr schema migrations.
    pub(crate) async fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path_ref = path.as_ref();
        if let Some(parent) = path_ref.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| {
                StoreError::Backend(format!(
                    "failed to create directory '{}': {err}",
                    parent.display()
                ))
            })?;
        }
        let options = SqliteConnectOptions::new()
            .filename(path_ref)
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(BUSY_TIMEOUT);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .db_err()?;
        Self::init(pool).await
    }

    /// Opens an isolated in-memory SQLite database pinned to a persistent single connection so
    /// pool idle reaping never drops in-memory tables.
    pub(crate) async fn open_in_memory() -> Result<Self, StoreError> {
        let options = SqliteConnectOptions::new()
            .in_memory(true)
            .foreign_keys(true)
            .busy_timeout(BUSY_TIMEOUT);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await
            .db_err()?;
        Self::init(pool).await
    }

    async fn init(pool: SqlitePool) -> Result<Self, StoreError> {
        apply_migrations(&pool).await?;
        Ok(Self { pool })
    }

    /// Lists all persisted events for `tenant` in durable insertion (`seq`) order.
    pub(crate) async fn list_events(
        &self,
        tenant: &TenantKey,
    ) -> Result<Vec<SignalEvent>, StoreError> {
        tenant.validate()?;
        let rows = sqlx::query(
            "SELECT scope, connection_id, source, account, external_id, thread_key,
                    sender_key, occurred_at_utc, received_at_utc, kind_json,
                    headers_json, body, attachments_json, metadata_json
             FROM jisr_events
             WHERE scope = ?1 AND connection_id = ?2
             ORDER BY seq ASC",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .fetch_all(&self.pool)
        .await
        .db_err()?;

        rows.iter().map(decode_event_row).collect()
    }

    /// Lists all persisted events across every connection inside `scope` in `seq` order.
    pub(crate) async fn list_events_in_scope(
        &self,
        scope: &ScopeId,
    ) -> Result<Vec<SignalEvent>, StoreError> {
        let rows = sqlx::query(
            "SELECT scope, connection_id, source, account, external_id, thread_key,
                    sender_key, occurred_at_utc, received_at_utc, kind_json,
                    headers_json, body, attachments_json, metadata_json
             FROM jisr_events
             WHERE scope = ?1
             ORDER BY seq ASC",
        )
        .bind(scope.as_str())
        .fetch_all(&self.pool)
        .await
        .db_err()?;

        rows.iter().map(decode_event_row).collect()
    }

    /// Returns the number of persisted events stored for `tenant`.
    pub(crate) async fn count_events(&self, tenant: &TenantKey) -> Result<usize, StoreError> {
        tenant.validate()?;
        let row =
            sqlx::query("SELECT COUNT(*) FROM jisr_events WHERE scope = ?1 AND connection_id = ?2")
                .bind(tenant.scope.as_str())
                .bind(&tenant.connection_id)
                .fetch_one(&self.pool)
                .await
                .db_err()?;
        let count: i64 = row.try_get(0).db_err()?;
        usize::try_from(count)
            .map_err(|err| StoreError::Backend(format!("invalid event count: {err}")))
    }

    async fn get_cursor_async(&self, tenant: &TenantKey) -> Result<Option<Cursor>, StoreError> {
        tenant.validate()?;
        let row = sqlx::query(
            "SELECT token, updated_at_utc
             FROM jisr_cursors
             WHERE scope = ?1 AND connection_id = ?2",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .fetch_optional(&self.pool)
        .await
        .db_err()?;

        match row {
            Some(row) => {
                let token: String = row.try_get(0).db_err()?;
                let updated: i64 = row.try_get(1).db_err()?;
                Ok(Some(Cursor::new(token, Timestamp::from_unix_secs(updated))))
            }
            None => Ok(None),
        }
    }

    async fn put_cursor_async(
        &self,
        tenant: &TenantKey,
        cursor: &Cursor,
    ) -> Result<(), StoreError> {
        tenant.validate()?;
        sqlx::query(
            "INSERT INTO jisr_cursors (scope, connection_id, token, updated_at_utc)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(scope, connection_id) DO UPDATE SET
                 token = excluded.token,
                 updated_at_utc = excluded.updated_at_utc",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .bind(&cursor.token)
        .bind(cursor.updated_at_utc.unix_secs())
        .execute(&self.pool)
        .await
        .db_err()?;
        Ok(())
    }

    async fn is_duplicate_async(
        &self,
        tenant: &TenantKey,
        identity: &ExternalIdentity,
    ) -> Result<bool, StoreError> {
        tenant.validate()?;
        identity.validate()?;
        let found = sqlx::query(
            "SELECT 1
             FROM jisr_dedupe
             WHERE scope = ?1 AND connection_id = ?2
               AND source = ?3 AND account = ?4 AND external_id = ?5",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .bind(&identity.source)
        .bind(&identity.account)
        .bind(&identity.external_id)
        .fetch_optional(&self.pool)
        .await
        .db_err()?;
        Ok(found.is_some())
    }

    async fn mark_seen_async(
        &self,
        tenant: &TenantKey,
        identities: &[ExternalIdentity],
        seen_at_utc: Timestamp,
    ) -> Result<(), StoreError> {
        tenant.validate()?;
        for identity in identities {
            identity.validate()?;
        }
        if identities.is_empty() {
            return Ok(());
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.db_err()?;
        for identity in identities {
            sqlx::query(
                "INSERT INTO jisr_dedupe (scope, connection_id, source, account, external_id, seen_at_utc)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(scope, connection_id, source, account, external_id) DO NOTHING",
            )
            .bind(tenant.scope.as_str())
            .bind(&tenant.connection_id)
            .bind(&identity.source)
            .bind(&identity.account)
            .bind(&identity.external_id)
            .bind(seen_at_utc.unix_secs())
            .execute(&mut *tx)
            .await
            .db_err()?;
        }
        tx.commit().await.db_err()?;
        Ok(())
    }

    async fn acquire_lease_async(
        &self,
        tenant: &TenantKey,
        owner_id: &str,
        now_utc: Timestamp,
        ttl_secs: u64,
    ) -> Result<Option<Lease>, StoreError> {
        tenant.validate()?;
        let ttl = i64::try_from(ttl_secs).unwrap_or(i64::MAX);
        let expires_at = now_utc.plus_secs(ttl);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.db_err()?;

        let existing = sqlx::query(
            "SELECT owner_id, fencing_token, expires_at_utc
             FROM jisr_leases
             WHERE scope = ?1 AND connection_id = ?2",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .fetch_optional(&mut *tx)
        .await
        .db_err()?;

        let prev_token = match existing {
            Some(row) => {
                let existing_owner: Option<String> = row.try_get(0).db_err()?;
                let existing_tok: i64 = row.try_get(1).db_err()?;
                let existing_expires: i64 = row.try_get(2).db_err()?;
                if existing_owner.is_some() && existing_expires > now_utc.unix_secs() {
                    tx.commit().await.db_err()?;
                    return Ok(None);
                }
                u64::try_from(existing_tok.max(0)).unwrap_or(0)
            }
            None => 0,
        };

        let next_token = prev_token.saturating_add(1);
        let next_token_i64 = i64::try_from(next_token)
            .map_err(|err| StoreError::Backend(format!("fencing token overflow: {err}")))?;

        sqlx::query(
            "INSERT INTO jisr_leases (scope, connection_id, owner_id, fencing_token, expires_at_utc)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(scope, connection_id) DO UPDATE SET
                 owner_id = excluded.owner_id,
                 fencing_token = excluded.fencing_token,
                 expires_at_utc = excluded.expires_at_utc",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .bind(owner_id)
        .bind(next_token_i64)
        .bind(expires_at.unix_secs())
        .execute(&mut *tx)
        .await
        .db_err()?;

        tx.commit().await.db_err()?;
        Ok(Some(Lease {
            tenant: tenant.clone(),
            owner_id: owner_id.to_owned(),
            fencing_token: next_token,
            expires_at_utc: expires_at,
        }))
    }

    async fn renew_lease_async(
        &self,
        lease: &Lease,
        now_utc: Timestamp,
        ttl_secs: u64,
    ) -> Result<Lease, StoreError> {
        lease.tenant.validate()?;
        let ttl = i64::try_from(ttl_secs).unwrap_or(i64::MAX);
        let new_expires = now_utc.plus_secs(ttl);
        let expected_token = i64::try_from(lease.fencing_token)
            .map_err(|err| StoreError::Backend(format!("fencing token overflow: {err}")))?;

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await.db_err()?;
        let result = sqlx::query(
            "UPDATE jisr_leases
             SET expires_at_utc = ?1
             WHERE scope = ?2 AND connection_id = ?3
               AND owner_id = ?4 AND fencing_token = ?5
               AND expires_at_utc > ?6",
        )
        .bind(new_expires.unix_secs())
        .bind(lease.tenant.scope.as_str())
        .bind(&lease.tenant.connection_id)
        .bind(&lease.owner_id)
        .bind(expected_token)
        .bind(now_utc.unix_secs())
        .execute(&mut *tx)
        .await
        .db_err()?;

        if result.rows_affected() == 0 {
            return Err(StoreError::LeaseLost {
                tenant: lease.tenant.clone(),
                expected_token: lease.fencing_token,
            });
        }

        tx.commit().await.db_err()?;
        Ok(Lease {
            tenant: lease.tenant.clone(),
            owner_id: lease.owner_id.clone(),
            fencing_token: lease.fencing_token,
            expires_at_utc: new_expires,
        })
    }

    async fn release_lease_async(&self, lease: &Lease) -> Result<(), StoreError> {
        lease.tenant.validate()?;
        let token = i64::try_from(lease.fencing_token)
            .map_err(|err| StoreError::Backend(format!("fencing token overflow: {err}")))?;
        sqlx::query(
            "UPDATE jisr_leases
             SET owner_id = NULL, expires_at_utc = 0
             WHERE scope = ?1 AND connection_id = ?2
               AND owner_id = ?3 AND fencing_token = ?4",
        )
        .bind(lease.tenant.scope.as_str())
        .bind(&lease.tenant.connection_id)
        .bind(&lease.owner_id)
        .bind(token)
        .execute(&self.pool)
        .await
        .db_err()?;
        Ok(())
    }

    async fn get_health_async(
        &self,
        tenant: &TenantKey,
    ) -> Result<Option<ConnectionHealth>, StoreError> {
        tenant.validate()?;
        let row = sqlx::query(
            "SELECT status, last_error, last_synced_at_utc, consecutive_failures, next_retry_at_utc
             FROM jisr_health
             WHERE scope = ?1 AND connection_id = ?2",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .fetch_optional(&self.pool)
        .await
        .db_err()?;

        row.as_ref().map(decode_health_row).transpose()
    }

    async fn put_health_async(
        &self,
        tenant: &TenantKey,
        health: &ConnectionHealth,
    ) -> Result<(), StoreError> {
        tenant.validate()?;
        sqlx::query(
            "INSERT INTO jisr_health (
                scope, connection_id, status, last_error, last_synced_at_utc,
                consecutive_failures, next_retry_at_utc
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(scope, connection_id) DO UPDATE SET
                status = excluded.status,
                last_error = excluded.last_error,
                last_synced_at_utc = excluded.last_synced_at_utc,
                consecutive_failures = excluded.consecutive_failures,
                next_retry_at_utc = excluded.next_retry_at_utc",
        )
        .bind(tenant.scope.as_str())
        .bind(&tenant.connection_id)
        .bind(health_status_to_str(health.status))
        .bind(&health.last_error)
        .bind(health.last_synced_at_utc.map(Timestamp::unix_secs))
        .bind(i64::from(health.consecutive_failures))
        .bind(health.next_retry_at_utc.map(Timestamp::unix_secs))
        .execute(&self.pool)
        .await
        .db_err()?;
        Ok(())
    }

    async fn emit_batch_async(&self, events: &[SignalEvent]) -> Result<(), SinkError> {
        for event in events {
            event
                .validate()
                .map_err(|err| SinkError::Rejected(err.to_string()))?;
        }
        if events.is_empty() {
            return Ok(());
        }

        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|err| SinkError::Backend(err.to_string()))?;

        for ev in events {
            let kind_json = serde_json::to_string(&ev.kind)
                .map_err(|err| SinkError::Rejected(err.to_string()))?;
            let headers_json = serde_json::to_string(&ev.headers)
                .map_err(|err| SinkError::Rejected(err.to_string()))?;
            let attachments_json = serde_json::to_string(&ev.attachments)
                .map_err(|err| SinkError::Rejected(err.to_string()))?;
            let metadata_json = serde_json::to_string(&ev.metadata)
                .map_err(|err| SinkError::Rejected(err.to_string()))?;

            sqlx::query(
                "INSERT OR IGNORE INTO jisr_events (
                    scope, connection_id, source, account, external_id, thread_key,
                    sender_key, occurred_at_utc, received_at_utc, kind_json,
                    headers_json, body, attachments_json, metadata_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            )
            .bind(ev.tenant.scope.as_str())
            .bind(&ev.tenant.connection_id)
            .bind(&ev.source)
            .bind(&ev.account)
            .bind(&ev.external_id)
            .bind(&ev.thread_key)
            .bind(&ev.sender_key)
            .bind(ev.occurred_at_utc.unix_secs())
            .bind(ev.received_at_utc.unix_secs())
            .bind(kind_json)
            .bind(headers_json)
            .bind(&ev.body)
            .bind(attachments_json)
            .bind(metadata_json)
            .execute(&mut *tx)
            .await
            .map_err(|err| SinkError::Backend(err.to_string()))?;
        }

        tx.commit()
            .await
            .map_err(|err| SinkError::Backend(err.to_string()))?;
        Ok(())
    }
}

impl StateStore for JisrSqliteStore {
    fn get_cursor<'a>(
        &'a self,
        tenant: &'a TenantKey,
    ) -> BoxFuture<'a, Result<Option<Cursor>, StoreError>> {
        Box::pin(self.get_cursor_async(tenant))
    }

    fn put_cursor<'a>(
        &'a self,
        tenant: &'a TenantKey,
        cursor: &'a Cursor,
    ) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(self.put_cursor_async(tenant, cursor))
    }

    fn is_duplicate<'a>(
        &'a self,
        tenant: &'a TenantKey,
        identity: &'a ExternalIdentity,
    ) -> BoxFuture<'a, Result<bool, StoreError>> {
        Box::pin(self.is_duplicate_async(tenant, identity))
    }

    fn mark_seen<'a>(
        &'a self,
        tenant: &'a TenantKey,
        identities: &'a [ExternalIdentity],
        seen_at_utc: Timestamp,
    ) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(self.mark_seen_async(tenant, identities, seen_at_utc))
    }

    fn acquire_lease<'a>(
        &'a self,
        tenant: &'a TenantKey,
        owner_id: &'a str,
        now_utc: Timestamp,
        ttl_secs: u64,
    ) -> BoxFuture<'a, Result<Option<Lease>, StoreError>> {
        Box::pin(self.acquire_lease_async(tenant, owner_id, now_utc, ttl_secs))
    }

    fn renew_lease<'a>(
        &'a self,
        lease: &'a Lease,
        now_utc: Timestamp,
        ttl_secs: u64,
    ) -> BoxFuture<'a, Result<Lease, StoreError>> {
        Box::pin(self.renew_lease_async(lease, now_utc, ttl_secs))
    }

    fn release_lease<'a>(&'a self, lease: &'a Lease) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(self.release_lease_async(lease))
    }

    fn get_health<'a>(
        &'a self,
        tenant: &'a TenantKey,
    ) -> BoxFuture<'a, Result<Option<ConnectionHealth>, StoreError>> {
        Box::pin(self.get_health_async(tenant))
    }

    fn put_health<'a>(
        &'a self,
        tenant: &'a TenantKey,
        health: &'a ConnectionHealth,
    ) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(self.put_health_async(tenant, health))
    }
}

impl EventSink for JisrSqliteStore {
    fn emit_batch<'a>(&'a self, events: &'a [SignalEvent]) -> BoxFuture<'a, Result<(), SinkError>> {
        Box::pin(self.emit_batch_async(events))
    }
}

async fn apply_migrations(pool: &SqlitePool) -> Result<(), StoreError> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at INTEGER NOT NULL
        )",
    )
    .execute(pool)
    .await
    .db_err()?;

    let row = sqlx::query("SELECT COALESCE(MAX(version), 0) FROM schema_migrations")
        .fetch_one(pool)
        .await
        .db_err()?;
    let current_version: i64 = row.try_get(0).db_err()?;

    if current_version < 1 {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.db_err()?;
        sqlx::raw_sql(MIGRATION_V1_SQL)
            .execute(&mut *tx)
            .await
            .db_err()?;
        sqlx::query(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
        )
        .bind(1_i64)
        .bind("initial_jisr_schema")
        .bind(Timestamp::now().unix_secs())
        .execute(&mut *tx)
        .await
        .db_err()?;
        tx.commit().await.db_err()?;
    }

    Ok(())
}

fn decode_event_row(row: &SqliteRow) -> Result<SignalEvent, StoreError> {
    let scope: String = row.try_get(0).db_err()?;
    let connection_id: String = row.try_get(1).db_err()?;
    let source: String = row.try_get(2).db_err()?;
    let account: String = row.try_get(3).db_err()?;
    let external_id: String = row.try_get(4).db_err()?;
    let thread_key: Option<String> = row.try_get(5).db_err()?;
    let sender_key: Option<String> = row.try_get(6).db_err()?;
    let occurred_at: i64 = row.try_get(7).db_err()?;
    let received_at: i64 = row.try_get(8).db_err()?;
    let kind_json: String = row.try_get(9).db_err()?;
    let headers_json: String = row.try_get(10).db_err()?;
    let body: String = row.try_get(11).db_err()?;
    let attachments_json: String = row.try_get(12).db_err()?;
    let metadata_json: String = row.try_get(13).db_err()?;

    let kind: SignalKind = serde_json::from_str(&kind_json).json_err()?;
    let headers: BTreeMap<String, String> = serde_json::from_str(&headers_json).json_err()?;
    let attachments: Vec<AttachmentRef> = serde_json::from_str(&attachments_json).json_err()?;
    let metadata: BTreeMap<String, Value> = serde_json::from_str(&metadata_json).json_err()?;

    Ok(SignalEvent {
        tenant: TenantKey::new(scope, connection_id),
        source,
        account,
        external_id,
        thread_key,
        sender_key,
        occurred_at_utc: Timestamp::from_unix_secs(occurred_at),
        received_at_utc: Timestamp::from_unix_secs(received_at),
        kind,
        headers,
        body,
        attachments,
        metadata,
    })
}

fn decode_health_row(row: &SqliteRow) -> Result<ConnectionHealth, StoreError> {
    let status_raw: String = row.try_get(0).db_err()?;
    let last_error: Option<String> = row.try_get(1).db_err()?;
    let last_synced: Option<i64> = row.try_get(2).db_err()?;
    let failures: i64 = row.try_get(3).db_err()?;
    let next_retry: Option<i64> = row.try_get(4).db_err()?;

    let status = match status_raw.as_str() {
        "warn" => HealthStatus::Warn,
        "down" => HealthStatus::Down,
        "off" => HealthStatus::Off,
        _ => HealthStatus::Ok,
    };

    Ok(ConnectionHealth {
        status,
        last_error,
        last_synced_at_utc: last_synced.map(Timestamp::from_unix_secs),
        consecutive_failures: u32::try_from(failures.max(0)).unwrap_or(u32::MAX),
        next_retry_at_utc: next_retry.map(Timestamp::from_unix_secs),
    })
}

const fn health_status_to_str(status: HealthStatus) -> &'static str {
    match status {
        HealthStatus::Ok => "ok",
        HealthStatus::Warn => "warn",
        HealthStatus::Down => "down",
        HealthStatus::Off => "off",
    }
}

trait DbResultExt<T> {
    fn db_err(self) -> Result<T, StoreError>;
}

impl<T> DbResultExt<T> for Result<T, sqlx::Error> {
    fn db_err(self) -> Result<T, StoreError> {
        self.map_err(|err| StoreError::Backend(err.to_string()))
    }
}

trait JsonResultExt<T> {
    fn json_err(self) -> Result<T, StoreError>;
}

impl<T> JsonResultExt<T> for Result<T, serde_json::Error> {
    fn json_err(self) -> Result<T, StoreError> {
        self.map_err(|err| StoreError::Serialization(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_event(tenant: &TenantKey, external_id: &str) -> SignalEvent {
        let mut metadata = BTreeMap::new();
        metadata.insert("repo".to_owned(), Value::String("org/repo".to_owned()));
        SignalEvent {
            tenant: tenant.clone(),
            source: "github".to_owned(),
            account: "org/repo".to_owned(),
            external_id: external_id.to_owned(),
            thread_key: Some("org/repo#1".to_owned()),
            sender_key: Some("alice".to_owned()),
            occurred_at_utc: Timestamp::from_unix_secs(1_700_000_100),
            received_at_utc: Timestamp::from_unix_secs(1_700_000_200),
            kind: SignalKind::Task,
            headers: BTreeMap::from([("event".to_owned(), "issues".to_owned())]),
            body: "Sample issue body".to_owned(),
            attachments: Vec::new(),
            metadata,
        }
    }

    #[tokio::test]
    async fn sqlite_store_roundtrips_cursors_dedupe_leases_health_and_events() {
        let store = JisrSqliteStore::open_in_memory().await.unwrap();
        let tenant = TenantKey::owner("gh-main");

        assert!(store.get_cursor(&tenant).await.unwrap().is_none());
        let cursor = Cursor::new(
            "{\"etag\":\"v1\"}",
            Timestamp::from_unix_secs(1_700_000_000),
        );
        store.put_cursor(&tenant, &cursor).await.unwrap();
        assert_eq!(store.get_cursor(&tenant).await.unwrap(), Some(cursor));

        let id = ExternalIdentity::new("github", "org/repo", "issue:1");
        assert!(!store.is_duplicate(&tenant, &id).await.unwrap());
        store
            .mark_seen(
                &tenant,
                std::slice::from_ref(&id),
                Timestamp::from_unix_secs(1_700_000_010),
            )
            .await
            .unwrap();
        assert!(store.is_duplicate(&tenant, &id).await.unwrap());

        let now = Timestamp::from_unix_secs(1_700_000_020);
        let lease = store
            .acquire_lease(&tenant, "worker-a", now, 30)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lease.fencing_token, 1);
        assert!(
            store
                .acquire_lease(&tenant, "worker-b", now, 30)
                .await
                .unwrap()
                .is_none()
        );
        let renewed = store
            .renew_lease(&lease, Timestamp::from_unix_secs(1_700_000_025), 60)
            .await
            .unwrap();
        assert_eq!(renewed.fencing_token, 1);
        store.release_lease(&renewed).await.unwrap();
        let lease2 = store
            .acquire_lease(
                &tenant,
                "worker-b",
                Timestamp::from_unix_secs(1_700_000_030),
                30,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lease2.fencing_token, 2);
        assert!(matches!(
            store
                .renew_lease(&lease, Timestamp::from_unix_secs(1_700_000_031), 30)
                .await,
            Err(StoreError::LeaseLost {
                expected_token: 1,
                ..
            })
        ));

        let health = ConnectionHealth {
            status: HealthStatus::Warn,
            last_error: Some("rate limited".to_owned()),
            last_synced_at_utc: Some(Timestamp::from_unix_secs(1_700_000_040)),
            consecutive_failures: 2,
            next_retry_at_utc: Some(Timestamp::from_unix_secs(1_700_000_100)),
        };
        store.put_health(&tenant, &health).await.unwrap();
        assert_eq!(store.get_health(&tenant).await.unwrap(), Some(health));

        let ev = sample_event(&tenant, "issue:1");
        store.emit_batch(&[ev.clone(), ev.clone()]).await.unwrap();
        assert_eq!(store.count_events(&tenant).await.unwrap(), 1);
        assert_eq!(store.list_events(&tenant).await.unwrap(), vec![ev.clone()]);
        assert_eq!(
            store.list_events_in_scope(&ScopeId::owner()).await.unwrap(),
            vec![ev]
        );
    }

    #[tokio::test]
    async fn sqlite_store_file_backed_persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("nested/jisr.sqlite");
        let tenant = TenantKey::owner("gh-reopen");
        let cursor = Cursor::new("{\"since\":42}", Timestamp::from_unix_secs(1_700_000_500));
        let ev = sample_event(&tenant, "pr:7");

        {
            let store = JisrSqliteStore::open(&db_path).await.unwrap();
            store.put_cursor(&tenant, &cursor).await.unwrap();
            store.emit_batch(std::slice::from_ref(&ev)).await.unwrap();
        }

        let reopened = JisrSqliteStore::open(&db_path).await.unwrap();
        assert_eq!(reopened.get_cursor(&tenant).await.unwrap(), Some(cursor));
        assert_eq!(reopened.count_events(&tenant).await.unwrap(), 1);
        assert_eq!(reopened.list_events(&tenant).await.unwrap(), vec![ev]);
    }
}
