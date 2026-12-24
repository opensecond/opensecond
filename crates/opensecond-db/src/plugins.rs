//! Isolated plugin SQL storage (`PluginStore`), `plugin_migrations` ledger, and scoped settings.
//!
//! Every plugin SQL statement passes through [`validate_plugin_sql`] before execution so a
//! plugin can create, alter, query, or mutate only `plugin_<id>_*` tables and cannot read or
//! modify core OpenSecond tables, sibling plugin namespaces, or SQLite database pragmas/attachments.

use std::collections::{BTreeMap, HashSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;
use sea_orm::sqlx::{Column as _, Row as _, TypeInfo as _, ValueRef as _};
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::time::{instant, millis};
use crate::{DbError, SettingKey, SettingStore, begin_write};

/// Maximum length in bytes of a valid plugin identifier.
const MAX_PLUGIN_ID_LEN: usize = 64;

/// Errors returned by [`PluginStore`] validation, migrations, or execution.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PluginStoreError {
    /// Plugin identifier does not satisfy `[a-z0-9][a-z0-9_-]*`.
    #[error("invalid plugin id '{0}'")]
    InvalidPluginId(String),
    /// Empty SQL passed to [`PluginStore::execute`], [`PluginStore::query`], or a migration.
    #[error("plugin SQL cannot be empty")]
    EmptySql,
    /// SQL lexer or syntax error (such as unclosed string or block comment).
    #[error("invalid plugin SQL syntax: {0}")]
    Syntax(String),
    /// SQL uses a forbidden statement or database-level keyword (e.g., `PRAGMA`, `ATTACH`).
    #[error("plugin '{plugin_id}' cannot execute forbidden SQL statement '{keyword}'")]
    ForbiddenStatement {
        /// Owning plugin identifier.
        plugin_id: String,
        /// Rejected keyword.
        keyword: String,
    },
    /// SQL uses a schema-qualified identifier (`schema.table`), which is forbidden.
    #[error("plugin '{plugin_id}' cannot use schema-qualified identifier '{identifier}'")]
    SchemaQualifiedIdentifier {
        /// Owning plugin identifier.
        plugin_id: String,
        /// Rejected identifier.
        identifier: String,
    },
    /// SQL references a table, index, view, or trigger outside `plugin_<id>_*`.
    #[error(
        "plugin '{plugin_id}' cannot touch '{table}'; all identifiers must start with '{required_prefix}'"
    )]
    ForbiddenTable {
        /// Owning plugin identifier.
        plugin_id: String,
        /// Rejected identifier.
        table: String,
        /// Required prefix for this plugin.
        required_prefix: String,
    },
    /// Migration version is zero, duplicated, or out of strictly ascending order.
    #[error("plugin '{plugin_id}' migration version {version} is invalid or out of order")]
    InvalidMigrationVersion {
        /// Owning plugin identifier.
        plugin_id: String,
        /// Offending version.
        version: u32,
    },
    /// Already-applied migration has a different SHA-256 checksum.
    #[error(
        "plugin '{plugin_id}' migration v{version} checksum mismatch (expected {expected}, got {actual})"
    )]
    ChecksumMismatch {
        /// Owning plugin identifier.
        plugin_id: String,
        /// Migration version.
        version: u32,
        /// Checksum recorded in `plugin_migrations`.
        expected: String,
        /// Checksum computed for supplied SQL.
        actual: String,
    },
    /// Empty setting key passed to [`SettingNamespace`].
    #[error("plugin setting key cannot be empty")]
    EmptySettingKey,
    /// Multi-statement SQL passed where a single statement is required.
    #[error("expected a single SQL statement, found {0}")]
    MultipleStatements(usize),
    /// Database error from `SQLite` / `SeaORM`.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// Versioned migration definition supplied to [`PluginStore::apply_migrations`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginMigrationInput {
    /// Strictly positive monotonically increasing version number.
    pub version: u32,
    /// Human-readable name.
    pub name: String,
    /// SQL script validated against `plugin_<id>_*`.
    pub sql: String,
}

/// Recorded row from the core `plugin_migrations` ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedPluginMigration {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Applied version number.
    pub version: u32,
    /// Lowercase hex SHA-256 checksum of the migration SQL.
    pub checksum: String,
    /// Timestamp when the migration was applied.
    pub applied_at: Timestamp,
}

/// Typed positional SQL bind parameter for [`PluginStore`].
#[derive(Clone, Debug, PartialEq)]
pub enum SqlValue {
    /// SQL `NULL`.
    Null,
    /// 64-bit signed integer.
    Integer(i64),
    /// 64-bit floating-point number.
    Real(f64),
    /// UTF-8 text.
    Text(String),
    /// Raw bytes (`BLOB`).
    Blob(Vec<u8>),
}

impl From<SqlValue> for sea_orm::Value {
    fn from(value: SqlValue) -> Self {
        match value {
            SqlValue::Null => Self::BigInt(None),
            SqlValue::Integer(v) => Self::BigInt(Some(v)),
            SqlValue::Real(v) => Self::Double(Some(v)),
            SqlValue::Text(v) => Self::String(Some(v)),
            SqlValue::Blob(v) => Self::Bytes(Some(v)),
        }
    }
}

