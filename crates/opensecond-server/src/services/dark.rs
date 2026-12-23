//! Kernel storage adapter bridging `opensecond-plugin-dark` to the isolated `DarkStore`
//! (`dark.db`, excluded from backups).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::Clock;
use opensecond_core::dark::DarkRole;
use opensecond_db::{DARK_FILE, DarkStore};
use opensecond_plugin_dark::DarkPlugin;
pub use opensecond_plugin_dark::{
    DarkError, DarkLineRecord, DarkLineStore, DarkModels, DarkService, DarkStoreError,
    DarkStoreOpener, chat_model,
};
use tokio_util::sync::CancellationToken;

/// Builds a [`DarkService`] backed by `dark.db` inside `folder`, bound to `plugin` when present.
#[must_use]
pub fn build_dark_service(
    folder: &Path,
    clock: Arc<dyn Clock>,
    models: DarkModels,
    stopping: CancellationToken,
    plugin: Option<&DarkPlugin>,
) -> DarkService {
    let opener: Arc<dyn DarkStoreOpener> = Arc::new(KernelDarkStoreOpener {
        path: folder.join(DARK_FILE),
    });
    match plugin {
        Some(plugin) => plugin.build_service(opener, clock, models, stopping),
        None => DarkService::new(opener, clock, models, stopping),
    }
}

#[derive(Clone, Debug)]
struct KernelDarkStoreOpener {
    path: PathBuf,
}

impl DarkStoreOpener for KernelDarkStoreOpener {
    fn open(&self) -> BoxFuture<'_, Result<Arc<dyn DarkLineStore>, DarkStoreError>> {
        let path = self.path.clone();
        Box::pin(async move {
            let store = DarkStore::open(&path)
                .await
                .map_err(|err| DarkStoreError(err.to_string()))?;
            Ok(Arc::new(KernelDarkLineStore(store)) as Arc<dyn DarkLineStore>)
        })
    }

    fn is_initialized(&self) -> bool {
        self.path.is_file()
    }

    fn file_name(&self) -> &'static str {
        DARK_FILE
    }
}

#[derive(Clone, Debug)]
struct KernelDarkLineStore(DarkStore);

impl DarkLineStore for KernelDarkLineStore {
    fn lines(&self) -> BoxFuture<'_, Result<Vec<DarkLineRecord>, DarkStoreError>> {
        Box::pin(async move {
            Ok(self
                .0
                .lines()
                .await
                .map_err(|err| DarkStoreError(err.to_string()))?
                .into_iter()
                .map(|line| DarkLineRecord {
                    id: line.id,
                    role: line.role,
                    text: line.text,
                    at: line.at,
                })
                .collect())
        })
    }

    fn add<'a>(
        &'a self,
        role: DarkRole,
        text: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<DarkLineRecord, DarkStoreError>> {
        Box::pin(async move {
            let line = self
                .0
                .add(role, text, now)
                .await
                .map_err(|err| DarkStoreError(err.to_string()))?;
            Ok(DarkLineRecord {
                id: line.id,
                role: line.role,
                text: line.text,
                at: line.at,
            })
        })
    }

    fn clear(&self) -> BoxFuture<'_, Result<(), DarkStoreError>> {
        Box::pin(async move {
            self.0
                .clear()
                .await
                .map_err(|err| DarkStoreError(err.to_string()))
        })
    }
}
