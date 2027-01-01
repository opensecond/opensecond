//! Kernel adapter bridging `opensecond-plugin-hands`'s Chrome service to `ChromeStore` and
//! `RunnerService`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::RandomSource;
use opensecond_core::chrome_profiles::DiscoveredBrowserProfile;
use opensecond_db::{ChromeAbout, ChromeProfileRow, ChromeStore};
use opensecond_plugin_hands::browser::surface::Kit;
pub use opensecond_plugin_hands::chrome::*;
use opensecond_plugin_hands::host::{
    ChromeProfileAbout, ChromeProfileRecord, ChromeProfileStore, HandsStorageError,
    RemoteChromeDiscoveryPort,
};
use opensecond_plugin_hands::mac::MacHelper;

use crate::services::runner_api::Verb;
use crate::services::runners::RunnerService;

/// Kernel adapter exposing `ChromeStore` to `opensecond-plugin-hands`.
#[derive(Clone, Debug)]
struct KernelChromeStore {
    store: ChromeStore,
    task_browsers: Arc<Mutex<BTreeMap<i64, i64>>>,
}

impl KernelChromeStore {
    fn new(store: ChromeStore) -> Self {
        Self {
            store,
            task_browsers: Arc::default(),
        }
    }
}

fn record_of(row: ChromeProfileRow) -> ChromeProfileRecord {
    ChromeProfileRecord {
        id: row.id,
        name: row.name,
        label: row.label,
        email: row.email,
        machine: row.machine,
        os: row.os,
        version: row.version,
        agent: row.agent,
        ext: row.ext,
        created: row.created,
        seen: row.seen,
    }
}

impl ChromeProfileStore for KernelChromeStore {
    fn profiles(&self) -> BoxFuture<'_, Result<Vec<ChromeProfileRecord>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .store
                .profiles()
                .await
                .map_err(|err| HandsStorageError(err.to_string()))?
                .into_iter()
                .map(record_of)
                .collect())
        })
    }

    fn profile(
        &self,
        id: i64,
    ) -> BoxFuture<'_, Result<Option<ChromeProfileRecord>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .store
                .profile(id)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))?
                .map(record_of))
        })
    }

    fn by_token<'a>(
        &'a self,
        hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChromeProfileRecord>, HandsStorageError>> {
        Box::pin(async move {
            Ok(self
                .store
                .by_token(hash)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))?
                .map(record_of))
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
            self.store
                .insert(name, label, hash, at)
                .await
                .map(record_of)
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn set_token<'a>(
        &'a self,
        id: i64,
        hash: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.store
                .set_token(id, hash)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn revoke(&self, id: i64, at: Timestamp) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.store
                .revoke(id, at)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn rename<'a>(
        &'a self,
        id: i64,
        name: &'a str,
        label: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.store
                .rename(id, name, label)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn about(
        &self,
        id: i64,
        about: ChromeProfileAbout,
    ) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.store
                .about(
                    id,
                    ChromeAbout {
                        version: about.version,
                        email: about.email,
                        os: about.os,
                        agent: about.agent,
                        ext: about.ext,
                    },
                )
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn set_machine<'a>(
        &'a self,
        id: i64,
        machine: &'a str,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.store
                .set_machine(id, machine)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn seen(&self, id: i64, at: Timestamp) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.store
                .seen(id, at)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn task_browser(&self, task: i64) -> BoxFuture<'_, Result<Option<i64>, HandsStorageError>> {
        let found = self
            .task_browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&task)
            .copied();
        Box::pin(async move { Ok(found) })
    }

    fn set_task_browser(
        &self,
        task: i64,
        device: i64,
        _at: Timestamp,
    ) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        self.task_browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(task, device);
        Box::pin(async { Ok(()) })
    }

    fn clear_task_browser(&self, task: i64) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        self.task_browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&task);
        Box::pin(async { Ok(()) })
    }

    fn tasks_of(&self, device: i64) -> BoxFuture<'_, Result<Vec<i64>, HandsStorageError>> {
        let tasks: Vec<i64> = self
            .task_browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|(&task, &dev)| (dev == device).then_some(task))
            .collect();
        Box::pin(async move { Ok(tasks) })
    }

    fn move_tasks(&self, from: i64, to: i64) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        let mut map = self
            .task_browsers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for dev in map.values_mut() {
            if *dev == from {
                *dev = to;
            }
        }
        Box::pin(async { Ok(()) })
    }
}

/// Kernel adapter exposing `RunnerService`'s `/chrome/profiles` endpoint to
/// `opensecond-plugin-hands`.
#[derive(Clone, Debug)]
pub struct KernelRemoteChromeDiscovery(RunnerService);

impl KernelRemoteChromeDiscovery {
    /// Wraps `runners`.
    #[must_use]
    pub fn new(runners: RunnerService) -> Self {
        Self(runners)
    }
}

impl RemoteChromeDiscoveryPort for KernelRemoteChromeDiscovery {
    fn discover_remote(&self) -> BoxFuture<'_, Vec<(DiscoveredBrowserProfile, String)>> {
        Box::pin(async move {
            let mut out = Vec::new();
            for machine in self.0.machines() {
                match self
                    .0
                    .runner_call(&machine, Verb::Get, "/chrome/profiles", None)
                    .await
                {
                    Ok(payload) => {
                        if let Some(items) = payload.get("profiles").cloned()
                            && let Ok(parsed) =
                                serde_json::from_value::<Vec<DiscoveredBrowserProfile>>(items)
                        {
                            for profile in parsed {
                                out.push((profile, machine.clone()));
                            }
                        }
                    }
                    Err(error) => {
                        tracing::debug!(%error, %machine, "chrome discovery: runner /chrome/profiles unavailable");
                    }
                }
            }
            out
        })
    }
}

/// Parameters for constructing a kernel-backed [`ChromeService`].
#[derive(Clone, Debug)]
pub struct KernelChromeParams {
    /// Database store for paired Chrome profiles.
    pub store: ChromeStore,
    /// Shared surface kit.
    pub kit: Kit,
    /// Randomness source for pairing codes and tokens.
    pub random: Arc<dyn RandomSource>,
    /// Public base URL without trailing slash.
    pub base_url: String,
    /// Optional extension zip path.
    pub extension_zip: Option<PathBuf>,
    /// Mac helper handle.
    pub mac: Arc<dyn MacHelper>,
    /// Local Chrome profile discoverer.
    pub discoverer: Arc<dyn ChromeProfileDiscoverer>,
}

/// Builds a kernel-backed [`ChromeService`].
#[must_use]
pub fn build_chrome_service(params: KernelChromeParams) -> ChromeService {
    ChromeService::new(ChromeParts {
        store: Arc::new(KernelChromeStore::new(params.store)),
        kit: params.kit,
        random: params.random,
        base_url: params.base_url,
        extension_zip: params.extension_zip,
        mac: params.mac,
        discoverer: params.discoverer,
    })
}