/// Scoped view over `settings` partitioning keys under `plugin:<id>:<key>`.
#[derive(Clone, Debug)]
pub struct SettingNamespace {
    settings: SettingStore,
    plugin_id: String,
}

impl SettingNamespace {
    fn scoped_key(&self, key: &str) -> Result<SettingKey<Value>, PluginStoreError> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(PluginStoreError::EmptySettingKey);
        }
        Ok(SettingKey::named(format!(
            "plugin:{}:{trimmed}",
            self.plugin_id
        )))
    }

    /// Reads a JSON value under `plugin:<id>:<key>`.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::EmptySettingKey`] or [`PluginStoreError::Db`].
    pub async fn get_json(&self, key: &str) -> Result<Option<Value>, PluginStoreError> {
        let scoped = self.scoped_key(key)?;
        Ok(self.settings.get(&scoped).await?)
    }

    /// Persists a JSON value under `plugin:<id>:<key>`.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::EmptySettingKey`] or [`PluginStoreError::Db`].
    pub async fn set_json(&self, key: &str, value: &Value) -> Result<(), PluginStoreError> {
        let scoped = self.scoped_key(key)?;
        self.settings.set(&scoped, value).await?;
        Ok(())
    }

    /// Reads a typed value under `plugin:<id>:<key>`.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::EmptySettingKey`] or [`PluginStoreError::Db`].
    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, PluginStoreError> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(PluginStoreError::EmptySettingKey);
        }
        let scoped: SettingKey<T> =
            SettingKey::named(format!("plugin:{}:{trimmed}", self.plugin_id));
        Ok(self.settings.get(&scoped).await?)
    }

    /// Persists a typed value under `plugin:<id>:<key>`.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::EmptySettingKey`] or [`PluginStoreError::Db`].
    pub async fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<(), PluginStoreError> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(PluginStoreError::EmptySettingKey);
        }
        let scoped: SettingKey<T> =
            SettingKey::named(format!("plugin:{}:{trimmed}", self.plugin_id));
        self.settings.set(&scoped, value).await?;
        Ok(())
    }

    /// Deletes a scoped setting under `plugin:<id>:<key>`.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::EmptySettingKey`] or [`PluginStoreError::Db`].
    pub async fn delete(&self, key: &str) -> Result<(), PluginStoreError> {
        let scoped = self.scoped_key(key)?;
        self.settings.remove(&scoped).await?;
        Ok(())
    }
}

/// Namespace-isolated `SQLite` store bound to one plugin's `plugin_<id>_*` tables and scoped
/// settings.
#[derive(Clone, Debug)]
pub struct PluginStore {
    conn: DatabaseConnection,
    plugin_id: String,
    table_prefix: String,
}

impl PluginStore {
    pub(crate) fn new(conn: DatabaseConnection, plugin_id: &str) -> Result<Self, PluginStoreError> {
        if !is_valid_plugin_id(plugin_id) {
            return Err(PluginStoreError::InvalidPluginId(plugin_id.to_owned()));
        }
        let table_prefix = table_prefix_for(plugin_id);
        Ok(Self {
            conn,
            plugin_id: plugin_id.to_owned(),
            table_prefix,
        })
    }

    /// Owning plugin identifier.
    #[must_use]
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    /// Required table/index/view/trigger prefix (`plugin_<id>_`).
    #[must_use]
    pub fn table_prefix(&self) -> &str {
        &self.table_prefix
    }

    /// Scoped settings accessor (`plugin:<id>:*`).
    #[must_use]
    pub fn settings(&self) -> SettingNamespace {
        SettingNamespace {
            settings: SettingStore::same_conn(self.conn.clone()),
            plugin_id: self.plugin_id.clone(),
        }
    }

