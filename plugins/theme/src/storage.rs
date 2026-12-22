//! Domain-neutral persistence and plugin-isolated change telemetry for Theme & Appearance.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::theme::ThemeChoice;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam};
use serde_json::Value;

/// Maximum telemetry entries retained in `plugin_theme_changes`.
const MAX_CHANGES_KEPT: usize = 200;

/// Error returned by a [`ThemeStorage`] backend.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ThemeStorageError(pub String);

/// Domain-neutral persistence port injected by the microkernel host.
pub trait ThemeStorage: fmt::Debug + Send + Sync {
    /// Reads the saved [`ThemeChoice`] for `key`, if any.
    fn get_choice(
        &self,
        key: &str,
    ) -> BoxFuture<'_, Result<Option<ThemeChoice>, ThemeStorageError>>;

    /// Persists `choice` under `key`.
    fn set_choice(
        &self,
        key: &str,
        choice: &ThemeChoice,
    ) -> BoxFuture<'_, Result<(), ThemeStorageError>>;

    /// Appends a human-readable theme change entry to the server log.
    fn log_change(
        &self,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), ThemeStorageError>>;
}

/// In-memory [`ThemeStorage`] implementation for standalone unit tests.
#[derive(Debug, Default)]
pub struct MemoryThemeStorage {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    choices: BTreeMap<String, ThemeChoice>,
    logs: Vec<(String, Timestamp)>,
}

impl MemoryThemeStorage {
    /// Creates an empty in-memory theme store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns all logged change lines.
    #[must_use]
    pub fn logs(&self) -> Vec<(String, Timestamp)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .logs
            .clone()
    }

    /// Inserts a raw [`ThemeChoice`] under `key` (used to test legacy saved values).
    pub fn seed_choice(&self, key: &str, choice: ThemeChoice) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .choices
            .insert(key.to_owned(), choice);
    }
}

impl ThemeStorage for MemoryThemeStorage {
    fn get_choice(
        &self,
        key: &str,
    ) -> BoxFuture<'_, Result<Option<ThemeChoice>, ThemeStorageError>> {
        let key = key.to_owned();
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .choices
                .get(&key)
                .cloned())
        })
    }

    fn set_choice(
        &self,
        key: &str,
        choice: &ThemeChoice,
    ) -> BoxFuture<'_, Result<(), ThemeStorageError>> {
        let key = key.to_owned();
        let choice = choice.clone();
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .choices
                .insert(key, choice);
            Ok(())
        })
    }

    fn log_change(
        &self,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), ThemeStorageError>> {
        Box::pin(async move {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .logs
                .push((text, at));
            Ok(())
        })
    }
}

/// Plugin-isolated SQLite telemetry store backed by `plugin_theme_changes`.
#[derive(Clone, Debug)]
pub(crate) struct ThemeTelemetryStore {
    store: PluginStoreHandle,
}

impl ThemeTelemetryStore {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn record(
        &self,
        change_id: String,
        preset: String,
        appearance: String,
        accent: Option<String>,
        source: String,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        let accent_param = accent.map_or(SqlParam::Null, SqlParam::Text);
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_theme_changes \
                 (change_id, preset, appearance, accent, source, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(change_id),
                    SqlParam::Text(preset),
                    SqlParam::Text(appearance),
                    accent_param,
                    SqlParam::Text(source),
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        self.prune().await
    }

    async fn prune(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_CHANGES_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT change_id FROM plugin_theme_changes \
                 ORDER BY created_at_secs DESC, change_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Some(id) = row.get("change_id").and_then(Value::as_str) {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_theme_changes WHERE change_id = ?",
                        vec![SqlParam::Text(id.to_owned())],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn count(&self) -> Result<usize, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT COUNT(*) AS cnt FROM plugin_theme_changes",
                Vec::new(),
            )
            .await?;
        let cnt = rows
            .first()
            .and_then(|r| r.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        Ok(usize::try_from(cnt).unwrap_or(0))
    }
}
