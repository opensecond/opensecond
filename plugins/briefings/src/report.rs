//! Report-mode unauthenticated request tracking and hourly peer deduplication.
//!
//! Tracks requests received without a device session in report mode so the owner can review
//! what enforcing authentication would reject without flooding logs.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{SignedDuration, Timestamp};

/// How long an address stays noted before another request without a session is logged again.
pub const REPORT_NOTE_EVERY: SignedDuration = SignedDuration::from_hours(1);

/// Maximum recent hits retained in memory for digest inspection.
pub const REPORT_RECENT_LIMIT: usize = 50;

/// One unauthenticated request hit logged under report mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportHit {
    /// Formatted peer IP address or `"unknown"`.
    pub address: String,
    /// Request path.
    pub path: String,
    /// Instant when the hit was recorded.
    pub noted_at: Timestamp,
}

/// Aggregated snapshot of report-mode activity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReportDigestSnapshot {
    /// Total hits logged outside the 1-hour deduplication window.
    pub total_noted: u64,
    /// Total hits suppressed within the 1-hour window.
    pub total_suppressed: u64,
    /// Count of distinct peer keys observed (`Some(ip)` and `None`).
    pub unique_peers: usize,
    /// Most recent noted hits, newest first.
    pub recent: Vec<ReportHit>,
}

#[derive(Debug, Default)]
struct TrackerState {
    noted: HashMap<Option<IpAddr>, Timestamp>,
    total_noted: u64,
    total_suppressed: u64,
    recent: VecDeque<ReportHit>,
}

/// Thread-safe, per-address hourly deduplicated report-mode hit tracker.
#[derive(Clone, Debug, Default)]
pub struct ReportTracker {
    state: Arc<Mutex<TrackerState>>,
}

impl ReportTracker {
    /// Creates an empty [`ReportTracker`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Notes an unauthenticated request from `peer` to `path` at `now`.
    ///
    /// Returns `true` when this peer was not noted within [`REPORT_NOTE_EVERY`], and `false` when
    /// suppressed.
    pub fn note_at(&self, now: Timestamp, peer: Option<IpAddr>, path: &str) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard
            .noted
            .get(&peer)
            .is_some_and(|last| now - *last < REPORT_NOTE_EVERY)
        {
            guard.total_suppressed += 1;
            return false;
        }
        guard.noted.insert(peer, now);
        guard.total_noted += 1;
        let address = peer.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
        if guard.recent.len() >= REPORT_RECENT_LIMIT {
            guard.recent.pop_back();
        }
        guard.recent.push_front(ReportHit {
            address,
            path: path.to_owned(),
            noted_at: now,
        });
        true
    }

    /// Returns a point-in-time snapshot of noted/suppressed counters and recent hits.
    #[must_use]
    pub fn snapshot(&self) -> ReportDigestSnapshot {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        ReportDigestSnapshot {
            total_noted: guard.total_noted,
            total_suppressed: guard.total_suppressed,
            unique_peers: guard.noted.len(),
            recent: guard.recent.iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn tracker_deduplicates_per_peer_hourly_and_collects_snapshot() {
        let tracker = ReportTracker::new();
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let localhost = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));

        assert!(tracker.note_at(t0, localhost, "/api/state"));
        assert!(!tracker.note_at(t0 + SignedDuration::from_mins(10), localhost, "/api/live"));
        assert!(tracker.note_at(t0 + SignedDuration::from_mins(20), None, "/api/state"));
        assert!(tracker.note_at(t0 + SignedDuration::from_mins(60), localhost, "/api/tasks"));

        let snap = tracker.snapshot();
        assert_eq!(snap.total_noted, 3);
        assert_eq!(snap.total_suppressed, 1);
        assert_eq!(snap.unique_peers, 2);
        assert_eq!(snap.recent.len(), 3);
        assert_eq!(snap.recent[0].path, "/api/tasks");
        assert_eq!(snap.recent[1].address, "unknown");
    }
}
