//! Family members' rooms, reminders, devices, and isolated theme access.

use std::fmt;
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::theme::{ThemeChoice, ThemePage};
use opensecond_core::push::{ApnsEnv, ApnsToken, PushTokenError};
use opensecond_core::room::Room;
use opensecond_core::{Clock, RoomId};
use opensecond_plugin_sdk::KernelEventPublisher;
use serde_json::Value;

use crate::directory::FamilyDirectory;
use crate::host::{
    FamilyAuditStore, FamilyStorage, FamilyStorageError, FamilyThemeError, FamilyThemePort,
};

/// Whether family members' rooms are served. Off: a family member's tools would reach the
/// owner's whole installation (recall, facts, check-ins, the calendar, the owner's rooms) and
/// their sessions would run with the owner's settings, so family rooms are not enabled until
/// tools scoped to a family member's own room exist. While off, the `/family/...` routes, a
/// family room's tools and its pushes all refuse, and no family room is made.
pub const FAMILY_ROOMS: bool = false;

/// What is said while [`FAMILY_ROOMS`] is off.
pub const NOT_AVAILABLE: &str = "family rooms are not available yet";

/// A check-in a room asked for: when it is due, and what for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reminder {
    /// When it is due.
    pub due: Timestamp,
    /// What for.
    pub text: String,
}

/// The check-ins each room asked for: the assistant's wake-ups, wherever they are kept.
pub trait RoomReminders: fmt::Debug + Send + Sync {
    /// `room`'s check-ins, soonest first.
    fn of(&self, room: RoomId) -> BoxFuture<'_, Vec<Reminder>>;
}

/// No check-ins anywhere: until wake-ups are wired for a family room.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoReminders;

impl RoomReminders for NoReminders {
    fn of(&self, _room: RoomId) -> BoxFuture<'_, Vec<Reminder>> {
        Box::pin(async { Vec::new() })
    }
}

