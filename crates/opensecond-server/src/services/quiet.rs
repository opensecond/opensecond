//! Core quiet-hours policy service and generic periodic tick seam.
//!
//! Keeps quiet-hours reads/writes in core backed directly by [`SettingStore`] under
//! [`QUIET_KEY`], so core services (`talk`, `wake`) never depend on `plugins/routines`.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::{Clock, SystemClock};
use opensecond_db::{DbError, SettingKey, SettingStore};

pub use opensecond_core::quiet::{QUIET_KEY, Quiet};

const QUIET: SettingKey<Quiet> = SettingKey::new(QUIET_KEY);

/// Error returned by a [`PeriodicTickSource`] during a wake tick.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PeriodicTickError(pub String);

/// Generic periodic background tick source polled by [`crate::services::wake::WakeService`].
///
/// Implementations enqueue any due events directly into their own stores and return how many
/// events were newly emitted.
pub trait PeriodicTickSource: fmt::Debug + Send + Sync {
    /// Runs one tick and returns the number of newly emitted events.
    fn tick(&self) -> BoxFuture<'_, Result<usize, PeriodicTickError>>;
}

/// Reads and writes the owner's quiet hours, evaluating whether quiet hours are active now.
#[derive(Clone, Debug)]
pub struct QuietService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    backing: QuietBacking,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
}

#[derive(Debug)]
enum QuietBacking {
    Settings(SettingStore),
    Memory(Mutex<Option<Quiet>>),
}

impl QuietService {
    /// Creates a quiet-hours service backed by `settings`, reading local times in `zone`.
    #[must_use]
    pub fn new(settings: SettingStore, clock: Arc<dyn Clock>, zone: TimeZone) -> Self {
        Self {
            inner: Arc::new(Inner {
                backing: QuietBacking::Settings(settings),
                clock,
                zone,
            }),
        }
    }

    /// Creates an in-memory quiet-hours service for tests without a database.
    #[must_use]
    pub fn in_memory(clock: Arc<dyn Clock>, zone: TimeZone) -> Self {
        Self {
            inner: Arc::new(Inner {
                backing: QuietBacking::Memory(Mutex::new(None)),
                clock,
                zone,
            }),
        }
    }

    /// Creates an in-memory quiet-hours service with no quiet hours configured.
    #[must_use]
    pub fn never() -> Self {
        Self::in_memory(Arc::new(SystemClock), TimeZone::UTC)
    }

    /// Returns the saved quiet hours, if set.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading the backing setting fails.
    pub async fn quiet(&self) -> Result<Option<Quiet>, DbError> {
        match &self.inner.backing {
            QuietBacking::Settings(settings) => settings.get(&QUIET).await,
            QuietBacking::Memory(slot) => {
                Ok(slot.lock().unwrap_or_else(PoisonError::into_inner).clone())
            }
        }
    }

    /// Persists `quiet` under [`QUIET_KEY`].
    ///
    /// # Errors
    ///
    /// [`DbError`] when writing the backing setting fails.
    pub async fn set_quiet(&self, quiet: Quiet) -> Result<(), DbError> {
        match &self.inner.backing {
            QuietBacking::Settings(settings) => settings.set(&QUIET, &quiet).await,
            QuietBacking::Memory(slot) => {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(quiet);
                Ok(())
            }
        }
    }

    /// Whether it is quiet hours right now. Unset or unparseable times return `false`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading the backing setting fails.
    pub async fn is_quiet(&self) -> Result<bool, DbError> {
        let Some(quiet) = self.quiet().await? else {
            return Ok(false);
        };
        Ok(quiet.is_active_at(self.inner.clock.now(), &self.inner.zone))
    }

    /// The time zone local times are read in.
    #[must_use]
    pub fn zone(&self) -> &TimeZone {
        &self.inner.zone
    }

    /// What the clock says.
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.inner.clock.now()
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use opensecond_core::ManualClock;

    use super::*;

    #[tokio::test]
    async fn in_memory_quiet_service_tracks_window() {
        let clock = Arc::new(ManualClock::new("2026-10-21T22:59:00Z".parse().unwrap()));
        let quiet = QuietService::in_memory(clock.clone(), TimeZone::UTC);
        assert!(!quiet.is_quiet().await.unwrap());
        assert_eq!(quiet.quiet().await.unwrap(), None);

        let window = Quiet {
            from: "23:00".to_owned(),
            to: "07:00".to_owned(),
        };
        quiet.set_quiet(window.clone()).await.unwrap();
        assert_eq!(quiet.quiet().await.unwrap(), Some(window));
        assert!(!quiet.is_quiet().await.unwrap());

        clock.advance(SignedDuration::from_mins(1));
        assert!(quiet.is_quiet().await.unwrap());

        clock.advance(SignedDuration::from_hours(8));
        assert!(!quiet.is_quiet().await.unwrap());
    }
}
