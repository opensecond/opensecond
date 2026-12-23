//! Kernel-supplied storage ports for the off-the-record Dark Room (`dark.db`).

use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::dark::DarkRole;

/// One persisted line of the off-the-record room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DarkLineRecord {
    /// Its id.
    pub id: i64,
    /// Who said it.
    pub role: DarkRole,
    /// What was said.
    pub text: String,
    /// When.
    pub at: Timestamp,
}

/// Failure reading or writing the isolated Dark Room database.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{0}")]
pub struct DarkStoreError(pub String);

/// Opened handle to the isolated Dark Room store (`dark.db`).
pub trait DarkLineStore: fmt::Debug + Send + Sync {
    /// Lists all chat lines, oldest first.
    fn lines(&self) -> BoxFuture<'_, Result<Vec<DarkLineRecord>, DarkStoreError>>;

    /// Appends one line said by `role` at `now`.
    fn add<'a>(
        &'a self,
        role: DarkRole,
        text: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<DarkLineRecord, DarkStoreError>>;

    /// Deletes the whole chat and reclaims freed pages.
    fn clear(&self) -> BoxFuture<'_, Result<(), DarkStoreError>>;
}

/// Lazily opens the isolated Dark Room store only when the room is actually used.
pub trait DarkStoreOpener: fmt::Debug + Send + Sync {
    /// Opens (creating if needed) the isolated store.
    fn open(&self) -> BoxFuture<'_, Result<Arc<dyn DarkLineStore>, DarkStoreError>>;

    /// Returns `true` when the isolated store file already exists on disk (no I/O open).
    fn is_initialized(&self) -> bool;

    /// Returns the isolated file name shown in non-sensitive diagnostics (e.g. `dark.db`).
    fn file_name(&self) -> &str;
}
