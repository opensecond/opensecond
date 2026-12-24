//! Versioned state tracking, pre-query `304 Not Modified` short-circuiting, short-lived
//! serialized response caching, and single-flight build coalescing for `GET /api/state`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::{ETag, RoomId};
use opensecond_db::{DbError, DbVersionProbe};
use tokio::sync::watch;

/// How long a serialized `200 OK` state body stays hot for concurrent polls on the exact same
/// [`StateStamp`].
pub const RESPONSE_CACHE_TTL: Duration = Duration::from_millis(400);

/// Maximum `(room, authed, slim)` `ETag` entries kept for pre-query `304` short-circuits.
const MAX_TAG_ENTRIES: usize = 512;

/// Maximum serialized `200 OK` JSON bodies held in memory at once.
const MAX_BODY_ENTRIES: usize = 32;

/// Maximum non-Main room ids remembered between global/DB version advances.
const MAX_KNOWN_ROOMS: usize = 512;

/// Request shape that determines the serialized representation of `GET /api/state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateShape {
    /// Resolved room id (always exists when built).
    pub room: RoomId,
    /// Whether the request carries a valid signed-in device session.
    pub authed: bool,
    /// Whether `slim=1` was requested.
    pub is_slim: bool,
}

/// Complete version tuple governing whether a cached `ETag` or serialized response for a
/// [`StateShape`] is guaranteed fresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateStamp {
    /// Global mutation epoch (bumped for switcher/list/global changes).
    pub global: u64,
    /// Room-local mutation epoch (bumped for room-scoped changes such as live deltas).
    pub room: u64,
    /// Monotonic SQLite `PRAGMA data_version` counter (catches all in-pool and external writes).
    pub db_version: u64,
    /// Coarse minute bucket (1-minute for full state, 10-minute for `slim=1`).
    pub time_bucket: i64,
    /// Calendar `(year, month, day)` in the server's configured time zone.
    pub today: (i16, i8, i8),
    /// Wire API compatibility version.
    pub api_version: u32,
    /// Fast in-memory fingerprint of non-DB dynamic sources (browser, chrome, live screen).
    pub runtime_fingerprint: u64,
}

impl StateStamp {
    /// Formats a deterministic weak entity tag capturing this stamp and request shape.
    #[must_use]
    pub fn weak_version_tag(&self, shape: StateShape) -> ETag {
        let token = format!(
            "sv-{}-{}-{}-{}-{:04}{:02}{:02}-v{}-{:x}-r{}-{}-{}",
            self.global,
            self.room,
            self.db_version,
            self.time_bucket,
            self.today.0,
            self.today.1,
            self.today.2,
            self.api_version,
            self.runtime_fingerprint,
            shape.room.get(),
            u8::from(shape.authed),
            u8::from(shape.is_slim),
        );
        ETag::weak(&token)
    }
}

/// Minimum raw body size (bytes) eligible for pre-compressed caching.
const PRECOMPRESS_MIN_BYTES: usize = 1024;

/// Cached serialized `GET /api/state` output, with lazy pre-compressed `gzip`/`zstd` variants so
/// warm `200 OK` hits avoid re-serializing and re-compressing on every request.
#[derive(Debug)]
pub struct BuiltState {
    /// Weak content `ETag` of `body`.
    pub etag: ETag,
    /// Pre-serialized JSON payload.
    pub body: Bytes,
    gzip: OnceLock<Option<Bytes>>,
    zstd: OnceLock<Option<Bytes>>,
}

impl BuiltState {
    /// Creates a cached state entry with empty pre-compressed slots.
    #[must_use]
    pub fn new(etag: ETag, body: Bytes) -> Self {
        Self {
            etag,
            body,
            gzip: OnceLock::new(),
            zstd: OnceLock::new(),
        }
    }

    /// Returns cached gzip-compressed bytes when `body` meets the pre-compression threshold.
    #[must_use]
    pub fn gzip_bytes(&self) -> Option<Bytes> {
        self.gzip
            .get_or_init(|| {
                if self.body.len() < PRECOMPRESS_MIN_BYTES {
                    return None;
                }
                let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
                std::io::Write::write_all(&mut encoder, &self.body).ok()?;
                let compressed = encoder.finish().ok()?;
                Some(Bytes::from(compressed))
            })
            .clone()
    }

