//! Report mode's notes kernel shim delegating hourly peer deduplication and digest tracking
//! through [`ReportTrackerPort`] so this crate has zero plugin dependencies.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};
use opensecond_core::Clock;

/// Hourly peer deduplication and digest tracking backing [`ReportLog`].
pub trait ReportTrackerPort: fmt::Debug + Send + Sync {
    /// Notes that a request from `peer` (when known) to `path` had no session at `now`.
    /// Returns `true` when it should be logged (first sighting within the dedup window).
    fn note_at(&self, now: Timestamp, peer: Option<IpAddr>, path: &str) -> bool;
}

const DEDUP_WINDOW: SignedDuration = SignedDuration::from_mins(60);

/// Default in-memory hourly peer deduplicator used when no plugin tracker is attached.
#[derive(Debug, Default)]
struct StandaloneReportTracker {
    seen: Mutex<BTreeMap<Option<IpAddr>, Timestamp>>,
}

impl ReportTrackerPort for StandaloneReportTracker {
    fn note_at(&self, now: Timestamp, peer: Option<IpAddr>, _path: &str) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&last) = seen.get(&peer)
            && now.duration_since(last) < DEDUP_WINDOW
        {
            return false;
        }
        seen.insert(peer, now);
        true
    }
}

/// When each address was last noted, backed by a [`ReportTrackerPort`].
#[derive(Clone, Debug)]
pub struct ReportLog {
    clock: Arc<dyn Clock>,
    tracker: Arc<dyn ReportTrackerPort>,
}

impl ReportLog {
    /// A log that tells the time with `clock` using a standalone in-memory tracker.
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self::with_tracker(clock, Arc::new(StandaloneReportTracker::default()))
    }

    /// A log sharing `tracker` with a host-provided briefings plugin adapter.
    #[must_use]
    pub fn with_tracker(clock: Arc<dyn Clock>, tracker: Arc<dyn ReportTrackerPort>) -> Self {
        Self { clock, tracker }
    }

    /// Notes that a request from `peer` (when known) to `path` had no session; `true` when it
    /// was logged, `false` when that address was logged within the hour.
    pub fn note(&self, peer: Option<IpAddr>, path: &str) -> bool {
        let now = self.clock.now();
        if !self.tracker.note_at(now, peer, path) {
            return false;
        }
        let address = peer.map_or_else(|| "an unknown address".to_owned(), |ip| ip.to_string());
        tracing::info!(
            %address,
            path,
            "report mode: a request had no session; enforcing would refuse it"
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use jiff::{SignedDuration, Timestamp};
    use opensecond_core::ManualClock;

    use super::*;

    #[test]
    fn each_address_is_noted_once_an_hour() {
        let clock = Arc::new(ManualClock::new(
            Timestamp::from_second(1_800_000_000).unwrap(),
        ));
        let log = ReportLog::new(Arc::clone(&clock) as Arc<dyn Clock>);
        let here = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert!(log.note(here, "/api/state"));
        assert!(!log.note(here, "/api/live"));
        assert!(log.note(None, "/api/state"), "another address");
        clock.advance(SignedDuration::from_mins(60));
        assert!(log.note(here, "/api/state"));
    }
}