    /// Applies ordered migrations in one write transaction, validating every SQL statement and
    /// verifying SHA-256 checksums against `plugin_migrations` before running pending scripts.
    ///
    /// Returns the number of newly applied migrations.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError`] on invalid version ordering, forbidden DDL/DML, checksum mismatch, or
    /// database failure.
    pub async fn apply_migrations(
        &self,
        migrations: &[PluginMigrationInput],
        applied_at: Timestamp,
    ) -> Result<usize, PluginStoreError> {
        let mut last_version = 0_u32;
        let mut prepared = Vec::with_capacity(migrations.len());
        for migration in migrations {
            if migration.version == 0 || migration.version <= last_version {
                return Err(PluginStoreError::InvalidMigrationVersion {
                    plugin_id: self.plugin_id.clone(),
                    version: migration.version,
                });
            }
            last_version = migration.version;
            let statements = validate_plugin_sql(&self.plugin_id, &migration.sql)?;
            let checksum = sha256_hex(&migration.sql);
            prepared.push((migration.version, checksum, statements));
        }

        let tx = begin_write(&self.conn).await.map_err(DbError::from)?;
        let existing_rows = tx
            .query_all_raw(Statement::from_sql_and_values(
                self.conn.get_database_backend(),
                "SELECT version, checksum FROM plugin_migrations WHERE plugin_id = ? ORDER BY version ASC",
                [self.plugin_id.clone().into()],
            ))
            .await
            .map_err(DbError::from)?;

        let mut existing = BTreeMap::new();
        for row in existing_rows {
            let ver_i64: i64 = row.try_get_by_index(0).map_err(DbError::from)?;
            let version = u32::try_from(ver_i64).map_err(|_| DbError::CorruptValue {
                column: "plugin_migrations.version",
                value: ver_i64.to_string(),
            })?;
            let checksum: String = row.try_get_by_index(1).map_err(DbError::from)?;
            existing.insert(version, checksum);
        }

        let mut applied_count = 0_usize;
        let now_ms = millis(applied_at);
        for (version, checksum, statements) in prepared {
            if let Some(found) = existing.get(&version) {
                if found != &checksum {
                    return Err(PluginStoreError::ChecksumMismatch {
                        plugin_id: self.plugin_id.clone(),
                        version,
                        expected: found.clone(),
                        actual: checksum,
                    });
                }
                continue;
            }
            for stmt in statements {
                tx.execute_raw(Statement::from_string(
                    self.conn.get_database_backend(),
                    stmt,
                ))
                .await
                .map_err(DbError::from)?;
            }
            tx.execute_raw(Statement::from_sql_and_values(
                self.conn.get_database_backend(),
                "INSERT INTO plugin_migrations (plugin_id, version, checksum, applied_at) VALUES (?, ?, ?, ?)",
                [
                    self.plugin_id.clone().into(),
                    i64::from(version).into(),
                    checksum.into(),
                    now_ms.into(),
                ],
            ))
            .await
            .map_err(DbError::from)?;
            applied_count += 1;
        }

        tx.commit().await.map_err(DbError::from)?;
        Ok(applied_count)
    }

    /// Lists migrations previously applied for this plugin, ordered by ascending version.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError::Db`] when reading `plugin_migrations` fails.
    pub async fn applied_migrations(
        &self,
    ) -> Result<Vec<AppliedPluginMigration>, PluginStoreError> {
        let rows = self
            .conn
            .query_all_raw(Statement::from_sql_and_values(
                self.conn.get_database_backend(),
                "SELECT plugin_id, version, checksum, applied_at FROM plugin_migrations WHERE plugin_id = ? ORDER BY version ASC",
                [self.plugin_id.clone().into()],
            ))
            .await
            .map_err(DbError::from)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let plugin_id: String = row.try_get_by_index(0).map_err(DbError::from)?;
            let ver_i64: i64 = row.try_get_by_index(1).map_err(DbError::from)?;
            let version = u32::try_from(ver_i64).map_err(|_| DbError::CorruptValue {
                column: "plugin_migrations.version",
                value: ver_i64.to_string(),
            })?;
            let checksum: String = row.try_get_by_index(2).map_err(DbError::from)?;
            let applied_ms: i64 = row.try_get_by_index(3).map_err(DbError::from)?;
            out.push(AppliedPluginMigration {
                plugin_id,
                version,
                checksum,
                applied_at: instant(applied_ms)?,
            });
        }
        Ok(out)
    }

    /// Validates and executes a single namespace-isolated SQL statement, returning affected rows.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError`] if SQL fails namespace validation, contains multiple statements, or
    /// fails execution.
    pub async fn execute(&self, sql: &str, params: Vec<SqlValue>) -> Result<u64, PluginStoreError> {
        let statements = validate_plugin_sql(&self.plugin_id, sql)?;
        if statements.len() != 1 {
            return Err(PluginStoreError::MultipleStatements(statements.len()));
        }
        let values: Vec<sea_orm::Value> = params.into_iter().map(Into::into).collect();
        let stmt = Statement::from_sql_and_values(
            self.conn.get_database_backend(),
            statements.into_iter().next().unwrap_or_default(),
            values,
        );
        let result = self.conn.execute_raw(stmt).await.map_err(DbError::from)?;
        Ok(result.rows_affected())
    }

    /// Validates and runs a single namespace-isolated SQL query, returning rows mapped by column
    /// name.
    ///
    /// # Errors
    ///
    /// [`PluginStoreError`] if SQL fails namespace validation, contains multiple statements, or
    /// fails execution.
    pub async fn query(
        &self,
        sql: &str,
        params: Vec<SqlValue>,
    ) -> Result<Vec<BTreeMap<String, Value>>, PluginStoreError> {
        let statements = validate_plugin_sql(&self.plugin_id, sql)?;
        if statements.len() != 1 {
            return Err(PluginStoreError::MultipleStatements(statements.len()));
        }
        let values: Vec<sea_orm::Value> = params.into_iter().map(Into::into).collect();
        let stmt = Statement::from_sql_and_values(
            self.conn.get_database_backend(),
            statements.into_iter().next().unwrap_or_default(),
            values,
        );
        let rows = self.conn.query_all_raw(stmt).await.map_err(DbError::from)?;
        let mut mapped = Vec::with_capacity(rows.len());
        for row in rows {
            mapped.push(decode_sqlite_row(&row)?);
        }
        Ok(mapped)
    }
}

