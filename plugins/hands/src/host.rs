//! Domain-neutral storage, notifier, remote Chrome discovery, and telemetry for the Hands plugin.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::chrome_profiles::DiscoveredBrowserProfile;
use opensecond_core::push::Alert;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam};
use serde_json::Value;

/// Maximum telemetry rows retained in `plugin_hands_events`.
const MAX_TELEMETRY_ROWS: usize = 200;

/// Error returned by a [`HandsSettingsStorage`] or [`ChromeProfileStore`] implementation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct HandsStorageError(pub String);

/// Narrow key-value JSON settings store for browser hold and allowed Mac app lists.
pub trait HandsSettingsStorage: fmt::Debug + Send + Sync {
    /// Reads a JSON setting value for `key`.
    fn get_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, HandsStorageError>>;

    /// Stores a JSON setting value for `key`.
    fn set_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>>;

    /// Removes `key`.
    fn remove_json<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), HandsStorageError>>;
}

/// In-memory [`HandsSettingsStorage`] for standalone plugin tests.
#[derive(Debug, Default)]
pub struct MemoryHandsSettings {
    values: Mutex<BTreeMap<String, Value>>,
}

impl MemoryHandsSettings {
    /// Creates an empty in-memory settings map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl HandsSettingsStorage for MemoryHandsSettings {
    fn get_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .values
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(key)
                .cloned())
        })
    }

    fn set_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.values
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.to_owned(), value);
            Ok(())
        })
    }

    fn remove_json<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.values
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(key);
            Ok(())
        })
    }
}

/// Narrow activity log and push alert sink used by browser and Mac surfaces.
pub trait HandsNotifier: fmt::Debug + Send + Sync {
    /// Records an activity line.
    fn log_activity(&self, line: String) -> BoxFuture<'_, Result<(), HandsStorageError>>;

    /// Sends a push alert to the owner's phones (when push delivery is configured).
    fn push_alert(&self, alert: Alert) -> BoxFuture<'_, ()>;
}

/// No-op notifier for standalone plugin tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoHandsNotifier;

impl HandsNotifier for NoHandsNotifier {
    fn log_activity(&self, _line: String) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async { Ok(()) })
    }

    fn push_alert(&self, _alert: Alert) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// A paired Chrome extension profile record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeProfileRecord {
    /// Numeric profile id.
    pub id: i64,
    /// Short name (`chrome:<name>`).
    pub name: String,
    /// Optional display label.
    pub label: Option<String>,
    /// Signed-in Google email (`Some("")` when explicitly none).
    pub email: Option<String>,
    /// Machine label where this profile runs.
    pub machine: Option<String>,
    /// Operating system reported by the extension.
    pub os: Option<String>,
    /// Extension version.
    pub version: Option<String>,
    /// Browser version string.
    pub agent: Option<String>,
    /// Extension id.
    pub ext: Option<String>,
    /// When the profile was paired.
    pub created: Timestamp,
    /// When the profile last connected.
    pub seen: Option<Timestamp>,
}

impl ChromeProfileRecord {
    /// Display label, falling back to `name`.
    #[must_use]
    pub fn label(&self) -> &str {
        self.label
            .as_deref()
            .filter(|l| !l.is_empty())
            .unwrap_or(&self.name)
    }
}

/// Metadata reported by the Chrome extension on hello.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChromeProfileAbout {
    /// Extension version.
    pub version: Option<String>,
    /// Google account email.
    pub email: Option<String>,
    /// Operating system.
    pub os: Option<String>,
    /// Browser version string.
    pub agent: Option<String>,
    /// Extension id.
    pub ext: Option<String>,
}

/// Persistence port for paired Chrome profiles and per-task browser bindings.
pub trait ChromeProfileStore: fmt::Debug + Send + Sync {
    /// Lists every active (non-revoked) paired profile, oldest first.
    fn profiles(&self) -> BoxFuture<'_, Result<Vec<ChromeProfileRecord>, HandsStorageError>>;

    /// Returns active profile `id`.
    fn profile(
        &self,
        id: i64,
    ) -> BoxFuture<'_, Result<Option<ChromeProfileRecord>, HandsStorageError>>;

    /// Returns active profile whose token hashes to `hash`.
    fn by_token<'a>(
        &'a self,
        hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChromeProfileRecord>, HandsStorageError>>;

    /// Inserts a newly paired profile.
    fn insert<'a>(
        &'a self,
        name: &'a str,
        label: &'a str,
        hash: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<ChromeProfileRecord, HandsStorageError>>;

    /// Updates a profile's token hash on re-pair.
    fn set_token<'a>(
        &'a self,
        id: i64,
        hash: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>>;

    /// Marks profile `id` revoked at `at` and clears task assignments pointing to it.
    fn revoke(&self, id: i64, at: Timestamp) -> BoxFuture<'_, Result<(), HandsStorageError>>;

    /// Renames profile `id`.
    fn rename<'a>(
        &'a self,
        id: i64,
        name: &'a str,
        label: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>>;