    /// Returns cached zstd-compressed bytes when `body` meets the pre-compression threshold.
    #[must_use]
    pub fn zstd_bytes(&self) -> Option<Bytes> {
        self.zstd
            .get_or_init(|| {
                if self.body.len() < PRECOMPRESS_MIN_BYTES {
                    return None;
                }
                let compressed = zstd::bulk::compress(&self.body, 3).ok()?;
                Some(Bytes::from(compressed))
            })
            .clone()
    }
}

/// Result of consulting [`StateVersioner`] before building state.
#[derive(Clone, Debug)]
pub enum CacheLookup {
    /// The client's `If-None-Match` matched the cached weak `ETag` at the exact current stamp.
    NotModified(ETag),
    /// A serialized `200 OK` body built at the exact current stamp is still within TTL.
    FreshBody(Arc<BuiltState>),
    /// No fresh entry exists for this stamp; build or coalesce via [`StateVersioner::enter_flight`].
    Miss,
}

/// Single-flight reservation for building a `(shape, stamp)` pair.
#[derive(Debug)]
pub enum FlightTicket {
    /// This caller builds the state and must call [`FlightLeader::finish`] (dropping cancels cleanly).
    Leader(FlightLeader),
    /// Another task is already building this exact `(shape, stamp)`; wait for its result.
    Follower(watch::Receiver<Option<Arc<BuiltState>>>),
}

/// Drop-safe handle held by the single-flight leader while building `(shape, stamp)`.
#[derive(Debug)]
pub struct FlightLeader {
    versioner: StateVersioner,
    key: (StateShape, StateStamp),
    sender: Option<watch::Sender<Option<Arc<BuiltState>>>>,
    active: bool,
}

impl FlightLeader {
    /// Publishes `built` to any waiting followers and releases the in-flight slot.
    pub fn finish(mut self, built: Arc<BuiltState>) {
        self.remove_slot();
        if let Some(sender) = self.sender.take() {
            drop(sender.send(Some(built)));
        }
    }

    fn remove_slot(&mut self) {
        if self.active {
            self.active = false;
            lock_unpoison(&self.versioner.inner.in_flight).remove(&self.key);
        }
    }
}

impl Drop for FlightLeader {
    fn drop(&mut self) {
        self.remove_slot();
    }
}

#[derive(Debug)]
struct TagEntry {
    stamp: StateStamp,
    etag: ETag,
    touched: u64,
}

#[derive(Debug)]
struct BodyEntry {
    stamp: StateStamp,
    built: Arc<BuiltState>,
    built_at: Instant,
    touched: u64,
}

#[derive(Debug, Default)]
struct TagCache {
    clock: u64,
    entries: HashMap<StateShape, TagEntry>,
}

impl TagCache {
    fn touch(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn insert(&mut self, shape: StateShape, stamp: StateStamp, etag: ETag) {
        let touched = self.touch();
        if !self.entries.contains_key(&shape) && self.entries.len() >= MAX_TAG_ENTRIES {
            evict_oldest(&mut self.entries, |e| e.touched);
        }
        self.entries.insert(
            shape,
            TagEntry {
                stamp,
                etag,
                touched,
            },
        );
    }
}

#[derive(Debug, Default)]
struct BodyCache {
    clock: u64,
    entries: HashMap<StateShape, BodyEntry>,
}

impl BodyCache {
    fn touch(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn insert(&mut self, shape: StateShape, stamp: StateStamp, built: Arc<BuiltState>) {
        let touched = self.touch();
        if !self.entries.contains_key(&shape) && self.entries.len() >= MAX_BODY_ENTRIES {
            evict_oldest(&mut self.entries, |e| e.touched);
        }
        self.entries.insert(
            shape,
            BodyEntry {
                stamp,
                built,
                built_at: Instant::now(),
                touched,
            },
        );
    }
}

#[derive(Debug, Default)]
struct KnownRooms {
    global: u64,
    db_version: u64,
    rooms: HashSet<RoomId>,
}

type FlightMap = HashMap<(StateShape, StateStamp), watch::Receiver<Option<Arc<BuiltState>>>>;

#[derive(Debug)]
struct Inner {
    global: AtomicU64,
    rooms: RwLock<HashMap<RoomId, u64>>,
    db_probe: Option<DbVersionProbe>,
    tag_cache: Mutex<TagCache>,
    body_cache: Mutex<BodyCache>,
    known_rooms: Mutex<KnownRooms>,
    in_flight: Mutex<FlightMap>,
    build_count: AtomicU64,
    short_circuit_304_count: AtomicU64,
    cache_hit_200_count: AtomicU64,
    coalesced_200_count: AtomicU64,
}

/// Lock-free global epoch + per-room epoch tracker backed by SQLite's `PRAGMA data_version`,
/// providing pre-query `304` validation, bounded response caching, and single-flight coalescing.
#[derive(Clone, Debug)]
pub struct StateVersioner {
    inner: Arc<Inner>,
}

impl Default for StateVersioner {
    fn default() -> Self {
        Self::new()
    }
}

impl StateVersioner {
    /// Creates a versioner without a database probe (for pure unit tests).
    #[must_use]
    pub fn new() -> Self {
        Self::build_inner(None)
    }

