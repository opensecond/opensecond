//! Kernel adapter bridging `opensecond-plugin-voice` to `opensecond-db` stores,
//! custom assistant naming, and `TalkService`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_api::voice::LastCall;
use opensecond_core::event::NewEvent;
use opensecond_core::message::{Author, HistoryQuery};
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_db::{EventStore, MessageStore, SettingKey, SettingStore};
pub use opensecond_plugin_voice::{
    KEY_FILE, NoVoice, OpenAiConfig, OpenAiVoice, RealtimeVoice, SpeechToText, VoiceAskOutcome,
    VoiceConfig, VoiceError, VoiceFailure, VoiceKey, VoiceService, VoiceStorage, VoiceStorageError,
    VoiceTalkBridge, VoiceTalkError,
};

use crate::services::talk::TalkService;

/// The phone's report of the last call.
const LAST_CALL: SettingKey<LastCall> = SettingKey::new("lastCall");

/// What the kernel voice service adapter is built from.
#[derive(Debug)]
pub struct VoiceParts {
    /// Dictation's speech to text.
    pub speech: Arc<dyn SpeechToText>,
    /// The calls' realtime voice.
    pub realtime: Arc<dyn RealtimeVoice>,
    /// Where its answer is read.
    pub messages: MessageStore,
    /// Where a call's end goes.
    pub events: EventStore,
    /// The settings (the last call's report and custom assistant name).
    pub settings: SettingStore,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// The server's time zone, for the call's local time.
    pub zone: TimeZone,
    /// The labels of the person's lines.
    pub config: VoiceConfig,
}

/// Builds a [`VoiceService`] backed by the kernel SQLite/settings storage adapter.
#[must_use]
pub fn build_voice_service(parts: VoiceParts) -> VoiceService {
    let VoiceParts {
        speech,
        realtime,
        messages,
        events,
        settings,
        clock,
        zone,
        config,
    } = parts;
    VoiceService::new(opensecond_plugin_voice::VoiceParts {
        speech,
        realtime,
        storage: Arc::new(KernelVoiceStorage {
            messages,
            events,
            settings,
        }),
        clock,
        zone,
        config,
    })
}

/// Kernel persistence adapter implementing [`VoiceStorage`] over `opensecond-db`.
#[derive(Clone, Debug)]
struct KernelVoiceStorage {
    messages: MessageStore,
    events: EventStore,
    settings: SettingStore,
}

impl VoiceStorage for KernelVoiceStorage {
    fn get_last_call(&self) -> BoxFuture<'_, Result<Option<LastCall>, VoiceStorageError>> {
        Box::pin(async move {
            self.settings
                .get(&LAST_CALL)
                .await
                .map_err(|err| VoiceStorageError(err.to_string()))
        })
    }

    fn set_last_call(&self, call: &LastCall) -> BoxFuture<'_, Result<(), VoiceStorageError>> {
        let call = call.clone();
        Box::pin(async move {
            self.settings
                .set(&LAST_CALL, &call)
                .await
                .map_err(|err| VoiceStorageError(err.to_string()))
        })
    }

    fn assistant_name(&self) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>> {
        Box::pin(async move {
            crate::services::ember_name::custom_name(&self.settings)
                .await
                .map_err(|err| VoiceStorageError(err.to_string()))
        })
    }

    fn add_voice_event(
        &self,
        room: RoomId,
        text: String,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), VoiceStorageError>> {
        Box::pin(async move {
            self.events
                .add(NewEvent::new(room, "voice", text), at)
                .await
                .map(|_| ())
                .map_err(|err| VoiceStorageError(err.to_string()))
        })
    }

    fn assistant_reply_after(
        &self,
        room: RoomId,
        after: MessageId,
    ) -> BoxFuture<'_, Result<Option<String>, VoiceStorageError>> {
        Box::pin(async move {
            let messages = self
                .messages
                .page(
                    room,
                    HistoryQuery {
                        before: None,
                        after: Some(after),
                    },
                )
                .await
                .map_err(|err| VoiceStorageError(err.to_string()))?;
            Ok(messages
                .into_iter()
                .find(|message| message.author == Author::Assistant && !message.text.is_empty())
                .map(|message| message.text))
        })
    }
}

/// Kernel bridge forwarding voice asks into [`TalkService`].
#[derive(Clone, Debug)]
pub(crate) struct KernelVoiceTalkBridge {
    talk: TalkService,
}

impl KernelVoiceTalkBridge {
    pub(crate) fn new(talk: TalkService) -> Self {
        Self { talk }
    }
}

impl VoiceTalkBridge for KernelVoiceTalkBridge {
    fn say_voice(
        &self,
        room: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<VoiceAskOutcome, VoiceTalkError>> {
        Box::pin(async move {
            let said = self
                .talk
                .talk(room, text, None)
                .await
                .map_err(|err| VoiceTalkError(err.to_string()))?;
            Ok(match said.message() {
                Some(message) => VoiceAskOutcome::Message {
                    id: message.id,
                    draining: self.talk.is_draining(),
                },
                None => VoiceAskOutcome::Queued,
            })
        })
    }
}
