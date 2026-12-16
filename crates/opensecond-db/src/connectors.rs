//! The connections the connector library runs (ADR 0046, PR 2): apps signed in through OAuth
//! (`gmail:<account>`, `slack:<workspace>`, `google-calendar:<account>`, `outlook:<account>`) and
//! MCP servers (`mcp:<name>`), with their sealed secrets and their sync cursors.
//!
//! What is stored here is what the library needs to run a connection again after a restart:
//! never a plaintext secret (`connection_secrets` holds only what `opensecond-vault` sealed),
//! never a Space binding (those are `opensecond-rebac` tuples, `space_bindings`) and never a
//! policy (`connection_policies`).

use jiff::Timestamp;
use sea_orm::{ConnectionTrait as _, DatabaseConnection, QueryResult, Statement, TransactionTrait};

use crate::DbError;
use crate::time::{instant, millis};

/// One library connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredConnector {
    /// Its id (`gmail:work`, `mcp:linear`).
    pub id: String,
    /// The connector that runs it (`gmail`, `slack`, `google-calendar`, `outlook`, `mcp`).
    pub connector: String,
    /// The account it reads (an address, a workspace), once known.
    pub account: Option<String>,
    /// The owner's name for it.
    pub label: Option<String>,
    /// Its non-secret configuration, as JSON.
    pub config: String,
    /// `connected`, `expired` or `needs_setup`.
    pub auth: String,
    /// An MCP server's tool-list hash, as last classified.
    pub tools_hash: Option<String>,
    /// An MCP server's tools and their groups, as JSON.
    pub tool_groups: Option<String>,
    /// When it last worked.
    pub last_ok_at: Option<Timestamp>,
    /// Failures in a row since then.
    pub failures: u32,
    /// The last failure's words.
    pub last_error: Option<String>,
    /// When it was added.
    pub created_at: Option<Timestamp>,
}

/// Reads and writes the library's connections, sealed secrets and cursors.
#[derive(Clone, Debug)]
pub struct ConnectorStore {
    conn: DatabaseConnection,
}

const COLUMNS: &str = "id, connector, account, label, config, auth, tools_hash, tool_groups, \
                       last_ok_at, failures, last_error, created_at";

