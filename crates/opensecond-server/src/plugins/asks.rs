//! The kernel's [`AskResolver`] for plugins holding `Capability::ResolveAsks`.
//!
//! Core owns no task tables; task-scoped asks live in the `tasks` microkernel plugin.

use futures_util::future::BoxFuture;
use opensecond_core::task::TaskId;
use opensecond_plugin_sdk::{AskResolver, PluginError, TaskClosed, WaitingAsk};

/// Core-only [`AskResolver`] returning empty results when Core holds no task tables.
#[derive(Clone, Copy, Debug, Default)]
pub struct KernelAskResolver;

impl KernelAskResolver {
    /// Creates a Core-only [`KernelAskResolver`].
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl AskResolver for KernelAskResolver {
    fn waiting_asks(&self) -> BoxFuture<'_, Result<Vec<WaitingAsk>, PluginError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn closed(&self, _id: TaskId) -> BoxFuture<'_, Result<Option<TaskClosed>, PluginError>> {
        Box::pin(async { Ok(None) })
    }

    fn withdraw_ask(&self, _id: TaskId, _note: String) -> BoxFuture<'_, Result<bool, PluginError>> {
        Box::pin(async { Ok(false) })
    }
}