fn decode_sqlite_row(row: &sea_orm::QueryResult) -> Result<BTreeMap<String, Value>, DbError> {
    let Some(sqlite_row) = row.try_as_sqlite_row() else {
        return Err(DbError::Query(sea_orm::DbErr::Custom(
            "expected SQLite row backend".to_owned(),
        )));
    };
    let mut map = BTreeMap::new();
    for (idx, col) in sqlite_row.columns().iter().enumerate() {
        let raw = sqlite_row
            .try_get_raw(idx)
            .map_err(|err| DbError::Query(sea_orm::DbErr::Custom(err.to_string())))?;
        let val = if raw.is_null() {
            Value::Null
        } else {
            match raw.type_info().name() {
                "INTEGER" | "BOOLEAN" => {
                    let v: i64 = sqlite_row
                        .try_get(idx)
                        .map_err(|err| DbError::Query(sea_orm::DbErr::Custom(err.to_string())))?;
                    Value::from(v)
                }
                "REAL" => {
                    let v: f64 = sqlite_row
                        .try_get(idx)
                        .map_err(|err| DbError::Query(sea_orm::DbErr::Custom(err.to_string())))?;
                    serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
                }
                "BLOB" => {
                    let bytes: Vec<u8> = sqlite_row
                        .try_get(idx)
                        .map_err(|err| DbError::Query(sea_orm::DbErr::Custom(err.to_string())))?;
                    Value::String(STANDARD.encode(bytes))
                }
                _ => {
                    let s: String = sqlite_row
                        .try_get(idx)
                        .map_err(|err| DbError::Query(sea_orm::DbErr::Custom(err.to_string())))?;
                    Value::String(s)
                }
            }
        };
        map.insert(col.name().to_owned(), val);
    }
    Ok(map)
}

fn is_valid_plugin_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_PLUGIN_ID_LEN {
        return false;
    }
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    rest.iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

fn table_prefix_for(plugin_id: &str) -> String {
    format!("plugin_{}_", plugin_id.replace('-', "_"))
}

fn sha256_hex(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokenKind {
    Word(String),
    Ident(String),
    StringLit,
    Other,
    Punct(char),
    Semi,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    byte_start: usize,
    byte_end: usize,
}

impl Token {
    fn as_upper_word(&self) -> Option<String> {
        match &self.kind {
            TokenKind::Word(w) => Some(w.to_ascii_uppercase()),
            _ => None,
        }
    }

    fn as_ident_name(&self) -> Option<&str> {
        match &self.kind {
            TokenKind::Word(w) | TokenKind::Ident(w) => Some(w.as_str()),
            _ => None,
        }
    }
}

/// Validates that every SQL statement in `sql` touches only `plugin_<id>_*` tables/objects and
/// does not use database-wide or schema-qualified SQL constructs. Returns individual validated
/// SQL statements.
///
/// # Errors
///
/// [`PluginStoreError`] on empty SQL, syntax errors, forbidden statements, schema-qualified
/// identifiers, or unprefixed/foreign-plugin tables.
pub fn validate_plugin_sql(plugin_id: &str, sql: &str) -> Result<Vec<String>, PluginStoreError> {
    if !is_valid_plugin_id(plugin_id) {
        return Err(PluginStoreError::InvalidPluginId(plugin_id.to_owned()));
    }
    let prefix = table_prefix_for(plugin_id);
    let tokens = tokenize_sql(sql)?;
    let statements = split_statements(sql, &tokens)?;
    if statements.is_empty() {
        return Err(PluginStoreError::EmptySql);
    }
    let mut out = Vec::with_capacity(statements.len());
    for (stmt_sql, stmt_tokens) in statements {
        validate_statement(plugin_id, &prefix, stmt_tokens)?;
        out.push(stmt_sql);
    }
    Ok(out)
}

#[expect(
    clippy::too_many_lines,
    reason = "single-pass SQL lexer keeps string, identifier, and comment state transitions explicit"
)]
fn tokenize_sql(sql: &str) -> Result<Vec<Token>, PluginStoreError> {
    let mut tokens = Vec::new();
    let bytes = sql.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment `-- ...`
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment `/* ... */`
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err(PluginStoreError::Syntax(
                    "unterminated block comment".to_owned(),
                ));
            }
            continue;
        }
        // Single-quoted string literal `'...'` (with `''` escapes)
        if b == b'\'' {
            let start = i;
            i += 1;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                    } else {
                        i += 1;
                        closed = true;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            if !closed {
                return Err(PluginStoreError::Syntax(
                    "unterminated string literal".to_owned(),
                ));
            }
            tokens.push(Token {
                kind: TokenKind::StringLit,
                byte_start: start,
                byte_end: i,
            });
            continue;
        }
        // Double-quoted or backtick-quoted identifier
        if b == b'"' || b == b'`' {
            let quote = b;
            let start = i;
            i += 1;
            let mut name = String::new();
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == quote {
                    if bytes.get(i + 1) == Some(&quote) {
                        name.push(char::from(quote));
                        i += 2;
                    } else {
                        i += 1;
                        closed = true;
                        break;
                    }
                } else {
                    let ch = sql[i..].chars().next().ok_or_else(|| {
                        PluginStoreError::Syntax("invalid UTF-8 sequence".to_owned())
                    })?;
                    name.push(ch);
                    i += ch.len_utf8();
                }
            }
            if !closed {
                return Err(PluginStoreError::Syntax(
                    "unterminated quoted identifier".to_owned(),
                ));
            }
            tokens.push(Token {
                kind: TokenKind::Ident(name),
                byte_start: start,
                byte_end: i,
            });
            continue;
        }
        // Bracket-quoted identifier `[...]`
        if b == b'[' {
            let start = i;
            i += 1;
            let mut name = String::new();
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b']' {
                    i += 1;
                    closed = true;
                    break;
                }
                let ch = sql[i..]
                    .chars()
                    .next()
                    .ok_or_else(|| PluginStoreError::Syntax("invalid UTF-8 sequence".to_owned()))?;
                name.push(ch);
                i += ch.len_utf8();
            }
            if !closed {
                return Err(PluginStoreError::Syntax(
                    "unterminated bracket identifier".to_owned(),
                ));
            }
            tokens.push(Token {
                kind: TokenKind::Ident(name),
                byte_start: start,
                byte_end: i,
            });
            continue;
        }
        // Unquoted identifier or keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Word(sql[start..i].to_owned()),
                byte_start: start,
                byte_end: i,
            });
            continue;
        }
        // Numbers (including hex/float)
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Other,
                byte_start: start,
                byte_end: i,
            });
            continue;
        }
        if b == b';' {
            tokens.push(Token {
                kind: TokenKind::Semi,
                byte_start: i,
                byte_end: i + 1,
            });
            i += 1;
            continue;
        }
        let ch = sql[i..]
            .chars()
            .next()
            .ok_or_else(|| PluginStoreError::Syntax("invalid UTF-8 sequence".to_owned()))?;
        tokens.push(Token {
            kind: TokenKind::Punct(ch),
            byte_start: i,
            byte_end: i + ch.len_utf8(),
        });
        i += ch.len_utf8();
    }

    Ok(tokens)
}

