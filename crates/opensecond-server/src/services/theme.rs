//! Kernel adapter bridging `opensecond-plugin-theme` to `opensecond-db` stores.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::theme::ThemeChoice;
use opensecond_core::Clock;
use opensecond_db::{LogStore, SettingKey, SettingStore};
pub use opensecond_plugin_theme::{
    MemoryThemeStorage, THEME_KEY, ThemeError, ThemeService, ThemeStorage, ThemeStorageError, page,
};

/// Builds a [`ThemeService`] backed by the kernel `SettingStore` and `LogStore`.
#[must_use]
pub fn build_theme_service(
    settings: SettingStore,
    log: LogStore,
    clock: Arc<dyn Clock>,
) -> ThemeService {
    ThemeService::new(Arc::new(KernelThemeStorage { settings, log }), clock)
}

#[derive(Clone, Debug)]
struct KernelThemeStorage {
    settings: SettingStore,
    log: LogStore,
}

impl ThemeStorage for KernelThemeStorage {
    fn get_choice(
        &self,
        key: &str,
    ) -> BoxFuture<'_, Result<Option<ThemeChoice>, ThemeStorageError>> {
        let key: SettingKey<ThemeChoice> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.settings
                .get(&key)
                .await
                .map_err(|err| ThemeStorageError(err.to_string()))
        })
    }

    fn set_choice(
        &self,
        key: &str,
        choice: &ThemeChoice,
    ) -> BoxFuture<'_, Result<(), ThemeStorageError>> {
        let key: SettingKey<ThemeChoice> = SettingKey::named(key.to_owned());
        let choice = choice.clone();
        Box::pin(async move {
            self.settings
                .set(&key, &choice)
                .await
                .map_err(|err| ThemeStorageError(err.to_string()))
        })
    }

    fn log_change(
        &self,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), ThemeStorageError>> {
        Box::pin(async move {
            self.log
                .add(text, at)
                .await
                .map(|_| ())
                .map_err(|err| ThemeStorageError(err.to_string()))
        })
    }
}