/// Why a family request was not done.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FamilyError {
    /// Family rooms are off ([`FAMILY_ROOMS`]).
    #[error("{NOT_AVAILABLE}")]
    NotAvailable,
    /// Not a device token.
    #[error(transparent)]
    Token(#[from] PushTokenError),
    /// The backing storage failed.
    #[error("storage error: {0}")]
    Storage(#[from] FamilyStorageError),
}

/// Family members' rooms, theme, reminders, and phones.
#[derive(Clone, Debug)]
pub struct FamilyService {
    store: Arc<dyn FamilyStorage>,
    clock: Arc<dyn Clock>,
    directory: Arc<dyn FamilyDirectory>,
    reminders: Arc<dyn RoomReminders>,
    theme: Arc<dyn FamilyThemePort>,
    telemetry: Arc<OnceLock<(FamilyAuditStore, Option<KernelEventPublisher>)>>,
}

impl FamilyService {
    /// Creates a family service backed by `store`, verifying keys through `directory`.
    #[must_use]
    pub fn new(
        store: Arc<dyn FamilyStorage>,
        clock: Arc<dyn Clock>,
        directory: Arc<dyn FamilyDirectory>,
        reminders: Arc<dyn RoomReminders>,
        theme: Arc<dyn FamilyThemePort>,
    ) -> Self {
        Self {
            store,
            clock,
            directory,
            reminders,
            theme,
            telemetry: Arc::new(OnceLock::new()),
        }
    }

    /// Attaches plugin-isolated audit storage and optional kernel event publisher.
    pub(crate) fn attach_telemetry(
        &self,
        store: FamilyAuditStore,
        events: Option<KernelEventPublisher>,
    ) {
        drop(self.telemetry.set((store, events)));
    }

    /// Returns the family member `key` belongs to, if any.
    pub async fn who_is(&self, key: &str) -> Option<String> {
        self.directory.who_is(key).await
    }

    /// Returns `person`'s rooms and the selected room (`asked` if theirs; else their Home room).
    ///
    /// # Errors
    ///
    /// [`FamilyError::NotAvailable`] while family rooms are off, [`FamilyError::Storage`].
    pub async fn rooms(
        &self,
        person: &str,
        asked: Option<RoomId>,
    ) -> Result<(Room, Vec<Room>), FamilyError> {
        if !FAMILY_ROOMS {
            return Err(FamilyError::NotAvailable);
        }
        let home = self.store.home_room(person, self.clock.now()).await?;
        let mine = self.store.rooms_of(person).await?;
        let room = asked
            .and_then(|id| mine.iter().find(|r| r.id == id).cloned())
            .unwrap_or(home);
        Ok((room, mine))
    }

    /// Exposes the underlying [`FamilyStorage`] for room ownership checks and conversation reads.
    #[must_use]
    pub fn store(&self) -> &Arc<dyn FamilyStorage> {
        &self.store
    }

    /// Returns `room`'s check-ins.
    pub async fn reminders(&self, room: RoomId) -> Vec<Reminder> {
        self.reminders.of(room).await
    }

    /// Returns `person`'s theme choice.
    ///
    /// # Errors
    ///
    /// [`FamilyThemeError`] when reading fails.
    pub async fn theme_choice(&self, person: &str) -> Result<ThemeChoice, FamilyThemeError> {
        self.theme.choice(person).await
    }

    /// Returns `person`'s theme page.
    ///
    /// # Errors
    ///
    /// [`FamilyThemeError`] when reading fails.
    pub async fn theme_page(&self, person: &str) -> Result<ThemePage, FamilyThemeError> {
        self.theme.page(person).await
    }

    /// Changes `person`'s theme (or previews it without saving).
    ///
    /// # Errors
    ///
    /// [`FamilyThemeError`] when validation or persistence fails.
    pub async fn theme_change(
        &self,
        person: &str,
        change: &Value,
        preview: bool,
    ) -> Result<ThemePage, FamilyThemeError> {
        self.theme.change(person, change, preview).await
    }

    /// Keeps `person`'s iPhone push address.
    ///
    /// # Errors
    ///
    /// [`FamilyError::NotAvailable`] while family rooms are off, [`FamilyError::Token`] for an
    /// invalid token, [`FamilyError::Storage`].
    pub async fn register_device(
        &self,
        person: &str,
        token: &str,
        env: Option<&str>,
    ) -> Result<(), FamilyError> {
        if !FAMILY_ROOMS {
            return Err(FamilyError::NotAvailable);
        }
        let token = ApnsToken::parse(token)?;
        let now = self.clock.now();
        self.store
            .register_device(&token, ApnsEnv::from_wire(env), person, now)
            .await?;
        self.record_audit(person, "device_registered", None, now)
            .await;
        Ok(())
    }

    async fn record_audit(&self, person: &str, action: &str, room_id: Option<i64>, now: Timestamp) {
        if let Some((store, events)) = self.telemetry.get() {
            let event_id = format!("{action}:{person}:{}", now.as_nanosecond());
            if let Err(err) = store
                .record(
                    event_id,
                    person.to_owned(),
                    action,
                    room_id,
                    now.as_second(),
                )
                .await
            {
                tracing::debug!(%err, "failed to record family audit entry");
            }
            if let Some(publisher) = events
                && let Err(err) = publisher.publish(
                    action,
                    serde_json::json!({
                        "person": person,
                        "roomId": room_id,
                    }),
                )
            {
                tracing::debug!(%err, "failed to publish family audit event");
            }
        }
    }

    /// What time it is.
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::ManualClock;

    use super::*;
    use crate::directory::NoFamily;
    use crate::host::{MemoryFamilyStorage, NoFamilyTheme};

    #[tokio::test]
    async fn gated_off_refuses_rooms_and_device_registration() {
        let store = Arc::new(MemoryFamilyStorage::new());
        let svc = FamilyService::new(
            store,
            Arc::new(ManualClock::new("2026-10-21T10:00:00Z".parse().unwrap())),
            Arc::new(NoFamily),
            Arc::new(NoReminders),
            Arc::new(NoFamilyTheme),
        );
        const { assert!(!FAMILY_ROOMS) };
        assert!(matches!(
            svc.rooms("sam", None).await,
            Err(FamilyError::NotAvailable)
        ));
        assert!(matches!(
            svc.register_device("sam", &"ab".repeat(32), Some("production"))
                .await,
            Err(FamilyError::NotAvailable)
        ));
        assert_eq!(svc.who_is(&"k".repeat(32)).await, None);
        assert_eq!(svc.reminders(RoomId::MAIN).await, []);
    }
}
