//! Optional plugin-backed service accessors and shutdown token on [`super::AppState`].

use tokio_util::sync::CancellationToken;

use super::AppState;
use crate::services::browser::BrowserService;
use crate::services::calendar::CalendarService;
use crate::services::calls::{CallService, LiveCallService};
use crate::services::chrome::ChromeService;
use crate::services::connections::ConnectionService;
use crate::services::facts::FactService;
use crate::services::family::FamilyService;
use crate::services::hands::MacService;
use crate::services::health_data::HealthDataService;
use crate::services::learning::LearningService;
use crate::services::live_screen::LiveScreenService;
use crate::services::meeting_prep::MeetingPrep;
use crate::services::messaging::Messaging;
use crate::services::nightly::NightlyService;
use crate::services::notes::NoteService;
use crate::services::recall::RecallService;
use crate::services::routines::RoutineService;
use crate::services::theme::ThemeService;
use crate::services::voice::VoiceService;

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

    /// The quick notes and the diary, when the Notes plugin is registered.
    #[must_use]
    pub fn notes(&self) -> Option<&NoteService> {
        self.inner.plugins.service::<NoteService>()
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

    /// The owner's Mac, through its helper, when the Hands plugin is registered.
    #[must_use]
    pub fn mac(&self) -> Option<&MacService> {
        self.inner.plugins.service::<MacService>()
    }

    /// Live-screen session, single-use token, and `Selkies` signaling service, when enabled.
    #[must_use]
    pub fn live_screen(&self) -> Option<&LiveScreenService> {
        self.inner.plugins.service::<LiveScreenService>()
    }

    /// The routines and quiet hours, when the Routines plugin is registered.
    #[must_use]
    pub fn routines(&self) -> Option<&RoutineService> {
        self.inner.plugins.service::<RoutineService>()
    }

    /// Meeting prep: a task to prepare the owner before each meeting, when the Briefings plugin
    /// is registered.
    #[must_use]
    pub fn meeting_prep(&self) -> Option<&MeetingPrep> {
        self.inner.plugins.service::<MeetingPrep>()
    }

    /// The owner's calendar and reminders, when the Calendar plugin is registered.
    #[must_use]
    pub fn calendar(&self) -> Option<&CalendarService> {
        self.inner.plugins.service::<CalendarService>()
    }

    /// Recorded and shared calls, and their transcripts, when the Calls plugin is registered.
    #[must_use]
    pub fn calls(&self) -> Option<&CallService> {
        self.inner.plugins.service::<CallService>()
    }

    /// Calls being recorded: their live transcript and copilot, when the Calls plugin is
    /// registered.
    #[must_use]
    pub fn live_calls(&self) -> Option<&LiveCallService> {
        self.inner.plugins.service::<LiveCallService>()
    }

    /// Voice calls and dictation, when the Voice plugin is registered.
    #[must_use]
    pub fn voice(&self) -> Option<&VoiceService> {
        self.inner.plugins.service::<VoiceService>()
    }

    /// The owner's health and screen time, when the Health plugin is registered.
    #[must_use]
    pub fn health_data(&self) -> Option<&HealthDataService> {
        self.inner.plugins.service::<HealthDataService>()
    }

    /// The owner's messages from outside the app, and the assistant's own WhatsApp number, when
    /// the Messaging plugin is registered.
    #[must_use]
    pub fn messaging(&self) -> Option<&Messaging> {
        self.inner.plugins.service::<Messaging>()
    }

    /// The browser the assistant drives, when the Hands plugin is registered.
    #[must_use]
    pub fn browser(&self) -> Option<&BrowserService> {
        self.inner.plugins.service::<BrowserService>()
    }

    /// The owner's Chrome profiles with the browser extension, when the Hands plugin is
    /// registered.
    #[must_use]
    pub fn chrome(&self) -> Option<&ChromeService> {
        self.inner.plugins.service::<ChromeService>()
    }

    /// Family members' rooms, theme and phones, when the Family plugin is registered.
    #[must_use]
    pub fn family(&self) -> Option<&FamilyService> {
        self.inner.plugins.service::<FamilyService>()
    }

    /// The Tasks plugin service facade, when the Tasks plugin is registered.
    #[must_use]
    pub fn tasks_plugin(&self) -> Option<&crate::services::tasks_plugin::TasksPluginService> {
        self.inner
            .plugins
            .service::<crate::services::tasks_plugin::TasksPluginService>()
    }

    /// Cancelled when the server starts shutting down, so long-lived responses (live streams)
    /// can end instead of holding the shutdown up.
    #[must_use]
    pub fn stopping(&self) -> &CancellationToken {
        &self.inner.core.stopping
    }
}
