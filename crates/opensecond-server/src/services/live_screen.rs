//! Thin kernel adapter bridging `opensecond-plugin-screen` to `CloudVmService` and
//! `StateVersioner`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::live_screen::DisplayEndpointConfig;
use opensecond_core::{Clock as CoreClock, RandomSource};
pub use opensecond_plugin_screen::{LiveScreenError, LiveScreenService};
use opensecond_plugin_screen::{ScreenVmBridge, StateChangeNotifier};

use crate::services::cloud_vm::CloudVmService;
use crate::services::state_version::StateVersioner;

/// Builds a kernel-backed [`LiveScreenService`] bridged to `cloud_vm`.
#[must_use]
pub fn build_live_screen_service(
    cloud_vm: CloudVmService,
    clock: Arc<dyn CoreClock>,
    random: Arc<dyn RandomSource>,
) -> LiveScreenService {
    LiveScreenService::new(Arc::new(KernelScreenVmBridge(cloud_vm)), clock, random)
}

/// Wraps a [`StateVersioner`] as a [`StateChangeNotifier`] for [`LiveScreenService`].
#[must_use]
pub fn live_screen_state_notifier(versioner: StateVersioner) -> Arc<dyn StateChangeNotifier> {
    Arc::new(KernelScreenStateNotifier(versioner))
}

#[derive(Clone, Debug)]
struct KernelScreenVmBridge(CloudVmService);

impl ScreenVmBridge for KernelScreenVmBridge {
    fn display_endpoint_for<'a>(
        &'a self,
        vm_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<DisplayEndpointConfig>, String>> {
        Box::pin(async move {
            self.0
                .display_endpoint_for(vm_id)
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn sync_viewer_delta<'a>(
        &'a self,
        vm_id: &'a str,
        before: usize,
        after: usize,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.0
                .sync_viewer_delta(vm_id, before, after)
                .await
                .map_err(|err| err.to_string())
        })
    }
}

#[derive(Clone, Debug)]
struct KernelScreenStateNotifier(StateVersioner);

impl StateChangeNotifier for KernelScreenStateNotifier {
    fn notify_changed(&self) {
        self.0.bump_global();
    }
}
