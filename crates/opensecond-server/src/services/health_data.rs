//! Kernel storage adapter bridging `opensecond-plugin-health` to `HealthStore`, `SettingStore`,
//! and `ActivityLog`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::Clock;
use opensecond_db::{HealthStore, SettingKey, SettingStore};
use opensecond_plugin_health::HealthPlugin;
pub use opensecond_plugin_health::{
    HealthDataService, HealthDataStorage, HealthError, HealthParts, HealthProject,
    HealthStorageError, NoWalkTasks, WalkTaskError, WalkTasks,
};
use serde_json::Value;

use crate::services::activity::ActivityLog;

/// Builds a [`HealthDataService`] backed by kernel stores, bound to `plugin` when present.
#[must_use]
pub fn build_health_data_service(
    store: HealthStore,
    settings: SettingStore,
    activity: ActivityLog,
    walks: Arc<dyn WalkTasks>,
    clock: Arc<dyn Clock>,
    plugin: Option<&HealthPlugin>,
) -> HealthDataService {
    let parts = HealthParts {
        storage: Arc::new(KernelHealthDataStorage {
            store,
            settings,
            activity,
        }),
        walks,
        clock,
    };
    match plugin {
        Some(plugin) => plugin.build_service(parts),
        None => HealthDataService::new(parts),
    }
}

#[derive(Clone, Debug)]
struct KernelHealthDataStorage {
    store: HealthStore,
    settings: SettingStore,
    activity: ActivityLog,
}

impl HealthDataStorage for KernelHealthDataStorage {
    fn put_health_days(
        &self,
        days: Vec<(String, String)>,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), HealthStorageError>> {
        Box::pin(async move {
            self.store
                .put_health(days, at)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn health_day<'a>(
        &'a self,
        date: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, HealthStorageError>> {
        Box::pin(async move {
            self.store
                .health_day(date)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn recent_health_days(
        &self,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<String>, HealthStorageError>> {
        Box::pin(async move {
            self.store
                .recent_health(limit)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn put_screentime_days(
        &self,
        days: Vec<(String, String, String)>,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), HealthStorageError>> {
        Box::pin(async move {
            self.store
                .put_screentime(days, at)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn screentime_since<'a>(
        &'a self,
        from: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, HealthStorageError>> {
        Box::pin(async move {
            self.store
                .screentime_since(from)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn get_setting_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, HealthStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn set_setting_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), HealthStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .set(&key, &value)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn remove_setting<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), HealthStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .remove(&key)
                .await
                .map(|_| ())
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }

    fn record_activity(&self, note: String) -> BoxFuture<'_, Result<(), HealthStorageError>> {
        Box::pin(async move {
            self.activity
                .note(note)
                .await
                .map_err(|err| HealthStorageError(err.to_string()))
        })
    }
}
