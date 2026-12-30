//! Kernel adapter bridging `opensecond-plugin-family` to `opensecond-db`, `ThemeService`,
//! `Presence`, `LiveHub`, and `TalkService`.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;

use axum::response::sse::Event;
use futures_util::Stream;
use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::ids::MessageId as ApiMessageId;
use opensecond_api::live::Live;
use opensecond_api::theme::{ThemeChoice, ThemePage};
use opensecond_core::message::Message;
use opensecond_core::push::{ApnsEnv, ApnsToken};
use opensecond_core::room::Room;
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_db::FamilyStore;
pub use opensecond_plugin_family::{
    FAMILY_ROOMS, FamilyDirectory, FamilyError, FamilyHostBridge, FamilyService, FamilyStorage,
    FamilyStorageError, FamilyTalkError, FamilyThemeError, FamilyThemePort, HttpFamilyDirectory,
    MemoryFamilyStorage, NOT_AVAILABLE, NoFamily, NoFamilyHost, NoFamilyTheme, NoReminders,
    Reminder, RoomReminders, family_member, is_key,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::convert::message_to_api;
use crate::services::live::LiveHub;
use crate::services::presence::Presence;
use crate::services::talk::{Said, TalkError, TalkService};
use crate::services::theme::{ThemeError, ThemeService, page as theme_page};

/// Builds a [`FamilyService`] backed by kernel `FamilyStore` and optional `ThemeService` adapters.
#[must_use]
pub fn build_family_service(
    store: FamilyStore,
    clock: Arc<dyn Clock>,
    directory: Arc<dyn FamilyDirectory>,
    reminders: Arc<dyn RoomReminders>,
    theme: Option<ThemeService>,
) -> FamilyService {
    let theme_port: Arc<dyn FamilyThemePort> = match theme {
        Some(theme) => Arc::new(KernelFamilyTheme { theme }),
        None => Arc::new(NoFamilyTheme),
    };
    FamilyService::new(
        Arc::new(KernelFamilyStorage { store }),
        clock,
        directory,
        reminders,
        theme_port,
    )
}

#[derive(Clone, Debug)]
struct KernelFamilyStorage {
    store: FamilyStore,
}

impl FamilyStorage for KernelFamilyStorage {
    fn rooms_of<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Room>, FamilyStorageError>> {
        Box::pin(async move {
            self.store
                .rooms_of(person)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }

    fn home_room<'a>(
        &'a self,
        person: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Room, FamilyStorageError>> {
        Box::pin(async move {
            self.store
                .home_room(person, now)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }

    fn conversation(
        &self,
        room: RoomId,
        before: Option<MessageId>,
        limit: u64,
    ) -> BoxFuture<'_, Result<Vec<Message>, FamilyStorageError>> {
        Box::pin(async move {
            self.store
                .conversation(room, before, limit)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }

    fn person_of(&self, room: RoomId) -> BoxFuture<'_, Result<Option<String>, FamilyStorageError>> {
        Box::pin(async move {
            self.store
                .person_of(room)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }

    fn register_device<'a>(
        &'a self,
        token: &'a ApnsToken,
        env: ApnsEnv,
        person: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), FamilyStorageError>> {
        Box::pin(async move {
            self.store
                .register_device(token, env, person, now)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }

    fn devices_of<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, FamilyStorageError>> {
        Box::pin(async move {
            self.store
                .devices_of(person)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }
}

#[derive(Clone, Debug)]
struct KernelFamilyTheme {
    theme: ThemeService,
}

impl FamilyThemePort for KernelFamilyTheme {
    fn choice<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<ThemeChoice, FamilyThemeError>> {
        Box::pin(async move {
            self.theme
                .for_person(person)
                .choice()
                .await
                .map_err(|err| FamilyThemeError::Storage(err.to_string()))
        })
    }

    fn page<'a>(&'a self, person: &'a str) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>> {
        Box::pin(async move {
            self.theme
                .for_person(person)
                .page()
                .await
                .map_err(|err| FamilyThemeError::Storage(err.to_string()))
        })
    }

    fn change<'a>(
        &'a self,
        person: &'a str,
        change: &'a Value,
        preview: bool,
    ) -> BoxFuture<'a, Result<ThemePage, FamilyThemeError>> {
        Box::pin(async move {
            self.theme
                .for_person(person)
                .change(change, preview)
                .await
                .map(|choice| theme_page(&choice))
                .map_err(|err| match err {
                    ThemeError::Refused(refusal) => FamilyThemeError::Refused(refusal.to_string()),
                    ThemeError::Storage(other) => FamilyThemeError::Storage(other.to_string()),
                    _ => FamilyThemeError::Storage(err.to_string()),
                })
        })
    }
}

/// Kernel host bridge exposing presence, live SSE streams, room talk, and read receipts.
#[derive(Clone, Debug)]
pub(crate) struct KernelFamilyHost {
    presence: Presence,
    live: LiveHub,
    stopping: CancellationToken,
    talk: TalkService,
}

impl KernelFamilyHost {
    pub(crate) fn new(
        presence: Presence,
        live: LiveHub,
        stopping: CancellationToken,
        talk: TalkService,
    ) -> Self {
        Self {
            presence,
            live,
            stopping,
            talk,
        }
    }
}

impl FamilyHostBridge for KernelFamilyHost {
    fn presence_looking(&self, room: RoomId) {
        self.presence.looking(room);
    }

    fn live_now(&self, room: RoomId) -> Option<Live> {
        self.live.now(room)
    }

    fn live_stream(
        &self,
        room: RoomId,
    ) -> Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> {
        Box::pin(crate::routes::live::events(
            self.live.subscribe(room),
            self.stopping.clone(),
        ))
    }

    fn talk(
        &self,
        room: RoomId,
        text: String,
    ) -> BoxFuture<'_, Result<ApiMessageId, FamilyTalkError>> {
        Box::pin(async move {
            let said = self
                .talk
                .talk(room, text, None)
                .await
                .map_err(|err| match err {
                    TalkError::Busy => FamilyTalkError::TooManyWaiting(err.to_string()),
                    TalkError::ShuttingDown => FamilyTalkError::Draining(err.to_string()),
                    other => FamilyTalkError::Failed(other.to_string()),
                })?;
            Ok(match said {
                Said::Posted(message) | Said::Duplicate(message) => message_to_api(message.id),
                Said::Queued(queued) => ApiMessageId::new(queued.get()),
            })
        })
    }

    fn seen(&self, room: RoomId) -> BoxFuture<'_, Result<(), FamilyStorageError>> {
        Box::pin(async move {
            self.talk
                .seen(room)
                .await
                .map_err(|err| FamilyStorageError(err.to_string()))
        })
    }
}