    /// Stores metadata reported by profile `id`.
    fn about(
        &self,
        id: i64,
        about: ChromeProfileAbout,
    ) -> BoxFuture<'_, Result<(), HandsStorageError>>;

    /// Sets the machine label for profile `id`.
    fn set_machine<'a>(
        &'a self,
        id: i64,
        machine: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>>;

    /// Updates the last-seen timestamp for profile `id`.
    fn seen(&self, id: i64, at: Timestamp) -> BoxFuture<'_, Result<(), HandsStorageError>>;

    /// Returns the browser id assigned to `task` (`Some(0)` = own browser).
    fn task_browser(&self, task: i64) -> BoxFuture<'_, Result<Option<i64>, HandsStorageError>>;

    /// Assigns `task` to `device` (`0` = own browser) at `at`.
    fn set_task_browser(
        &self,
        task: i64,
        device: i64,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), HandsStorageError>>;

    /// Clears `task`'s browser assignment.
    fn clear_task_browser(&self, task: i64) -> BoxFuture<'_, Result<(), HandsStorageError>>;

    /// Lists task ids assigned to `device`.
    fn tasks_of(&self, device: i64) -> BoxFuture<'_, Result<Vec<i64>, HandsStorageError>>;

    /// Moves all tasks assigned to `from` over to `to`.
    fn move_tasks(&self, from: i64, to: i64) -> BoxFuture<'_, Result<(), HandsStorageError>>;
}

/// In-memory [`ChromeProfileStore`] for standalone plugin tests.
#[derive(Debug, Default)]
pub struct MemoryChromeStore {
    inner: Mutex<MemoryChromeState>,
}

#[derive(Debug, Default)]
struct MemoryChromeState {
    next_id: i64,
    profiles: Vec<(ChromeProfileRecord, String, bool)>,
    task_browsers: BTreeMap<i64, i64>,
}

impl MemoryChromeStore {
    /// Creates an empty in-memory Chrome profile store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryChromeState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ChromeProfileStore for MemoryChromeStore {
    fn profiles(&self) -> BoxFuture<'_, Result<Vec<ChromeProfileRecord>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .profiles
                .iter()
                .filter(|(_, _, revoked)| !revoked)
                .map(|(rec, _, _)| rec.clone())
                .collect())
        })
    }

    fn profile(
        &self,
        id: i64,
    ) -> BoxFuture<'_, Result<Option<ChromeProfileRecord>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .profiles
                .iter()
                .find(|(rec, _, revoked)| !revoked && rec.id == id)
                .map(|(rec, _, _)| rec.clone()))
        })
    }

    fn by_token<'a>(
        &'a self,
        hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChromeProfileRecord>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .profiles
                .iter()
                .find(|(_, tok, revoked)| !revoked && tok == hash)
                .map(|(rec, _, _)| rec.clone()))
        })
    }

    fn insert<'a>(
        &'a self,
        name: &'a str,
        label: &'a str,
        hash: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<ChromeProfileRecord, HandsStorageError>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.next_id += 1;
            let rec = ChromeProfileRecord {
                id: state.next_id,
                name: name.to_owned(),
                label: Some(label.to_owned()),
                email: None,
                machine: None,
                os: None,
                version: None,
                agent: None,
                ext: None,
                created: at,
                seen: None,
            };
            state.profiles.push((rec.clone(), hash.to_owned(), false));
            Ok(rec)
        })
    }

    fn set_token<'a>(
        &'a self,
        id: i64,
        hash: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            if let Some((_, tok, _)) = self
                .lock()
                .profiles
                .iter_mut()
                .find(|(rec, _, revoked)| !revoked && rec.id == id)
            {
                hash.clone_into(tok);
            }
            Ok(())
        })
    }

    fn revoke(&self, id: i64, _at: Timestamp) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            let mut state = self.lock();
            if let Some((_, _, revoked)) =
                state.profiles.iter_mut().find(|(rec, _, _)| rec.id == id)
            {
                *revoked = true;
            }
            state.task_browsers.retain(|_, dev| *dev != id);
            Ok(())
        })
    }

    fn rename<'a>(
        &'a self,
        id: i64,
        name: &'a str,
        label: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            if let Some((rec, _, _)) = self
                .lock()
                .profiles
                .iter_mut()
                .find(|(rec, _, _)| rec.id == id)
            {
                name.clone_into(&mut rec.name);
                rec.label = Some(label.to_owned());
            }
            Ok(())
        })
    }

    fn about(
        &self,
        id: i64,
        about: ChromeProfileAbout,
    ) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            if let Some((rec, _, _)) = self
                .lock()
                .profiles
                .iter_mut()
                .find(|(rec, _, _)| rec.id == id)
            {
                if let Some(v) = about.version {
                    rec.version = Some(v);
                }
                if let Some(v) = about.email {
                    rec.email = Some(v);
                }
                if let Some(v) = about.os {
                    rec.os = Some(v);
                }
                if let Some(v) = about.agent {
                    rec.agent = Some(v);
                }
                if let Some(v) = about.ext {
                    rec.ext = Some(v);
                }
            }
            Ok(())
        })
    }

    fn set_machine<'a>(
        &'a self,
        id: i64,
        machine: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            if let Some((rec, _, _)) = self
                .lock()
                .profiles
                .iter_mut()
                .find(|(rec, _, _)| rec.id == id)
            {
                rec.machine = Some(machine.to_owned());
            }
            Ok(())
        })
    }

    fn seen(&self, id: i64, at: Timestamp) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            if let Some((rec, _, _)) = self
                .lock()
                .profiles
                .iter_mut()
                .find(|(rec, _, _)| rec.id == id)
            {
                rec.seen = Some(at);
            }
            Ok(())
        })
    }

    fn task_browser(&self, task: i64) -> BoxFuture<'_, Result<Option<i64>, HandsStorageError>> {
        Box::pin(async move { Ok(self.lock().task_browsers.get(&task).copied()) })
    }

    fn set_task_browser(
        &self,
        task: i64,
        device: i64,
        _at: Timestamp,
    ) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.lock().task_browsers.insert(task, device);
            Ok(())
        })
    }

    fn clear_task_browser(&self, task: i64) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.lock().task_browsers.remove(&task);
            Ok(())
        })
    }

    fn tasks_of(&self, device: i64) -> BoxFuture<'_, Result<Vec<i64>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .lock()
                .task_browsers
                .iter()
                .filter(|(_, dev)| **dev == device)
                .map(|(task, _)| *task)
                .collect())
        })
    }

    fn move_tasks(&self, from: i64, to: i64) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            for dev in self.lock().task_browsers.values_mut() {
                if *dev == from {
                    *dev = to;
                }
            }
            Ok(())
        })
    }
}