    /// Creates a versioner paired with a dedicated read-only SQLite [`DbVersionProbe`].
    #[must_use]
    pub fn with_db_probe(db_probe: DbVersionProbe) -> Self {
        Self::build_inner(Some(db_probe))
    }

    fn build_inner(db_probe: Option<DbVersionProbe>) -> Self {
        Self {
            inner: Arc::new(Inner {
                global: AtomicU64::new(1),
                rooms: RwLock::new(HashMap::new()),
                db_probe,
                tag_cache: Mutex::new(TagCache::default()),
                body_cache: Mutex::new(BodyCache::default()),
                known_rooms: Mutex::new(KnownRooms::default()),
                in_flight: Mutex::new(HashMap::new()),
                build_count: AtomicU64::new(0),
                short_circuit_304_count: AtomicU64::new(0),
                cache_hit_200_count: AtomicU64::new(0),
                coalesced_200_count: AtomicU64::new(0),
            }),
        }
    }

    /// Advances the global epoch, invalidating all cached rooms and shapes.
    pub fn bump_global(&self) {
        self.inner.global.fetch_add(1, Ordering::AcqRel);
    }

    /// Advances only `room`'s epoch without touching the global epoch.
    pub fn bump_room(&self, room: RoomId) {
        let mut rooms = self
            .inner
            .rooms
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = rooms.entry(room).or_insert(0);
        *entry = entry.wrapping_add(1);
    }

    /// Advances both `room`'s epoch and the global epoch.
    pub fn bump_room_and_global(&self, room: RoomId) {
        self.bump_room(room);
        self.bump_global();
    }

    /// Current global epoch value.
    #[must_use]
    pub fn global_epoch(&self) -> u64 {
        self.inner.global.load(Ordering::Acquire)
    }

    /// Current epoch value for `room`.
    #[must_use]
    pub fn room_epoch(&self, room: RoomId) -> u64 {
        let rooms = self
            .inner
            .rooms
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        rooms.get(&room).copied().unwrap_or(0)
    }

    /// Reads the monotonic SQLite `PRAGMA data_version`, or `0` if no probe is attached.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the SQLite probe query fails.
    pub async fn db_version(&self) -> Result<u64, DbError> {
        match &self.inner.db_probe {
            Some(probe) => probe.data_version().await,
            None => Ok(0),
        }
    }

    /// Builds the current [`StateStamp`] for `shape` from epochs, `db_version`, `now`, `zone`,
    /// and the fast in-memory `runtime_fingerprint`.
    #[must_use]
    pub fn stamp(
        &self,
        shape: StateShape,
        db_version: u64,
        now: Timestamp,
        zone: &TimeZone,
        runtime_fingerprint: u64,
    ) -> StateStamp {
        let bucket_minutes = if shape.is_slim { 10 } else { 1 };
        let time_bucket = now.as_second().div_euclid(bucket_minutes * 60);
        let date = now.to_zoned_datetime(zone.clone()).date();
        StateStamp {
            global: self.global_epoch(),
            room: self.room_epoch(shape.room),
            db_version,
            time_bucket,
            today: (date.year(), date.month(), date.day()),
            api_version: opensecond_api::compat::API_VERSION,
            runtime_fingerprint,
        }
    }

    /// Whether `room` is already known to exist at `(global, db_version)`.
    #[must_use]
    pub fn is_known_room(&self, room: RoomId, global: u64, db_version: u64) -> bool {
        if room == RoomId::MAIN {
            return true;
        }
        let guard = lock_unpoison(&self.inner.known_rooms);
        guard.global == global && guard.db_version == db_version && guard.rooms.contains(&room)
    }