fn split_statements<'a>(
    sql: &str,
    tokens: &'a [Token],
) -> Result<Vec<(String, &'a [Token])>, PluginStoreError> {
    let mut result = Vec::new();
    let mut start_idx = 0_usize;
    let mut trigger_depth = 0_usize;
    let mut in_trigger_header = false;

    for (i, token) in tokens.iter().enumerate() {
        if i == start_idx {
            in_trigger_header = is_trigger_statement(&tokens[start_idx..]);
        }
        if let Some(word) = token.as_upper_word() {
            if in_trigger_header && word == "BEGIN" {
                trigger_depth += 1;
            } else if trigger_depth > 0 && word == "END" {
                trigger_depth -= 1;
            }
        }
        if token.kind == TokenKind::Semi && trigger_depth == 0 {
            if i > start_idx {
                let slice = &tokens[start_idx..i];
                let text = sql[slice[0].byte_start..slice[slice.len() - 1].byte_end].trim();
                if !text.is_empty() {
                    result.push((text.to_owned(), slice));
                }
            }
            start_idx = i + 1;
            in_trigger_header = false;
        }
    }
    if trigger_depth > 0 {
        return Err(PluginStoreError::Syntax(
            "unterminated trigger BEGIN ... END block".to_owned(),
        ));
    }
    if start_idx < tokens.len() {
        let slice = &tokens[start_idx..];
        let text = sql[slice[0].byte_start..slice[slice.len() - 1].byte_end].trim();
        if !text.is_empty() {
            result.push((text.to_owned(), slice));
        }
    }
    Ok(result)
}

fn is_trigger_statement(tokens: &[Token]) -> bool {
    let mut idx = 0;
    if tokens.get(idx).and_then(Token::as_upper_word).as_deref() != Some("CREATE") {
        return false;
    }
    idx += 1;
    if matches!(
        tokens.get(idx).and_then(Token::as_upper_word).as_deref(),
        Some("TEMP" | "TEMPORARY")
    ) {
        idx += 1;
    }
    tokens.get(idx).and_then(Token::as_upper_word).as_deref() == Some("TRIGGER")
}