/// Port fetching locally discovered Chrome profiles from connected runners.
pub trait RemoteChromeDiscoveryPort: fmt::Debug + Send + Sync {
    /// Returns `(profile, machine_label)` pairs discovered across connected runners.
    fn discover_remote(&self) -> BoxFuture<'_, Vec<(DiscoveredBrowserProfile, String)>>;
}

/// No remote runner discovery port configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRemoteChromeDiscovery;

impl RemoteChromeDiscoveryPort for NoRemoteChromeDiscovery {
    fn discover_remote(&self) -> BoxFuture<'_, Vec<(DiscoveredBrowserProfile, String)>> {
        Box::pin(async { Vec::new() })
    }
}

/// Narrow guard port used by `browser_gate` to re-raise or clear a pending Go ahead card.
pub trait BrowserGateControl: fmt::Debug + Send + Sync {
    /// Re-raises task `task`'s pending Go ahead card.
    fn reraise(&self, task: i64) -> BoxFuture<'_, Result<String, String>>;

    /// Clears task `task`'s pending Go ahead card.
    fn clear_gate(&self, task: i64) -> BoxFuture<'_, Result<String, String>>;
}

/// Default no-op [`BrowserGateControl`] when the host guard is not bound.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoBrowserGateControl;

impl BrowserGateControl for NoBrowserGateControl {
    fn reraise(&self, _task: i64) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Err("browser gate control is not bound".to_owned()) })
    }

    fn clear_gate(&self, _task: i64) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Err("browser gate control is not bound".to_owned()) })
    }
}

/// Bounded telemetry store backed by `plugin_hands_events`.
#[derive(Clone, Debug)]
pub struct HandsTelemetryStore {
    store: PluginStoreHandle,
}

impl HandsTelemetryStore {
    /// Wraps the plugin-scoped SQLite handle.
    #[must_use]
    pub fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    /// Inserts a surface event row and prunes rows beyond `MAX_TELEMETRY_ROWS`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the underlying plugin store query fails.
    pub async fn record(
        &self,
        id: String,
        surface: &str,
        action: &str,
        detail: Option<&str>,
        recorded_at: Timestamp,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT INTO plugin_hands_events (id, surface, action, detail, recorded_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                vec![
                    SqlParam::Text(id),
                    SqlParam::Text(surface.to_owned()),
                    SqlParam::Text(action.to_owned()),
                    detail.map_or(SqlParam::Null, |v| SqlParam::Text(v.to_owned())),
                    SqlParam::Text(recorded_at.to_string()),
                ],
            )
            .await?;
        self.store
            .execute(
                "DELETE FROM plugin_hands_events WHERE id NOT IN (\
                 SELECT id FROM plugin_hands_events ORDER BY recorded_at DESC LIMIT ?1)",
                vec![SqlParam::Integer(
                    i64::try_from(MAX_TELEMETRY_ROWS).unwrap_or(200),
                )],
            )
            .await?;
        Ok(())
    }

    /// Counts retained telemetry rows.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when the underlying plugin store query fails.
    pub async fn count(&self) -> Result<i64, PluginError> {
        let rows = self
            .store
            .query("SELECT COUNT(*) AS cnt FROM plugin_hands_events", vec![])
            .await?;
        Ok(rows
            .first()
            .and_then(|row| row.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0))
    }
}
