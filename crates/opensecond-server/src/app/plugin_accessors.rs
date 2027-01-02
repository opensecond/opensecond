//! Optional plugin-backed service accessors and shutdown token on [`super::AppState`].

use tokio_util::sync::CancellationToken;

use super::AppState;
use crate::services::connections::ConnectionService;
use crate::services::recall::RecallService;

impl AppState {
    /// Connections and Spaces (ADR 0046): the composite view, the Space bindings and the gate
    /// every connection-bound tool call goes through.
    #[must_use]
    pub fn connections(&self) -> Option<&ConnectionService> {
        self.inner.plugins.service::<ConnectionService>()
    }

    /// Recall: the search over everything said, when the Memory plugin is registered.
    #[must_use]
    pub fn recall(&self) -> Option<&RecallService> {
        self.inner.plugins.service::<RecallService>()
    }

    /// Cancelled when the server starts shutting down, so long-lived responses (live streams)
    /// can end instead of holding the shutdown up.
    #[must_use]
    pub fn stopping(&self) -> &CancellationToken {
        &self.inner.core.stopping
    }
}