#[expect(
    clippy::too_many_lines,
    reason = "SQL namespace analyzer explicitly handles DDL, DML, CTEs, joins, and foreign keys"
)]
fn validate_statement(
    plugin_id: &str,
    prefix: &str,
    tokens: &[Token],
) -> Result<(), PluginStoreError> {
    let Some(first_word) = tokens.first().and_then(Token::as_upper_word) else {
        return Err(PluginStoreError::Syntax(
            "statement must begin with a SQL keyword".to_owned(),
        ));
    };

    if matches!(
        first_word.as_str(),
        "ATTACH"
            | "DETACH"
            | "PRAGMA"
            | "VACUUM"
            | "REINDEX"
            | "ANALYZE"
            | "BEGIN"
            | "COMMIT"
            | "END"
            | "ROLLBACK"
            | "SAVEPOINT"
            | "RELEASE"
            | "EXPLAIN"
    ) {
        return Err(PluginStoreError::ForbiddenStatement {
            plugin_id: plugin_id.to_owned(),
            keyword: first_word,
        });
    }

    if !matches!(
        first_word.as_str(),
        "SELECT"
            | "WITH"
            | "INSERT"
            | "REPLACE"
            | "UPDATE"
            | "DELETE"
            | "CREATE"
            | "ALTER"
            | "DROP"
    ) {
        return Err(PluginStoreError::ForbiddenStatement {
            plugin_id: plugin_id.to_owned(),
            keyword: first_word,
        });
    }

    for token in tokens {
        if let Some(word) = token.as_upper_word() {
            if matches!(word.as_str(), "ATTACH" | "DETACH" | "PRAGMA") {
                return Err(PluginStoreError::ForbiddenStatement {
                    plugin_id: plugin_id.to_owned(),
                    keyword: word,
                });
            }
            if matches!(
                word.as_str(),
                "SQLITE_MASTER" | "SQLITE_SCHEMA" | "SQLITE_TEMP_MASTER" | "SQLITE_TEMP_SCHEMA"
            ) {
                return Err(PluginStoreError::ForbiddenTable {
                    plugin_id: plugin_id.to_owned(),
                    table: word,
                    required_prefix: prefix.to_owned(),
                });
            }
        } else if let Some(ident) = token.as_ident_name()
            && matches!(
                ident.to_ascii_uppercase().as_str(),
                "SQLITE_MASTER" | "SQLITE_SCHEMA" | "SQLITE_TEMP_MASTER" | "SQLITE_TEMP_SCHEMA"
            )
        {
            return Err(PluginStoreError::ForbiddenTable {
                plugin_id: plugin_id.to_owned(),
                table: ident.to_owned(),
                required_prefix: prefix.to_owned(),
            });
        }
    }

    let ctes = collect_cte_names(tokens);

    let mut i = 0_usize;
    while i < tokens.len() {
        let Some(word) = tokens[i].as_upper_word() else {
            i += 1;
            continue;
        };
        match word.as_str() {
            "CREATE" => {
                i = validate_create(tokens, i + 1, plugin_id, prefix)?;
                continue;
            }
            "ALTER" => {
                i = validate_alter(tokens, i + 1, plugin_id, prefix)?;
                continue;
            }
            "DROP" => {
                i = validate_drop(tokens, i + 1, plugin_id, prefix)?;
                continue;
            }
            "INSERT" => {
                let mut pos = i + 1;
                if tokens.get(pos).and_then(Token::as_upper_word).as_deref() == Some("OR") {
                    pos += 2;
                }
                if tokens.get(pos).and_then(Token::as_upper_word).as_deref() == Some("INTO") {
                    pos += 1;
                }
                check_identifier(tokens, pos, plugin_id, prefix, &ctes, false)?;
                i = pos + 1;
                continue;
            }
            "REPLACE" => {
                let mut pos = i + 1;
                if tokens.get(pos).and_then(Token::as_upper_word).as_deref() == Some("INTO") {
                    pos += 1;
                }
                check_identifier(tokens, pos, plugin_id, prefix, &ctes, false)?;
                i = pos + 1;
                continue;
            }
            "UPDATE" => {
                // Only treat `UPDATE` as a DML target when it starts a statement or follows `;` /
                // `BEGIN` (not inside `ON CONFLICT DO UPDATE` or `CREATE TRIGGER ... UPDATE OF`).
                if is_dml_update(tokens, i) {
                    let mut pos = i + 1;
                    if tokens.get(pos).and_then(Token::as_upper_word).as_deref() == Some("OR") {
                        pos += 2;
                    }
                    check_identifier(tokens, pos, plugin_id, prefix, &ctes, false)?;
                    i = pos + 1;
                    continue;
                }
            }
            "FROM" => {
                if !is_subquery_open(tokens, i + 1) && !is_expression_from(tokens, i) {
                    let next = check_from_clause(tokens, i + 1, plugin_id, prefix, &ctes)?;
                    i = next;
                    continue;
                }
            }
            "JOIN" => {
                if !is_subquery_open(tokens, i + 1) {
                    check_identifier(tokens, i + 1, plugin_id, prefix, &ctes, true)?;
                    i += 2;
                    continue;
                }
            }
            "REFERENCES" => {
                check_identifier(tokens, i + 1, plugin_id, prefix, &ctes, false)?;
                i += 2;
                continue;
            }
            _ => {}
        }
        i += 1;
    }

    Ok(())
}

fn is_dml_update(tokens: &[Token], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    matches!(
        tokens[idx - 1].as_upper_word().as_deref(),
        Some("BEGIN" | "DO")
    ) && tokens
        .get(idx.saturating_sub(2))
        .and_then(Token::as_upper_word)
        .as_deref()
        != Some("CONFLICT")
}

fn is_subquery_open(tokens: &[Token], idx: usize) -> bool {
    matches!(
        tokens.get(idx).map(|t| &t.kind),
        Some(TokenKind::Punct('('))
    )
}