    /// Records that `room` exists at `(global, db_version)`.
    pub fn remember_room(&self, room: RoomId, global: u64, db_version: u64) {
        if room == RoomId::MAIN {
            return;
        }
        let mut guard = lock_unpoison(&self.inner.known_rooms);
        if guard.global != global || guard.db_version != db_version {
            guard.rooms.clear();
            guard.global = global;
            guard.db_version = db_version;
        } else if guard.rooms.len() >= MAX_KNOWN_ROOMS {
            guard.rooms.clear();
        }
        guard.rooms.insert(room);
    }

    /// Consults the tag cache (for `304` short-circuit) and short-lived body cache (for `200`).
    #[must_use]
    pub fn check_cached(
        &self,
        shape: StateShape,
        stamp: StateStamp,
        if_none_match: Option<&str>,
    ) -> CacheLookup {
        if let Some(held) = if_none_match {
            let mut tags = lock_unpoison(&self.inner.tag_cache);
            let next_clock = tags.clock.wrapping_add(1);
            if let Some(entry) = tags.entries.get_mut(&shape)
                && entry.stamp == stamp
                && entry.etag.matches_if_none_match(held)
            {
                entry.touched = next_clock;
                let etag = entry.etag.clone();
                tags.clock = next_clock;
                drop(tags);
                self.inner
                    .short_circuit_304_count
                    .fetch_add(1, Ordering::Relaxed);
                return CacheLookup::NotModified(etag);
            }
        }

        let mut bodies = lock_unpoison(&self.inner.body_cache);
        let next_clock = bodies.clock.wrapping_add(1);
        if let Some(entry) = bodies.entries.get_mut(&shape)
            && entry.stamp == stamp
            && entry.built_at.elapsed() <= RESPONSE_CACHE_TTL
        {
            entry.touched = next_clock;
            let built = Arc::clone(&entry.built);
            bodies.clock = next_clock;
            drop(bodies);
            self.inner
                .cache_hit_200_count
                .fetch_add(1, Ordering::Relaxed);
            return CacheLookup::FreshBody(built);
        }

        CacheLookup::Miss
    }

    /// Reserves a single-flight build slot for `(shape, stamp)`, or joins an active one.
    #[must_use]
    pub fn enter_flight(&self, shape: StateShape, stamp: StateStamp) -> FlightTicket {
        let key = (shape, stamp);
        let mut flights = lock_unpoison(&self.inner.in_flight);
        if let Some(rx) = flights.get(&key) {
            return FlightTicket::Follower(rx.clone());
        }
        let (tx, rx) = watch::channel(None);
        flights.insert(key, rx);
        FlightTicket::Leader(FlightLeader {
            versioner: self.clone(),
            key,
            sender: Some(tx),
            active: true,
        })
    }

    /// Awaits an in-flight leader's output; returns `None` if the leader dropped without finishing.
    pub async fn wait_flight(
        &self,
        mut rx: watch::Receiver<Option<Arc<BuiltState>>>,
    ) -> Option<Arc<BuiltState>> {
        if let Some(built) = rx.borrow_and_update().clone() {
            self.inner
                .coalesced_200_count
                .fetch_add(1, Ordering::Relaxed);
            return Some(built);
        }
        if rx.changed().await.is_err() {
            return None;
        }
        let built = rx.borrow_and_update().clone()?;
        self.inner
            .coalesced_200_count
            .fetch_add(1, Ordering::Relaxed);
        Some(built)
    }

    /// Caches `built` only when no mutation occurred between `pre_stamp` and `post_stamp`.
    pub fn store_if_unchanged(
        &self,
        shape: StateShape,
        pre_stamp: StateStamp,
        post_stamp: StateStamp,
        built: Arc<BuiltState>,
    ) {
        if pre_stamp != post_stamp {
            return;
        }
        let etag = built.etag.clone();
        lock_unpoison(&self.inner.tag_cache).insert(shape, pre_stamp, etag);
        lock_unpoison(&self.inner.body_cache).insert(shape, pre_stamp, built);
    }

