//! Optional plugin-backed service accessors and shutdown token on [`super::AppState`].

use tokio_util::sync::CancellationToken;

use super::AppState;
use crate::services::browser::BrowserService;
use crate::services::calendar::CalendarService;
use crate::services::calls::CallService;
use crate::services::chrome::ChromeService;
use crate::services::dark::DarkService;
use crate::services::facts::FactService;
use crate::services::family::FamilyService;
use crate::services::hands::HandsService;
use crate::services::health_data::HealthDataService;
use crate::services::learning::LearningService;
use crate::services::live_call::LiveCallService;
use crate::services::mac::MacService;
use crate::services::messaging::Messaging;
use crate::services::notes::NoteService;
use crate::services::routines::RoutineService;
use crate::services::theme::ThemeService;
use crate::services::voice::VoiceService;

impl AppState {
    /// Connections and Spaces (ADR 0046): the composite view, the Space bindings and the gate
    /// every connection-bound tool call goes through.
    #[must_use]
    pub fn connections(&self) -> Option<&crate::services::connections::ConnectionService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_connections::ConnectionsPlugin>(
                opensecond_plugin_connections::CONNECTIONS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_connections::ConnectionsPlugin::service)
    }

    /// The facts: the context folder, when the Memory plugin is registered.
    #[must_use]
    pub fn facts(&self) -> Option<&FactService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
                opensecond_plugin_memory::MEMORY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_memory::MemoryPlugin::facts)
    }

    /// The quick notes and the diary, when the Notes plugin is registered.
    #[must_use]
    pub fn notes(&self) -> Option<&NoteService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_notes::NotesPlugin>(
                opensecond_plugin_notes::NOTES_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_notes::NotesPlugin::service)
    }

    /// The corrections, standing rules, trial rules and the chat log, when the Memory plugin is
    /// registered.
    #[must_use]
    pub fn learning(&self) -> Option<&LearningService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
                opensecond_plugin_memory::MEMORY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_memory::MemoryPlugin::learning)
    }

    /// Recall: the search over everything said, when the Memory plugin is registered.
    #[must_use]
    pub fn recall(&self) -> Option<&opensecond_plugin_memory::RecallService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_memory::MemoryPlugin>(
                opensecond_plugin_memory::MEMORY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_memory::MemoryPlugin::recall)
    }

    /// The nightly memory review, when the Briefings plugin is registered.
    #[must_use]
    pub fn nightly(&self) -> Option<&crate::services::nightly::NightlyService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_briefings::BriefingsPlugin>(
                opensecond_plugin_briefings::BRIEFINGS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_briefings::BriefingsPlugin::nightly)
    }

    /// The theme choice, when the Theme plugin is registered.
    #[must_use]
    pub fn theme(&self) -> Option<&ThemeService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_theme::ThemePlugin>(
                opensecond_plugin_theme::THEME_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_theme::ThemePlugin::service)
    }

    /// The owner's Mac, through its helper, when the Hands plugin is registered.
    #[must_use]
    pub fn mac(&self) -> Option<&MacService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::mac)
    }

    /// Live-screen session, single-use token, and `Selkies` signaling service, when enabled.
    #[must_use]
    pub fn live_screen(&self) -> Option<&crate::services::live_screen::LiveScreenService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_screen::ScreenPlugin>(
                opensecond_plugin_screen::SCREEN_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_screen::ScreenPlugin::service)
    }

    /// The routines and quiet hours, when the Routines plugin is registered.
    #[must_use]
    pub fn routines(&self) -> Option<&RoutineService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_routines::RoutinesPlugin>(
                opensecond_plugin_routines::ROUTINES_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_routines::RoutinesPlugin::service)
    }

    /// Meeting prep: a task to prepare the owner before each meeting, when the Briefings plugin
    /// is registered.
    #[must_use]
    pub fn meeting_prep(&self) -> Option<&crate::services::meeting_prep::MeetingPrep> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_briefings::BriefingsPlugin>(
                opensecond_plugin_briefings::BRIEFINGS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_briefings::BriefingsPlugin::meeting_prep)
    }

    /// The owner's calendar and reminders, when the Calendar plugin is registered.
    #[must_use]
    pub fn calendar(&self) -> Option<&CalendarService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_calendar::CalendarPlugin>(
                opensecond_plugin_calendar::CALENDAR_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_calendar::CalendarPlugin::service)
    }

    /// Recorded and shared calls, and their transcripts, when the Calls plugin is registered.
    #[must_use]
    pub fn calls(&self) -> Option<&CallService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_calls::CallsPlugin>(
                opensecond_plugin_calls::CALLS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_calls::CallsPlugin::calls)
    }

    /// Calls being recorded: their live transcript and copilot, when the Calls plugin is
    /// registered.
    #[must_use]
    pub fn live_calls(&self) -> Option<&LiveCallService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_calls::CallsPlugin>(
                opensecond_plugin_calls::CALLS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_calls::CallsPlugin::live_calls)
    }

    /// Voice calls and dictation, when the Voice plugin is registered.
    #[must_use]
    pub fn voice(&self) -> Option<&VoiceService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_voice::VoicePlugin>(
                opensecond_plugin_voice::VOICE_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_voice::VoicePlugin::service)
    }

    /// The owner's health and screen time, when the Health plugin is registered.
    #[must_use]
    pub fn health_data(&self) -> Option<&HealthDataService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_health::HealthPlugin>(
                opensecond_plugin_health::HEALTH_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_health::HealthPlugin::data_service)
    }

    /// The owner's messages from outside the app, and the assistant's own WhatsApp number, when
    /// the Messaging plugin is registered.
    #[must_use]
    pub fn messaging(&self) -> Option<&Messaging> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_messaging::MessagingPlugin>(
                opensecond_plugin_messaging::MESSAGING_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_messaging::MessagingPlugin::service)
    }

    /// The browser the assistant drives, when the Hands plugin is registered.
    #[must_use]
    pub fn browser(&self) -> Option<&BrowserService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::browser)
    }

    /// The assistant's Mac tools, through the Mac helper, when the Hands plugin is registered.
    #[must_use]
    pub fn hands(&self) -> Option<&HandsService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::hands)
    }

    /// The owner's Chrome profiles with the browser extension, when the Hands plugin is
    /// registered.
    #[must_use]
    pub fn chrome(&self) -> Option<&ChromeService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_hands::HandsPlugin>(
                opensecond_plugin_hands::HANDS_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_hands::HandsPlugin::chrome)
    }

    /// Family members' rooms, theme and phones, when the Family plugin is registered.
    #[must_use]
    pub fn family(&self) -> Option<&FamilyService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_family::FamilyPlugin>(
                opensecond_plugin_family::FAMILY_PLUGIN_ID,
            )
            .and_then(opensecond_plugin_family::FamilyPlugin::service)
    }

    /// The off-the-record room, when the Dark plugin is registered.
    #[must_use]
    pub fn dark(&self) -> Option<&DarkService> {
        self.inner
            .plugins
            .plugin_as::<opensecond_plugin_dark::DarkPlugin>(opensecond_plugin_dark::DARK_PLUGIN_ID)
            .and_then(opensecond_plugin_dark::DarkPlugin::service)
    }

    /// Cancelled when the server starts shutting down, so long-lived responses (live streams)
    /// can end instead of holding the shutdown up.
    #[must_use]
    pub fn stopping(&self) -> &CancellationToken {
        &self.inner.core.stopping
    }
}
