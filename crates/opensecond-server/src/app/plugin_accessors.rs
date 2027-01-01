//! Optional plugin-backed service accessors and shutdown token on [`super::AppState`].

use tokio_util::sync::CancellationToken;

use super::AppState;
use crate::services::connections::ConnectionService;
use crate::services::facts::FactService;
use crate::services::learning::LearningService;
use crate::services::meeting_prep::MeetingPrep;
use crate::services::nightly::NightlyService;
use crate::services::recall::RecallService;
use crate::services::theme::ThemeService;

impl AppState {
    /// Connections and Spaces (ADR 0046): the composite view, the Space bindings and the gate
    /// every connection-bound tool call goes through.
    #[must_use]
    pub fn connections(&self) -> Option<&ConnectionService> {
        self.inner.plugins.service::<ConnectionService>()
    }

    /// The facts: the context folder, when the Memory plugin is registered.
    #[must_use]
    pub fn facts(&self) -> Option<&FactService> {
        self.inner.plugins.service::<FactService>()
    }

    /// The corrections, standing rules, trial rules and the chat log, when the Memory plugin is
    /// registered.
    #[must_use]
    pub fn learning(&self) -> Option<&LearningService> {
        self.inner.plugins.service::<LearningService>()
    }

    /// Recall: the search over everything said, when the Memory plugin is registered.
    #[must_use]
    pub fn recall(&self) -> Option<&RecallService> {
        self.inner.plugins.service::<RecallService>()
    }

    /// The nightly memory review, when the Briefings plugin is registered.
    #[must_use]
    pub fn nightly(&self) -> Option<&NightlyService> {
        self.inner.plugins.service::<NightlyService>()
    }

    /// The theme choice, when the Theme plugin is registered.
    #[must_use]
    pub fn theme(&self) -> Option<&ThemeService> {
        self.inner.plugins.service::<ThemeService>()
    }

    /// Meeting prep: a task to prepare the owner before each meeting, when the Briefings plugin
    /// is registered.
    #[must_use]
    pub fn meeting_prep(&self) -> Option<&MeetingPrep> {
        self.inner.plugins.service::<MeetingPrep>()
    }

    /// Cancelled when the server starts shutting down, so long-lived responses (live streams)
    /// can end instead of holding the shutdown up.
    #[must_use]
    pub fn stopping(&self) -> &CancellationToken {
        &self.inner.core.stopping
    }
}
