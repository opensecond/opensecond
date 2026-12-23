//! Kernel boundary traits for `opensecond-plugin-screen`.

use std::fmt;

use futures_util::future::BoxFuture;
use opensecond_core::live_screen::DisplayEndpointConfig;

/// Host bridge connecting live-screen sessions to managed cloud VM display endpoints and
/// active viewer wake/sleep guards without depending on a sibling plugin crate.
pub trait ScreenVmBridge: fmt::Debug + Send + Sync {
    /// Looks up the display endpoint configured for `vm_id`, if it is a managed cloud VM.
    fn display_endpoint_for<'a>(
        &'a self,
        vm_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<DisplayEndpointConfig>, String>>;

    /// Reports a change in attached viewer count (`before` -> `after`) for `vm_id`.
    fn sync_viewer_delta<'a>(
        &'a self,
        vm_id: &'a str,
        before: usize,
        after: usize,
    ) -> BoxFuture<'a, Result<(), String>>;
}

/// No-op [`ScreenVmBridge`] for standalone plugin tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoScreenVmBridge;

impl ScreenVmBridge for NoScreenVmBridge {
    fn display_endpoint_for<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<DisplayEndpointConfig>, String>> {
        Box::pin(async { Ok(None) })
    }

    fn sync_viewer_delta<'a>(
        &'a self,
        _: &'a str,
        _: usize,
        _: usize,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

/// Signals the kernel's `/api/state` versioner whenever live-screen session state changes.
pub trait StateChangeNotifier: fmt::Debug + Send + Sync {
    /// Marks global state as modified.
    fn notify_changed(&self);
}

/// No-op [`StateChangeNotifier`] for standalone plugin tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoStateChangeNotifier;

impl StateChangeNotifier for NoStateChangeNotifier {
    fn notify_changed(&self) {}
}
