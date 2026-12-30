//! Per-room notification preferences (`GET`/`PATCH /api/rooms/{id}/notifications`), live SSE
//! sync events, and domain-to-API conversions.

use std::sync::Arc;

use opensecond_api as api;
use opensecond_api::patch::Patch;
use opensecond_api::room_notifications::{
    NotificationMode as ApiNotificationMode, NotificationPreview as ApiNotificationPreview,
    NotificationPriority as ApiNotificationPriority, NotificationSound as ApiNotificationSound,
    RoomNotificationIcon as ApiRoomNotificationIcon, RoomNotificationPage, RoomNotificationPatch,
    RoomNotificationPrefs as ApiRoomNotificationPrefs, RoomNotificationsEvent,
};
use opensecond_core::room_notifications::{
    NotificationMode, NotificationPrefsError, NotificationPreview, NotificationPriority,
    NotificationSound, RoomNotificationIcon, RoomNotificationPrefs, clean_custom_title, clean_icon,
    validate_muted_until,
};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, RoomNotificationStore, RoomStore};
use tokio::sync::broadcast;

use opensecond_server_foundation::convert::{room_to_api, timestamp_to_api};
use opensecond_server_foundation::state_version::StateVersioner;

/// Capacity of the broadcast channel for room notification updates.
const EVENTS_CAPACITY: usize = 64;

/// Broadcast hub for `room_notifications` SSE events.
#[derive(Clone, Debug)]
pub struct RoomNotificationEvents {
    sender: broadcast::Sender<RoomNotificationsEvent>,
    versioner: Arc<std::sync::OnceLock<StateVersioner>>,
}

impl Default for RoomNotificationEvents {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(EVENTS_CAPACITY);
        Self {
            sender,
            versioner: Arc::default(),
        }
    }
}

impl RoomNotificationEvents {
    /// Attaches the [`StateVersioner`] bumped on
    /// room notification preference changes.
    pub fn use_versioner(&self, versioner: StateVersioner) {
        drop(self.versioner.set(versioner));
    }

    /// Emits a room notification update to all connected SSE subscribers.
    pub fn send(&self, event: RoomNotificationsEvent) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_room_and_global(RoomId::new(event.room.get()));
        }
        drop(self.sender.send(event));
    }

    /// Subscribes to subsequent room notification preference changes.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<RoomNotificationsEvent> {
        self.sender.subscribe()
    }
}