    /// Records that `StateService::build` ran.
    pub fn record_build(&self) {
        self.inner.build_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Total number of full `StateService::build` executions.
    #[must_use]
    pub fn build_count(&self) -> u64 {
        self.inner.build_count.load(Ordering::Relaxed)
    }

    /// Total number of `304 Not Modified` responses served without building state.
    #[must_use]
    pub fn short_circuit_304_count(&self) -> u64 {
        self.inner.short_circuit_304_count.load(Ordering::Relaxed)
    }

    /// Total number of `200 OK` responses served from the short-lived serialized body cache.
    #[must_use]
    pub fn cache_hit_200_count(&self) -> u64 {
        self.inner.cache_hit_200_count.load(Ordering::Relaxed)
    }

    /// Total number of concurrent requests satisfied via single-flight coalescing.
    #[must_use]
    pub fn coalesced_200_count(&self) -> u64 {
        self.inner.coalesced_200_count.load(Ordering::Relaxed)
    }
}

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn evict_oldest<V>(map: &mut HashMap<StateShape, V>, touched: impl Fn(&V) -> u64) {
    if let Some(oldest_key) = map
        .iter()
        .min_by_key(|(_, entry)| touched(entry))
        .map(|(key, _)| *key)
    {
        map.remove(&oldest_key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(room: i64, authed: bool, is_slim: bool) -> StateShape {
        StateShape {
            room: RoomId::new(room),
            authed,
            is_slim,
        }
    }

    fn built(text: &str) -> Arc<BuiltState> {
        let body = Bytes::from(text.to_owned());
        let etag = ETag::of(&body);
        Arc::new(BuiltState::new(etag, body))
    }

    fn utc() -> TimeZone {
        TimeZone::UTC
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn global_and_room_epochs_stay_isolated() {
        let v = StateVersioner::new();
        let a = RoomId::MAIN;
        let b = RoomId::new(2);
        let g0 = v.global_epoch();
        assert_eq!(v.room_epoch(a), 0);
        assert_eq!(v.room_epoch(b), 0);

        v.bump_room(b);
        assert_eq!(v.global_epoch(), g0);
        assert_eq!(v.room_epoch(a), 0);
        assert_eq!(v.room_epoch(b), 1);

        v.bump_room_and_global(b);
        assert_eq!(v.global_epoch(), g0 + 1);
        assert_eq!(v.room_epoch(a), 0);
        assert_eq!(v.room_epoch(b), 2);
    }

    #[test]
    fn time_bucket_uses_one_minute_for_full_ten_for_slim_and_tracks_midnight() {
        let v = StateVersioner::new();
        let full = shape(1, true, false);
        let slim = shape(1, true, true);
        let zone = utc();

        let t0 = ts("2026-12-23T23:58:05Z");
        let t1 = ts("2026-12-23T23:59:05Z");
        let t2 = ts("2026-12-24T00:00:05Z");

        assert_ne!(
            v.stamp(full, 1, t0, &zone, 0).time_bucket,
            v.stamp(full, 1, t1, &zone, 0).time_bucket
        );
        assert_eq!(
            v.stamp(slim, 1, t0, &zone, 0).time_bucket,
            v.stamp(slim, 1, t1, &zone, 0).time_bucket
        );
        assert_ne!(
            v.stamp(slim, 1, t1, &zone, 0).today,
            v.stamp(slim, 1, t2, &zone, 0).today
        );
        assert_ne!(
            v.stamp(slim, 1, t1, &zone, 0).time_bucket,
            v.stamp(slim, 1, t2, &zone, 0).time_bucket
        );
    }

    #[test]
    fn check_cached_handles_304_200_ttl_expiry_and_invalidation() {
        let v = StateVersioner::new();
        let s = shape(1, true, false);
        let zone = utc();
        let stamp = v.stamp(s, 1, ts("2026-12-23T12:00:00Z"), &zone, 0);
        let item = built(r#"{"room":1}"#);

        v.store_if_unchanged(s, stamp, stamp, Arc::clone(&item));

        match v.check_cached(s, stamp, Some(item.etag.as_str())) {
            CacheLookup::NotModified(tag) => assert_eq!(tag, item.etag),
            other => panic!("expected 304 hit, got {other:?}"),
        }
        assert_eq!(v.short_circuit_304_count(), 1);

        match v.check_cached(s, stamp, None) {
            CacheLookup::FreshBody(hit) => assert_eq!(hit.body, item.body),
            other => panic!("expected 200 cache hit, got {other:?}"),
        }
        assert_eq!(v.cache_hit_200_count(), 1);

        // Expire body cache timestamp manually; 304 must still hit while 200 misses.
        lock_unpoison(&v.inner.body_cache)
            .entries
            .get_mut(&s)
            .unwrap()
            .built_at = Instant::now()
            .checked_sub(RESPONSE_CACHE_TTL + Duration::from_millis(5))
            .unwrap();
        assert!(matches!(
            v.check_cached(s, stamp, Some(item.etag.as_str())),
            CacheLookup::NotModified(_)
        ));
        assert!(matches!(v.check_cached(s, stamp, None), CacheLookup::Miss));

        // Bumping epoch invalidates both tag and body caches.
        v.bump_global();
        let next = v.stamp(s, 1, ts("2026-12-23T12:00:00Z"), &zone, 0);
        assert!(matches!(
            v.check_cached(s, next, Some(item.etag.as_str())),
            CacheLookup::Miss
        ));
    }

    #[test]
    fn store_if_unchanged_refuses_mid_build_mutations() {
        let v = StateVersioner::new();
        let s = shape(1, true, false);
        let zone = utc();
        let pre = v.stamp(s, 1, ts("2026-12-23T12:00:00Z"), &zone, 0);
        v.bump_room(RoomId::MAIN);
        let post = v.stamp(s, 1, ts("2026-12-23T12:00:00Z"), &zone, 0);
        let item = built(r#"{"stale":true}"#);

        v.store_if_unchanged(s, pre, post, Arc::clone(&item));
        assert!(matches!(
            v.check_cached(s, pre, Some(item.etag.as_str())),
            CacheLookup::Miss
        ));
        assert!(matches!(
            v.check_cached(s, post, Some(item.etag.as_str())),
            CacheLookup::Miss
        ));
    }

    #[test]
    fn weak_version_tag_is_deterministic_and_matches_rfc9110() {
        let v = StateVersioner::new();
        let s = shape(2, true, false);
        let stamp = v.stamp(s, 7, ts("2026-12-23T12:00:00Z"), &utc(), 42);
        let tag = stamp.weak_version_tag(s);
        assert_eq!(tag, stamp.weak_version_tag(s));
        assert!(tag.as_str().starts_with("W/\"sv-"));
        let strong = tag.as_str().trim_start_matches("W/");
        assert!(tag.matches_if_none_match(strong));
        assert_ne!(tag, stamp.weak_version_tag(shape(2, true, true)));
    }

    #[test]
    fn caches_stay_bounded_via_lru_eviction() {
        let v = StateVersioner::new();
        let zone = utc();
        let now = ts("2026-12-23T12:00:00Z");
        for i in 1..=(MAX_TAG_ENTRIES + 25) {
            let s = shape(i64::try_from(i).unwrap(), true, false);
            let stamp = v.stamp(s, 1, now, &zone, 0);
            v.store_if_unchanged(s, stamp, stamp, built(&format!(r#"{{"r":{i}}}"#)));
        }
        assert_eq!(
            lock_unpoison(&v.inner.tag_cache).entries.len(),
            MAX_TAG_ENTRIES
        );
        assert_eq!(
            lock_unpoison(&v.inner.body_cache).entries.len(),
            MAX_BODY_ENTRIES
        );
    }

    #[tokio::test]
    async fn single_flight_coalesces_and_releases_on_drop() {
        let v = StateVersioner::new();
        let s = shape(1, true, false);
        let stamp = v.stamp(s, 1, ts("2026-12-23T12:00:00Z"), &utc(), 0);

        let FlightTicket::Leader(leader) = v.enter_flight(s, stamp) else {
            panic!("first caller must lead");
        };
        let FlightTicket::Follower(rx) = v.enter_flight(s, stamp) else {
            panic!("second caller must follow");
        };
        let item = built(r#"{"ok":true}"#);
        let expected = item.body.clone();
        leader.finish(item);
        let got = v.wait_flight(rx).await.unwrap();
        assert_eq!(got.body, expected);
        assert_eq!(v.coalesced_200_count(), 1);

        // Dropping a leader without finishing clears the slot and unblocks followers with None.
        let FlightTicket::Leader(dropped_leader) = v.enter_flight(s, stamp) else {
            panic!("slot must be free after finish");
        };
        let FlightTicket::Follower(rx2) = v.enter_flight(s, stamp) else {
            panic!("follower expected");
        };
        drop(dropped_leader);
        assert!(v.wait_flight(rx2).await.is_none());
        assert!(matches!(v.enter_flight(s, stamp), FlightTicket::Leader(_)));
    }
}
