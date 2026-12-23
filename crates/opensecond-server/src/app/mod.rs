//! The app: its state (the services, wired once) and the router with its middleware.

mod accessors;
mod build;
mod deps;
mod kernels;
mod plugin_accessors;
mod plugins;
mod router;
mod wiring;

use std::sync::Arc;

pub use deps::{Dependencies, GuardDeps};
pub(crate) use kernels::Inner;
pub use router::router;

/// Everything a handler can reach: the services, wired once at start-up. Cheap to clone.
#[derive(Clone, Debug)]
pub struct AppState {
    pub(super) inner: Arc<Inner>,
}

impl AppState {
    pub(crate) fn from_inner(inner: Arc<Inner>) -> Self {
        Self { inner }
    }
}
