//! Core [`OpenSecondPlugin`] lifecycle trait implemented by built-in and adapted plugins.

use std::fmt;

use futures_util::future::BoxFuture;

use crate::context::PluginContext;
use crate::error::PluginError;
use crate::hooks::HookRegistrar;
use crate::manifest::{PluginHealth, PluginManifest, PluginMigration};
use crate::router::PluginRouter;
use crate::tools::PluginToolRegistrar;

/// Microkernel plugin contract implemented by built-in domain plugins and future external
/// adapters.
pub trait OpenSecondPlugin: Send + Sync + fmt::Debug + 'static {
    /// Static plugin manifest read before migrations or initialization.
    fn manifest(&self) -> &PluginManifest;

    /// Ordered SQL migrations targeting only `plugin_<id>_*` tables.
    fn migrations(&self) -> Vec<PluginMigration> {
        Vec::new()
    }

    /// Initializes the plugin after migrations have run and capability-filtered handles are
    /// ready.
    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Contributes MCP tools into `registry`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when registration is refused or collides.
    fn register_tools(&self, _registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        Ok(())
    }

    /// Mounts HTTP routes under `/api/plugins/<id>/*` (or [`Self::route_prefix`] when given).
    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router
    }

    /// Optional custom top-level API mount prefix (for example `"/api/onboarding"`).
    ///
    /// When `None` (the default), routes mount under `/api/plugins/<id>/*`.
    fn route_prefix(&self) -> Option<&'static str> {
        None
    }

    /// Subscribes to lifecycle hooks via `hooks`.
    ///
    /// # Errors
    ///
    /// [`PluginError`] when undeclared hooks or capabilities are used.
    fn register_hooks(&self, _hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        Ok(())
    }

    /// Reports current plugin health for `GET /api/plugins`.
    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async { PluginHealth::healthy() })
    }

    /// Releases resources gracefully during server `SIGTERM` drain.
    fn shutdown(&self) -> BoxFuture<'_, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    /// Optional typed self reference for kernel adapters delegating domain operations to a
    /// built-in plugin without coupling the plugin to server internals.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }
}