impl ConnectorStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    fn statement(&self, sql: &str, values: Vec<sea_orm::Value>) -> Statement {
        Statement::from_sql_and_values(self.conn.get_database_backend(), sql, values)
    }

    /// Every connection, by id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or a row the table shouldn't hold.
    pub async fn list(&self) -> Result<Vec<StoredConnector>, DbError> {
        let rows = self
            .conn
            .query_all_raw(self.statement(
                &format!("SELECT {COLUMNS} FROM connector_connections ORDER BY id"),
                Vec::new(),
            ))
            .await?;
        rows.iter().map(connector_of).collect()
    }

    /// The connection `id`, if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or a row the table shouldn't hold.
    pub async fn get(&self, id: &str) -> Result<Option<StoredConnector>, DbError> {
        let row = self
            .conn
            .query_one_raw(self.statement(
                &format!("SELECT {COLUMNS} FROM connector_connections WHERE id = ?"),
                vec![id.into()],
            ))
            .await?;
        row.as_ref().map(connector_of).transpose()
    }

    /// Adds `connector`, or replaces the one with its id (keeping when it was added).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (an `auth` the table doesn't take, too).
    pub async fn put(&self, connector: &StoredConnector, now: Timestamp) -> Result<(), DbError> {
        let now = millis(now);
        self.conn
            .execute_raw(self.statement(
                "INSERT INTO connector_connections (id, connector, account, label, config, auth, \
                 tools_hash, tool_groups, last_ok_at, failures, last_error, created_at, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (id) DO UPDATE SET connector = excluded.connector, \
                 account = excluded.account, label = excluded.label, config = excluded.config, \
                 auth = excluded.auth, tools_hash = excluded.tools_hash, \
                 tool_groups = excluded.tool_groups, last_ok_at = excluded.last_ok_at, \
                 failures = excluded.failures, last_error = excluded.last_error, \
                 updated_at = excluded.updated_at",
                vec![
                    connector.id.clone().into(),
                    connector.connector.clone().into(),
                    connector.account.clone().into(),
                    connector.label.clone().into(),
                    connector.config.clone().into(),
                    connector.auth.clone().into(),
                    connector.tools_hash.clone().into(),
                    connector.tool_groups.clone().into(),
                    connector.last_ok_at.map(millis).into(),
                    i64::from(connector.failures).into(),
                    connector.last_error.clone().into(),
                    connector.created_at.map_or(now, millis).into(),
                    now.into(),
                ],
            ))
            .await?;
        Ok(())
    }

    /// Deletes the connection `id`, its secrets and its cursor; whether it was there.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete(&self, id: &str) -> Result<bool, DbError> {
        let txn = self.conn.begin().await?;
        let gone = txn
            .execute_raw(self.statement(
                "DELETE FROM connector_connections WHERE id = ?",
                vec![id.into()],
            ))
            .await?
            .rows_affected();
        for table in ["connection_secrets", "connector_cursors"] {
            txn.execute_raw(self.statement(
                &format!("DELETE FROM {table} WHERE connection_id = ?"),
                vec![id.into()],
            ))
            .await?;
        }
        txn.commit().await?;
        Ok(gone > 0)
    }

    // ── Sealed secrets ──

    /// The sealed secret `name` of `connection`, as the vault serialized it.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn secret(&self, connection: &str, name: &str) -> Result<Option<String>, DbError> {
        let row = self
            .conn
            .query_one_raw(self.statement(
                "SELECT sealed FROM connection_secrets WHERE connection_id = ? AND name = ?",
                vec![connection.into(), name.into()],
            ))
            .await?;
        Ok(row.map(|r| r.try_get_by_index::<String>(0)).transpose()?)
    }

    /// Keeps the sealed secret `name` of `connection`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn put_secret(
        &self,
        connection: &str,
        name: &str,
        sealed: &str,
        now: Timestamp,
    ) -> Result<(), DbError> {
        self.conn
            .execute_raw(self.statement(
                "INSERT INTO connection_secrets (connection_id, name, sealed, updated_at) \
                 VALUES (?, ?, ?, ?) ON CONFLICT (connection_id, name) DO UPDATE SET \
                 sealed = excluded.sealed, updated_at = excluded.updated_at",
                vec![
                    connection.into(),
                    name.into(),
                    sealed.into(),
                    millis(now).into(),
                ],
            ))
            .await?;
        Ok(())
    }

    /// Deletes the secret `name` of `connection`; whether it was there.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_secret(&self, connection: &str, name: &str) -> Result<bool, DbError> {
        Ok(self
            .conn
            .execute_raw(self.statement(
                "DELETE FROM connection_secrets WHERE connection_id = ? AND name = ?",
                vec![connection.into(), name.into()],
            ))
            .await?
            .rows_affected()
            > 0)
    }

    /// The names of `connection`'s secrets.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn secret_names(&self, connection: &str) -> Result<Vec<String>, DbError> {
        let rows = self
            .conn
            .query_all_raw(self.statement(
                "SELECT name FROM connection_secrets WHERE connection_id = ? ORDER BY name",
                vec![connection.into()],
            ))
            .await?;
        rows.iter()
            .map(|r| Ok(r.try_get_by_index::<String>(0)?))
            .collect()
    }

    // ── Cursors ──

    /// `connection`'s sync cursor, as the library serialized it.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn cursor(&self, connection: &str) -> Result<Option<String>, DbError> {
        let row = self
            .conn
            .query_one_raw(self.statement(
                "SELECT cursor FROM connector_cursors WHERE connection_id = ?",
                vec![connection.into()],
            ))
            .await?;
        Ok(row.map(|r| r.try_get_by_index::<String>(0)).transpose()?)
    }

    /// Forgets `connection`'s sync cursor; whether there was one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_cursor(&self, connection: &str) -> Result<bool, DbError> {
        Ok(self
            .conn
            .execute_raw(self.statement(
                "DELETE FROM connector_cursors WHERE connection_id = ?",
                vec![connection.into()],
            ))
            .await?
            .rows_affected()
            > 0)
    }

    /// Keeps `connection`'s sync cursor.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn put_cursor(
        &self,
        connection: &str,
        cursor: &str,
        now: Timestamp,
    ) -> Result<(), DbError> {
        self.conn
            .execute_raw(self.statement(
                "INSERT INTO connector_cursors (connection_id, cursor, updated_at) VALUES (?, ?, ?) \
                 ON CONFLICT (connection_id) DO UPDATE SET cursor = excluded.cursor, \
                 updated_at = excluded.updated_at",
                vec![connection.into(), cursor.into(), millis(now).into()],
            ))
            .await?;
        Ok(())
    }
}

fn connector_of(row: &QueryResult) -> Result<StoredConnector, DbError> {
    let at = |index: usize| -> Result<Option<Timestamp>, DbError> {
        row.try_get_by_index::<Option<i64>>(index)?
            .map(instant)
            .transpose()
    };
    let failures: i64 = row.try_get_by_index(9)?;
    Ok(StoredConnector {
        id: row.try_get_by_index(0)?,
        connector: row.try_get_by_index(1)?,
        account: row.try_get_by_index(2)?,
        label: row.try_get_by_index(3)?,
        config: row.try_get_by_index(4)?,
        auth: row.try_get_by_index(5)?,
        tools_hash: row.try_get_by_index(6)?,
        tool_groups: row.try_get_by_index(7)?,
        last_ok_at: at(8)?,
        failures: u32::try_from(failures).unwrap_or(u32::MAX),
        last_error: row.try_get_by_index(10)?,
        created_at: at(11)?,
    })
}