/// Why reading or updating a room's notification preferences failed.
#[derive(Debug, thiserror::Error)]
pub enum RoomNotificationError {
    /// The requested room does not exist.
    #[error("no such room")]
    NotFound,
    /// One or more fields failed validation.
    #[error("{0}")]
    Invalid(#[from] NotificationPrefsError),
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Manages per-room notification preferences and broadcasts live sync updates.
#[derive(Clone, Debug)]
pub struct RoomNotificationService {
    store: RoomNotificationStore,
    rooms: RoomStore,
    clock: Arc<dyn Clock>,
    events: RoomNotificationEvents,
}

impl RoomNotificationService {
    /// Creates a new [`RoomNotificationService`].
    #[must_use]
    pub fn new(store: RoomNotificationStore, rooms: RoomStore, clock: Arc<dyn Clock>) -> Self {
        Self {
            store,
            rooms,
            clock,
            events: RoomNotificationEvents::default(),
        }
    }

    /// Underlying room notification store.
    #[must_use]
    pub fn store(&self) -> &RoomNotificationStore {
        &self.store
    }

    /// Broadcast channel for live SSE `room_notifications` events.
    #[must_use]
    pub fn events(&self) -> &RoomNotificationEvents {
        &self.events
    }

    /// Reads `room`'s notification preferences (`GET /api/rooms/{id}/notifications`).
    ///
    /// # Errors
    ///
    /// [`RoomNotificationError::NotFound`] when `room` does not exist;
    /// [`RoomNotificationError::Database`] on storage failures.
    pub async fn get(&self, room: RoomId) -> Result<RoomNotificationPage, RoomNotificationError> {
        self.ensure_room_exists(room).await?;
        let now = self.clock.now();
        let (prefs, updated_at) = match self.store.get(room).await? {
            Some(stored) => (stored.prefs, Some(timestamp_to_api(stored.updated_at))),
            None => (RoomNotificationPrefs::default(), None),
        };
        let effective_mode = mode_to_api(prefs.effective_mode_at(now));
        Ok(RoomNotificationPage {
            room: room_to_api(room),
            notifications: prefs_to_api(&prefs),
            effective_mode,
            updated_at,
        })
    }

    /// Applies a partial update to `room`'s notification preferences
    /// (`PATCH /api/rooms/{id}/notifications`), persists it, and emits an SSE sync event.
    ///
    /// # Errors
    ///
    /// [`RoomNotificationError::NotFound`] when `room` does not exist,
    /// [`RoomNotificationError::Invalid`] when validation fails, or
    /// [`RoomNotificationError::Database`] on storage failures.
    pub async fn patch(
        &self,
        room: RoomId,
        patch: RoomNotificationPatch,
    ) -> Result<RoomNotificationPage, RoomNotificationError> {
        self.ensure_room_exists(room).await?;
        let now = self.clock.now();
        let mut prefs = self.store.get_or_default(room).await?;

        if let Some(mode) = patch.mode {
            let parsed = NotificationMode::parse(mode.as_str())?;
            if matches!(parsed, NotificationMode::All | NotificationMode::Important)
                && matches!(patch.muted_until, Patch::Keep)
            {
                prefs.muted_until = None;
            }
            prefs.mode = parsed;
        }

        match patch.muted_until {
            Patch::Keep => {}
            Patch::Clear => prefs.muted_until = None,
            Patch::Set(ts) => prefs.muted_until = Some(validate_muted_until(ts)?),
        }

        if let Some(priority) = patch.priority {
            prefs.priority = NotificationPriority::parse(priority.as_str())?;
        }
        if let Some(sound) = patch.sound {
            prefs.sound = NotificationSound::parse(sound.as_str())?;
        }
        if let Some(preview) = patch.preview {
            prefs.preview = NotificationPreview::parse(preview.as_str())?;
        }

        match patch.custom_title {
            Patch::Keep => {}
            Patch::Clear => prefs.custom_title = None,
            Patch::Set(title) => prefs.custom_title = clean_custom_title(&title)?,
        }

        match patch.icon {
            Patch::Keep => {}
            Patch::Clear => prefs.icon = None,
            Patch::Set(icon) => prefs.icon = Some(clean_icon(icon_from_api(icon))?),
        }

        prefs.validate()?;

        let stored = self.store.upsert(room, &prefs, now).await?;
        let effective_mode = mode_to_api(stored.prefs.effective_mode_at(now));
        let api_prefs = prefs_to_api(&stored.prefs);
        let updated_at = timestamp_to_api(stored.updated_at);
        self.events.send(RoomNotificationsEvent {
            room: room_to_api(room),
            notifications: api_prefs.clone(),
            effective_mode: effective_mode.clone(),
            updated_at: updated_at.clone(),
        });
        Ok(RoomNotificationPage {
            room: room_to_api(room),
            notifications: api_prefs,
            effective_mode,
            updated_at: Some(updated_at),
        })
    }

    async fn ensure_room_exists(&self, room: RoomId) -> Result<(), RoomNotificationError> {
        if self.rooms.get(room).await?.is_some() {
            Ok(())
        } else {
            Err(RoomNotificationError::NotFound)
        }
    }
}

/// Converts domain notification preferences into the API contract type.
#[must_use]
pub fn prefs_to_api(prefs: &RoomNotificationPrefs) -> ApiRoomNotificationPrefs {
    ApiRoomNotificationPrefs {
        mode: mode_to_api(prefs.mode),
        muted_until: prefs.muted_until,
        priority: priority_to_api(prefs.priority),
        sound: sound_to_api(prefs.sound),
        preview: preview_to_api(prefs.preview),
        custom_title: prefs.custom_title.clone(),
        icon: prefs.icon.as_ref().map(icon_to_api),
    }
}

/// Converts a domain [`NotificationMode`] into the API contract type.
#[must_use]
pub fn mode_to_api(mode: NotificationMode) -> ApiNotificationMode {
    api::room_notifications::NotificationMode::from(mode.as_str())
}

/// Converts an API [`ApiNotificationMode`] into the domain [`NotificationMode`].
#[must_use]
pub fn mode_from_api(mode: &ApiNotificationMode) -> NotificationMode {
    match mode {
        ApiNotificationMode::Important => NotificationMode::Important,
        ApiNotificationMode::Muted => NotificationMode::Muted,
        ApiNotificationMode::All | _ => NotificationMode::All,
    }
}

fn priority_to_api(priority: NotificationPriority) -> ApiNotificationPriority {
    api::room_notifications::NotificationPriority::from(priority.as_str())
}

fn sound_to_api(sound: NotificationSound) -> ApiNotificationSound {
    api::room_notifications::NotificationSound::from(sound.as_str())
}

fn preview_to_api(preview: NotificationPreview) -> ApiNotificationPreview {
    api::room_notifications::NotificationPreview::from(preview.as_str())
}

fn icon_to_api(icon: &RoomNotificationIcon) -> ApiRoomNotificationIcon {
    match icon {
        RoomNotificationIcon::Badge { glyph, color } => ApiRoomNotificationIcon::Badge {
            glyph: glyph.clone(),
            color: color.clone(),
        },
        RoomNotificationIcon::Image { path } => {
            ApiRoomNotificationIcon::Image { path: path.clone() }
        }
        RoomNotificationIcon::Geometry { shape, color } => ApiRoomNotificationIcon::Geometry {
            shape: shape.clone(),
            color: color.clone(),
        },
    }
}

fn icon_from_api(icon: ApiRoomNotificationIcon) -> RoomNotificationIcon {
    match icon {
        ApiRoomNotificationIcon::Badge { glyph, color } => {
            RoomNotificationIcon::Badge { glyph, color }
        }
        ApiRoomNotificationIcon::Image { path } => RoomNotificationIcon::Image { path },
        ApiRoomNotificationIcon::Geometry { shape, color } => {
            RoomNotificationIcon::Geometry { shape, color }
        }
    }
}
