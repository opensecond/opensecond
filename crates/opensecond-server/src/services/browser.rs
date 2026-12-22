//! Kernel adapter bridging `opensecond-plugin-hands`'s browser surface to `SettingStore`,
//! `ActivityLog`, and `PushService`.

use std::path::Path;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::Clock;
use opensecond_core::push::Alert;
use opensecond_db::{SettingKey, SettingStore};
use opensecond_plugin_hands::browser::desk::{StepGate, TaskDesk};
use opensecond_plugin_hands::browser::engine::BrowserEngine;
use opensecond_plugin_hands::browser::files::Places;
use opensecond_plugin_hands::browser::surface::{BrowserLog, Kit};
pub use opensecond_plugin_hands::browser::{
    Act, BrowserArgs, BrowserInput, BrowserParts, BrowserRefused, BrowserService, Control,
    NoLiveView, cdp, desk, engine, files, surface, whatsapp,
};
use opensecond_plugin_hands::chrome::ChromeService;
use opensecond_plugin_hands::host::{HandsNotifier, HandsSettingsStorage, HandsStorageError};
use serde_json::Value;

use crate::services::activity::ActivityLog;
use crate::services::push::PushService;

/// Kernel JSON settings adapter over `SettingStore`.
#[derive(Clone, Debug)]
pub struct KernelHandsSettings(SettingStore);

impl KernelHandsSettings {
    /// Wraps `settings`.
    #[must_use]
    pub const fn new(settings: SettingStore) -> Self {
        Self(settings)
    }
}

impl HandsSettingsStorage for KernelHandsSettings {
    fn get_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, HandsStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.0
                .get(&key)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn set_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.0
                .set(&key, &value)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn remove_json<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.0
                .remove(&key)
                .await
                .map(|_| ())
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }
}

/// Kernel activity log and push alert adapter over `ActivityLog` and `PushService`.
#[derive(Clone, Debug)]
pub struct KernelHandsNotifier {
    activity: ActivityLog,
    push: Option<PushService>,
}

impl KernelHandsNotifier {
    /// Wraps `activity` and optional `push`.
    #[must_use]
    pub fn new(activity: ActivityLog, push: Option<PushService>) -> Self {
        Self { activity, push }
    }
}

impl HandsNotifier for KernelHandsNotifier {
    fn log_activity(&self, line: String) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.activity
                .note(line)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn push_alert(&self, alert: Alert) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(push) = &self.push {
                push.push(&alert).await;
            }
        })
    }
}

/// Builds a kernel-backed [`Kit`] for browser, Chrome, and Mac hands surfaces.
#[must_use]
pub fn build_kit(
    desk: Arc<dyn TaskDesk>,
    gate: Arc<dyn StepGate>,
    push: Option<PushService>,
    activity: ActivityLog,
    clock: Arc<dyn Clock>,
    data_dir: &Path,
) -> Kit {
    Kit {
        desk,
        gate,
        notifier: Arc::new(KernelHandsNotifier::new(activity, push)),
        clock,
        logs: BrowserLog::new(data_dir),
    }
}

/// Builds a kernel-backed [`BrowserService`].
#[must_use]
pub fn build_browser_service(
    engine: Arc<dyn BrowserEngine>,
    kit: Kit,
    settings: SettingStore,
    places: Places,
    live_view: Option<String>,
    chrome: ChromeService,
) -> BrowserService {
    BrowserService::new(BrowserParts {
        engine,
        kit,
        settings: Arc::new(KernelHandsSettings::new(settings)),
        places,
        live_view,
        chrome,
    })
}
