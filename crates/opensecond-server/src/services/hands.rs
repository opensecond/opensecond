//! Kernel adapter bridging `opensecond-plugin-hands`'s Mac hands service and `browser_gate`
//! control to `SettingStore` and `Guard`.

use std::path::Path;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::task::TaskId;
use opensecond_db::SettingStore;
use opensecond_plugin_hands::browser::surface::Kit;
pub use opensecond_plugin_hands::hands::*;
use opensecond_plugin_hands::host::BrowserGateControl;
use opensecond_plugin_hands::mac::MacHelper;
pub use opensecond_plugin_hands::mac::MacService;

use crate::services::browser::KernelHandsSettings;
use crate::services::guard::Guard;

/// Builds a kernel-backed [`HandsService`].
#[must_use]
pub fn build_hands_service(
    helper: Arc<dyn MacHelper>,
    kit: Kit,
    settings: SettingStore,
    data_dir: &Path,
) -> HandsService {
    HandsService::new(
        helper,
        kit,
        Arc::new(KernelHandsSettings::new(settings)),
        data_dir,
    )
}

/// Kernel adapter exposing `Guard::reraise` and `Guard::clear_gate` to `browser_gate`.
#[derive(Clone, Debug)]
pub struct KernelBrowserGateControl(Guard);

impl KernelBrowserGateControl {
    /// Wraps `guard`.
    #[must_use]
    pub fn new(guard: Guard) -> Self {
        Self(guard)
    }
}

impl BrowserGateControl for KernelBrowserGateControl {
    fn reraise(&self, task: i64) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            self.0
                .reraise(TaskId::new(task))
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn clear_gate(&self, task: i64) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move {
            self.0
                .clear_gate(TaskId::new(task))
                .await
                .map_err(|err| err.to_string())
        })
    }
}