fn is_expression_from(tokens: &[Token], idx: usize) -> bool {
    // Handles `TRIM(... FROM x)` / `SUBSTR` inside function parentheses when preceded by `(` ...
    let mut depth = 0_usize;
    for j in (0..idx).rev() {
        match tokens[j].kind {
            TokenKind::Punct(')') => depth += 1,
            TokenKind::Punct('(') => {
                if depth == 0 {
                    let prev_word = j.checked_sub(1).and_then(|p| tokens[p].as_upper_word());
                    return matches!(prev_word.as_deref(), Some("TRIM" | "EXTRACT" | "SUBSTRING"));
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    false
}

fn collect_cte_names(tokens: &[Token]) -> HashSet<String> {
    let mut ctes = HashSet::new();
    let mut idx = 0_usize;
    if tokens.get(idx).and_then(Token::as_upper_word).as_deref() != Some("WITH") {
        return ctes;
    }
    idx += 1;
    if tokens.get(idx).and_then(Token::as_upper_word).as_deref() == Some("RECURSIVE") {
        idx += 1;
    }
    while let Some(name) = tokens.get(idx).and_then(Token::as_ident_name) {
        ctes.insert(name.to_ascii_lowercase());
        idx += 1;
        if matches!(
            tokens.get(idx).map(|t| &t.kind),
            Some(TokenKind::Punct('('))
        ) {
            idx = skip_parens(tokens, idx);
        }
        if tokens.get(idx).and_then(Token::as_upper_word).as_deref() != Some("AS") {
            break;
        }
        idx += 1;
        if matches!(
            tokens.get(idx).and_then(Token::as_upper_word).as_deref(),
            Some("NOT" | "MATERIALIZED")
        ) {
            if tokens.get(idx).and_then(Token::as_upper_word).as_deref() == Some("NOT") {
                idx += 1;
            }
            if tokens.get(idx).and_then(Token::as_upper_word).as_deref() == Some("MATERIALIZED") {
                idx += 1;
            }
        }
        if !matches!(
            tokens.get(idx).map(|t| &t.kind),
            Some(TokenKind::Punct('('))
        ) {
            break;
        }
        idx = skip_parens(tokens, idx);
        if matches!(
            tokens.get(idx).map(|t| &t.kind),
            Some(TokenKind::Punct(','))
        ) {
            idx += 1;
            continue;
        }
        break;
    }
    ctes
}

fn skip_parens(tokens: &[Token], mut idx: usize) -> usize {
    let mut depth = 0_usize;
    while idx < tokens.len() {
        match tokens[idx].kind {
            TokenKind::Punct('(') => depth += 1,
            TokenKind::Punct(')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return idx + 1;
                }
            }
            _ => {}
        }
        idx += 1;
    }
    idx
}

fn check_from_clause(
    tokens: &[Token],
    mut idx: usize,
    plugin_id: &str,
    prefix: &str,
    ctes: &HashSet<String>,
) -> Result<usize, PluginStoreError> {
    let empty_ctes = ctes;
    loop {
        if is_subquery_open(tokens, idx) {
            return Ok(idx + 1);
        }
        check_identifier(tokens, idx, plugin_id, prefix, empty_ctes, true)?;
        idx += 1;
        // Skip optional alias (`[AS] alias`) and table-valued hints before `,`
        while idx < tokens.len() {
            if matches!(tokens[idx].kind, TokenKind::Punct(',')) {
                idx += 1;
                break;
            }
            if matches!(
                tokens[idx].kind,
                TokenKind::Punct(')' | '(') | TokenKind::Semi
            ) {
                return Ok(idx);
            }
            if let Some(word) = tokens[idx].as_upper_word()
                && matches!(
                    word.as_str(),
                    "WHERE"
                        | "GROUP"
                        | "HAVING"
                        | "ORDER"
                        | "LIMIT"
                        | "UNION"
                        | "INTERSECT"
                        | "EXCEPT"
                        | "WINDOW"
                        | "ON"
                        | "USING"
                        | "SET"
                        | "RETURNING"
                        | "VALUES"
                        | "JOIN"
                        | "LEFT"
                        | "RIGHT"
                        | "FULL"
                        | "INNER"
                        | "OUTER"
                        | "CROSS"
                        | "NATURAL"
                )
            {
                return Ok(idx);
            }
            idx += 1;
        }
        if idx >= tokens.len() {
            return Ok(idx);
        }
    }
}

fn validate_create(
    tokens: &[Token],
    mut idx: usize,
    plugin_id: &str,
    prefix: &str,
) -> Result<usize, PluginStoreError> {
    if matches!(
        tokens.get(idx).and_then(Token::as_upper_word).as_deref(),
        Some("TEMP" | "TEMPORARY" | "UNIQUE")
    ) {
        idx += 1;
    }
    let Some(obj_kind) = tokens.get(idx).and_then(Token::as_upper_word) else {
        return Err(PluginStoreError::Syntax(
            "expected object type after CREATE".to_owned(),
        ));
    };
    idx += 1;
    if obj_kind == "VIRTUAL" {
        return Err(PluginStoreError::ForbiddenStatement {
            plugin_id: plugin_id.to_owned(),
            keyword: "CREATE VIRTUAL TABLE".to_owned(),
        });
    }
    idx = skip_if_not_exists(tokens, idx);
    let empty_ctes = HashSet::new();
    match obj_kind.as_str() {
        "TABLE" | "VIEW" => {
            check_identifier(tokens, idx, plugin_id, prefix, &empty_ctes, false)?;
            Ok(idx + 1)
        }
        "INDEX" => {
            check_identifier(tokens, idx, plugin_id, prefix, &empty_ctes, false)?;
            idx += 1;
            if tokens.get(idx).and_then(Token::as_upper_word).as_deref() != Some("ON") {
                return Err(PluginStoreError::Syntax(
                    "expected ON <table> in CREATE INDEX".to_owned(),
                ));
            }
            idx += 1;
            check_identifier(tokens, idx, plugin_id, prefix, &empty_ctes, false)?;
            Ok(idx + 1)
        }
        "TRIGGER" => {
            check_identifier(tokens, idx, plugin_id, prefix, &empty_ctes, false)?;
            idx += 1;
            while idx < tokens.len() {
                if tokens[idx].as_upper_word().as_deref() == Some("ON") {
                    idx += 1;
                    check_identifier(tokens, idx, plugin_id, prefix, &empty_ctes, false)?;
                    return Ok(idx + 1);
                }
                idx += 1;
            }
            Err(PluginStoreError::Syntax(
                "expected ON <table> in CREATE TRIGGER".to_owned(),
            ))
        }
        other => Err(PluginStoreError::ForbiddenStatement {
            plugin_id: plugin_id.to_owned(),
            keyword: format!("CREATE {other}"),
        }),
    }
}

fn validate_alter(
    tokens: &[Token],
    mut idx: usize,
    plugin_id: &str,
    prefix: &str,
) -> Result<usize, PluginStoreError> {
    if tokens.get(idx).and_then(Token::as_upper_word).as_deref() != Some("TABLE") {
        return Err(PluginStoreError::ForbiddenStatement {
            plugin_id: plugin_id.to_owned(),
            keyword: "ALTER".to_owned(),
        });
    }
    idx += 1;
    let empty_ctes = HashSet::new();
    check_identifier(tokens, idx, plugin_id, prefix, &empty_ctes, false)?;
    idx += 1;
    if tokens.get(idx).and_then(Token::as_upper_word).as_deref() == Some("RENAME")
        && tokens
            .get(idx + 1)
            .and_then(Token::as_upper_word)
            .as_deref()
            == Some("TO")
    {
        check_identifier(tokens, idx + 2, plugin_id, prefix, &empty_ctes, false)?;
        return Ok(idx + 3);
    }
    Ok(idx)
}

fn validate_drop(
    tokens: &[Token],
    mut idx: usize,
    plugin_id: &str,
    prefix: &str,
) -> Result<usize, PluginStoreError> {
    let Some(obj_kind) = tokens.get(idx).and_then(Token::as_upper_word) else {
        return Err(PluginStoreError::Syntax(
            "expected object type after DROP".to_owned(),
        ));
    };
    if !matches!(obj_kind.as_str(), "TABLE" | "INDEX" | "VIEW" | "TRIGGER") {
        return Err(PluginStoreError::ForbiddenStatement {
            plugin_id: plugin_id.to_owned(),
            keyword: format!("DROP {obj_kind}"),
        });
    }
    idx += 1;
    if tokens.get(idx).and_then(Token::as_upper_word).as_deref() == Some("IF")
        && tokens
            .get(idx + 1)
            .and_then(Token::as_upper_word)
            .as_deref()
            == Some("EXISTS")
    {
        idx += 2;
    }
    let empty_ctes = HashSet::new();
    check_identifier(tokens, idx, plugin_id, prefix, &empty_ctes, false)?;
    Ok(idx + 1)
}

fn skip_if_not_exists(tokens: &[Token], idx: usize) -> usize {
    if tokens.get(idx).and_then(Token::as_upper_word).as_deref() == Some("IF")
        && tokens
            .get(idx + 1)
            .and_then(Token::as_upper_word)
            .as_deref()
            == Some("NOT")
        && tokens
            .get(idx + 2)
            .and_then(Token::as_upper_word)
            .as_deref()
            == Some("EXISTS")
    {
        idx + 3
    } else {
        idx
    }
}

fn check_identifier(
    tokens: &[Token],
    idx: usize,
    plugin_id: &str,
    prefix: &str,
    ctes: &HashSet<String>,
    allow_cte: bool,
) -> Result<(), PluginStoreError> {
    let Some(token) = tokens.get(idx) else {
        return Err(PluginStoreError::Syntax(
            "expected table or object identifier".to_owned(),
        ));
    };
    let Some(name) = token.as_ident_name() else {
        return Err(PluginStoreError::Syntax(
            "expected table or object identifier".to_owned(),
        ));
    };
    if matches!(
        tokens.get(idx + 1).map(|t| &t.kind),
        Some(TokenKind::Punct('.'))
    ) {
        let second = tokens
            .get(idx + 2)
            .and_then(Token::as_ident_name)
            .unwrap_or("*");
        return Err(PluginStoreError::SchemaQualifiedIdentifier {
            plugin_id: plugin_id.to_owned(),
            identifier: format!("{name}.{second}"),
        });
    }
    let lower = name.to_ascii_lowercase();
    if allow_cte && ctes.contains(&lower) {
        return Ok(());
    }
    if !lower.starts_with(prefix) {
        return Err(PluginStoreError::ForbiddenTable {
            plugin_id: plugin_id.to_owned(),
            table: name.to_owned(),
            required_prefix: prefix.to_owned(),
        });
    }
    Ok(())
}
