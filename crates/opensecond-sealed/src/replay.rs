//! Deterministic, bounded anti-replay cache for `Noise_IK` 0-RTT handshakes.
//!
//! No ambient wall clock is read here; callers inject `now: UnixMillis` on every check.
//! Unexpired entries are never evicted: reaching capacity fails closed with
//! [`ReplayRejection::CacheFull`].

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use opensecond_identity::UnixMillis;

/// Default maximum number of remembered `(client_static, ephemeral_public)` keys.
pub const DEFAULT_REPLAY_CAPACITY: usize = 16_384;
/// Default maximum age of a `Noise_IK` flight-1 timestamp (30 seconds).
pub const DEFAULT_MAX_PAST_MS: u64 = 30_000;
/// Default maximum future clock skew tolerated on a `Noise_IK` flight-1 timestamp (10 seconds).
pub const DEFAULT_MAX_FUTURE_MS: u64 = 10_000;

/// Unique key identifying one `Noise_IK` flight-1 attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReplayKey {
    /// The client's X25519 static public key from `Noise_IK`.
    pub client_static: [u8; 32],
    /// The client's X25519 ephemeral public key from flight 1.
    pub ephemeral_public: [u8; 32],
}

/// Bounds and timestamp window governing a [`ReplayCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayConfig {
    /// Maximum unexpired entries held before failing closed.
    pub max_entries: usize,
    /// Maximum milliseconds `client_time` may trail `now`.
    pub max_past_ms: u64,
    /// Maximum milliseconds `client_time` may lead `now`.
    pub max_future_ms: u64,
}

impl Default for ReplayConfig {
    fn default() -> Self {
        Self {
            max_entries: DEFAULT_REPLAY_CAPACITY,
            max_past_ms: DEFAULT_MAX_PAST_MS,
            max_future_ms: DEFAULT_MAX_FUTURE_MS,
        }
    }
}

/// Why a `Noise_IK` 0-RTT attempt was rejected fail-closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReplayRejection {
    /// The `(client_static, ephemeral_public)` pair was already seen inside the active window.
    #[error("replayed Noise_IK ephemeral key")]
    ReplayedEphemeral,
    /// The client timestamp is older than `max_past_ms`.
    #[error("Noise_IK timestamp expired")]
    TimestampExpired,
    /// The client timestamp is further ahead than `max_future_ms`.
    #[error("Noise_IK timestamp too far in the future")]
    TimestampInFuture,
    /// The bounded cache is full of unexpired entries; fail closed rather than evicting.
    #[error("Noise_IK replay cache full")]
    CacheFull,
    /// No replay cache was configured on the responder.
    #[error("Noise_IK replay cache not configured")]
    Unconfigured,
}

/// Bounded in-memory anti-replay cache keyed by [`ReplayKey`].
#[derive(Debug)]
pub struct ReplayCache {
    config: ReplayConfig,
    seen: HashSet<ReplayKey>,
    by_expiry: BTreeMap<(u64, u64), ReplayKey>,
    seq: u64,
}

impl Default for ReplayCache {
    fn default() -> Self {
        Self::new(ReplayConfig::default())
    }
}

impl ReplayCache {
    /// Creates an empty cache with the given bounds and window.
    #[must_use]
    pub fn new(config: ReplayConfig) -> Self {
        Self {
            config,
            seen: HashSet::new(),
            by_expiry: BTreeMap::new(),
            seq: 0,
        }
    }

    /// Returns the active configuration.
    #[must_use]
    pub const fn config(&self) -> ReplayConfig {
        self.config
    }

    /// Returns the number of currently tracked entries (before any new prune).
    #[must_use]
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    /// Returns whether no entries are currently tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// Prunes expired entries at `now`, verifies `client_time` is inside the window, rejects
    /// duplicates and full caches fail-closed, and records `key`.
    ///
    /// # Errors
    ///
    /// [`ReplayRejection`] when the timestamp is out of window, `key` was already recorded, or
    /// the cache is full of unexpired entries.
    pub fn check_and_record(
        &mut self,
        key: ReplayKey,
        client_time: UnixMillis,
        now: UnixMillis,
    ) -> Result<(), ReplayRejection> {
        self.prune(now.get());
        if client_time.get().saturating_add(self.config.max_past_ms) < now.get() {
            return Err(ReplayRejection::TimestampExpired);
        }
        if client_time.get() > now.get().saturating_add(self.config.max_future_ms) {
            return Err(ReplayRejection::TimestampInFuture);
        }
        if self.seen.contains(&key) {
            return Err(ReplayRejection::ReplayedEphemeral);
        }
        if self.seen.len() >= self.config.max_entries {
            return Err(ReplayRejection::CacheFull);
        }
        let expires_at = client_time.get().saturating_add(self.config.max_past_ms);
        self.seq = self.seq.wrapping_add(1);
        self.seen.insert(key);
        self.by_expiry.insert((expires_at, self.seq), key);
        Ok(())
    }

    fn prune(&mut self, now_ms: u64) {
        while let Some((&(expires_at, _), _)) = self.by_expiry.first_key_value() {
            if expires_at >= now_ms {
                break;
            }
            if let Some((_, expired_key)) = self.by_expiry.pop_first() {
                self.seen.remove(&expired_key);
            }
        }
    }
}

/// Thread-safe handle around a [`ReplayCache`].
#[derive(Clone, Debug, Default)]
pub struct SharedReplayCache(Arc<Mutex<ReplayCache>>);

impl SharedReplayCache {
    /// Creates a shared replay cache with `config`.
    #[must_use]
    pub fn new(config: ReplayConfig) -> Self {
        Self(Arc::new(Mutex::new(ReplayCache::new(config))))
    }

    /// Runs [`ReplayCache::check_and_record`] under the mutex.
    ///
    /// # Errors
    ///
    /// [`ReplayRejection`] on replay, out-of-window timestamp, or full cache.
    pub fn check_and_record(
        &self,
        key: ReplayKey,
        client_time: UnixMillis,
        now: UnixMillis,
    ) -> Result<(), ReplayRejection> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .check_and_record(key, client_time, now)
    }

    /// Returns the number of currently tracked entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Returns whether no entries are currently tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }
}
