//! Pure zero-I/O domain rules for cursor-based delta sync, retention pruning, pagination slicing,
//! SSE gap coalescing, and fail-closed `ReadableScope` delta filtering.
//!
//! No I/O, no SQLite, no HTTP/SSE transport, and no wall-clock reads live in this module.

use std::collections::BTreeSet;
use std::fmt;

use jiff::Timestamp;

use crate::group_info::effective_history_cutoff;
use crate::ids::{MessageId, RoomId, SpaceId};
use crate::memory::recall::{HistoryCutoff, ReadableScope};
use crate::wire::wire_enum;

/// Default change-page cap for delta sync requests.
pub const DEFAULT_SYNC_LIMIT: usize = 250;

/// Hard maximum change-page cap allowed on delta sync requests.
pub const MAX_SYNC_LIMIT: usize = 1_000;

/// Maximum number of room IDs accepted in a single delta sync `rooms=` parameter.
pub const MAX_SYNC_ROOMS: usize = 48;

/// Default number of recent messages hydrated per prioritized room on bootstrap/reset.
pub const DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM: usize = 50;

/// Maximum number of change-log rows retained before pruning advances `min_retained_seq`.
pub const SYNC_RETENTION_MAX_ROWS: u64 = 50_000;

/// Retention window age in days before pruning advances `min_retained_seq`.
pub const SYNC_RETENTION_MAX_AGE_DAYS: i64 = 14;

/// Retention window age in milliseconds (`14 days`).
pub const SYNC_RETENTION_MAX_AGE_MS: i64 = SYNC_RETENTION_MAX_AGE_DAYS * 24 * 60 * 60 * 1_000;

/// Reorder grace window (milliseconds) before an SSE sequence gap triggers a delta resync.
pub const SSE_GAP_GRACE_MS: u64 = 250;

/// Current server schema epoch returned in every delta sync envelope.
pub const SERVER_SCHEMA_EPOCH: &str = "v1";

/// Strictly monotonic cursor pointing into the server's `sync_changes` log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SyncCursor(u64);

impl SyncCursor {
    /// Cursor value requesting a full bootstrap snapshot (`0`).
    pub const ZERO: Self = Self(0);

    /// Wraps a raw monotonic sequence number.
    #[must_use]
    pub const fn new(seq: u64) -> Self {
        Self(seq)
    }

    /// Returns the raw sequence integer.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Whether this cursor asks for initial bootstrap (`0`).
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Display for SyncCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

wire_enum! {
    /// Entity families tracked by the monotonic `sync_changes` log.
    pub enum SyncEntityKind {
        /// A workspace Space.
        Space = "space",
        /// A Channel, direct DM, or bounded Thread room.
        Room = "room",
        /// A configured Agent record.
        Agent = "agent",
        /// A per-room Agent roster membership row (`<room_id>:<agent_id>`).
        RoomMember = "room_member",
        /// A persisted chat message.
        Message = "message",
        /// A canonical unified Thread summary.
        Thread = "thread",
        /// An approval request.
        Approval = "approval",
        /// A generic cached entity slice (`<kind>:<key>`).
        EntityCache = "entity_cache",
    }
}

wire_enum! {
    /// Mutation operation recorded in `sync_changes`.
    pub enum SyncOp {
        /// Row inserted or updated.
        Upsert = "upsert",
        /// Row deleted (projected as a tombstone).
        Delete = "delete",
    }
}

/// Deletion tombstone emitted in a delta envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tombstone {
    /// Kind of deleted entity.
    pub entity_kind: SyncEntityKind,
    /// Stable entity identifier (`"14"`, `"14:researcher"`, `"room_notifications:5"`, etc.).
    pub entity_id: String,
    /// Associated room id, when scoped to a room.
    pub room_id: Option<RoomId>,
    /// Monotonic sequence number of the deletion.
    pub seq: SyncCursor,
}

/// Metadata for a single `sync_changes` log row evaluated by pure scope/planning rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncChangeMeta {
    /// Monotonic sequence number.
    pub seq: SyncCursor,
    /// Entity family.
    pub entity_kind: SyncEntityKind,
    /// Entity key string.
    pub entity_id: String,
    /// Associated room id, when room-scoped.
    pub room_id: Option<RoomId>,
    /// Associated Space id, when Space-scoped.
    pub space_id: Option<SpaceId>,
    /// Operation (`upsert` or `delete`).
    pub op: SyncOp,
    /// When the change was committed.
    pub created_at: Timestamp,
}

/// Why a client cursor cannot be served incrementally and must reset cleanly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetReason {
    /// Client cursor fell strictly below the server's `min_retained_seq` pruning floor.
    CursorPruned,
    /// Client cursor is strictly ahead of the server's `head_seq` (e.g. restore or failover).
    CursorAhead,
}

/// Deterministic execution plan for a `GET /api/sync` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncPlan {
    /// Initial bootstrap (`since == 0`).
    Bootstrap {
        /// Deduplicated, capped prioritized room list for `messagesByRoom`.
        rooms: Vec<RoomId>,
        /// Clamped page limit.
        limit: usize,
    },
    /// Incremental delta strictly after `since`.
    Delta {
        /// Validated starting cursor (`min_retained_seq <= since <= head_seq`).
        since: SyncCursor,
        /// Deduplicated, capped prioritized room list.
        rooms: Vec<RoomId>,
        /// Clamped page limit.
        limit: usize,
    },
    /// Full bootstrap replacement with `reset: true` (preserving local client drafts/outbox).
    ResetRequired {
        /// Why incremental replay was unsafe.
        reason: ResetReason,
        /// Deduplicated, capped prioritized room list.
        rooms: Vec<RoomId>,
        /// Clamped page limit.
        limit: usize,
    },
}

/// Clamps a requested delta page size into `1..=MAX_SYNC_LIMIT`, defaulting to
/// [`DEFAULT_SYNC_LIMIT`]. A literal `0` clamps to `1` here; HTTP routes reject `0` as `400`.
#[must_use]
pub fn clamp_sync_limit(requested: Option<usize>) -> usize {
    requested
        .unwrap_or(DEFAULT_SYNC_LIMIT)
        .clamp(1, MAX_SYNC_LIMIT)
}

/// Clamps the number of rooms hydrated with messages during bootstrap (`0..=MAX_SYNC_ROOMS`).
/// Passing `Some(0)` supports lightweight Stage-1 metadata-only bootstraps.
#[must_use]
pub fn clamp_bootstrap_rooms(requested: Option<usize>) -> usize {
    requested.unwrap_or(MAX_SYNC_ROOMS).min(MAX_SYNC_ROOMS)
}

/// Clamps messages hydrated per room during bootstrap (`0..=DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM`).
#[must_use]
pub fn clamp_bootstrap_messages_per_room(requested: Option<usize>) -> usize {
    requested
        .unwrap_or(DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM)
        .min(DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM)
}

/// Deduplicates `rooms` while preserving request order and capping length at [`MAX_SYNC_ROOMS`].
#[must_use]
pub fn normalize_room_list(rooms: &[RoomId]) -> Vec<RoomId> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(rooms.len().min(MAX_SYNC_ROOMS));
    for &room in rooms {
        if out.len() >= MAX_SYNC_ROOMS {
            break;
        }
        if seen.insert(room) {
            out.push(room);
        }
    }
    out
}

/// Resolves whether a client cursor should bootstrap, replay deltas, or trigger a reset.
///
/// Boundary contract:
/// - `since == 0` -> [`SyncPlan::Bootstrap`]
/// - `since > head_seq` -> [`SyncPlan::ResetRequired`] with [`ResetReason::CursorAhead`]
/// - `since < min_retained_seq` -> [`SyncPlan::ResetRequired`] with [`ResetReason::CursorPruned`]
/// - `min_retained_seq <= since <= head_seq` -> [`SyncPlan::Delta`]
///   (`min_retained_seq` is the highest pruned sequence number, so a client at `min_retained_seq`
///   has already seen every pruned row and can safely replay `seq > min_retained_seq`).
#[must_use]
pub fn plan_sync(
    since: SyncCursor,
    head_seq: SyncCursor,
    min_retained_seq: SyncCursor,
    requested_rooms: &[RoomId],
    requested_limit: Option<usize>,
) -> SyncPlan {
    let rooms = normalize_room_list(requested_rooms);
    let limit = clamp_sync_limit(requested_limit);
    if since.is_zero() {
        return SyncPlan::Bootstrap { rooms, limit };
    }
    if since > head_seq {
        return SyncPlan::ResetRequired {
            reason: ResetReason::CursorAhead,
            rooms,
            limit,
        };
    }
    if since < min_retained_seq {
        return SyncPlan::ResetRequired {
            reason: ResetReason::CursorPruned,
            rooms,
            limit,
        };
    }
    SyncPlan::Delta {
        since,
        rooms,
        limit,
    }
}

/// Truncates a `limit + 1` fetch result to at most `limit` items and reports whether more remain.
#[must_use]
pub fn slice_change_page<T>(mut items: Vec<T>, limit: usize) -> (Vec<T>, bool) {
    let cap = limit.max(1);
    let has_more = items.len() > cap;
    if has_more {
        items.truncate(cap);
    }
    (items, has_more)
}

/// Retention bounds for pruning the server's `sync_changes` log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Maximum number of change-log rows kept.
    pub max_rows: u64,
    /// Maximum age in milliseconds before rows are eligible for pruning.
    pub max_age_ms: i64,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            max_rows: SYNC_RETENTION_MAX_ROWS,
            max_age_ms: SYNC_RETENTION_MAX_AGE_MS,
        }
    }
}

/// Output of [`plan_retention_prune`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrunePlan {
    /// Highest `seq` to delete (`DELETE FROM sync_changes WHERE seq <= ?`), if any.
    pub prune_through_seq: Option<u64>,
    /// Monotonic new `sync_metadata.min_retained_seq` floor.
    pub next_min_retained_seq: u64,
}

/// Combines the row-cap cutoff and age cutoff into a monotonic prune plan.
///
/// Both cutoffs represent the highest `seq` eligible for deletion under each rule.
/// The higher cutoff wins so neither the hard row cap nor the max-age bound is exceeded, and
/// `next_min_retained_seq` never decreases.
#[must_use]
pub fn plan_retention_prune(
    current_min_retained_seq: u64,
    oldest_by_row_cap_cutoff: Option<u64>,
    oldest_by_age_cutoff: Option<u64>,
) -> PrunePlan {
    let cutoff = match (oldest_by_row_cap_cutoff, oldest_by_age_cutoff) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let next_min_retained_seq = cutoff.map_or(current_min_retained_seq, |seq| {
        current_min_retained_seq.max(seq)
    });
    PrunePlan {
        prune_through_seq: cutoff.filter(|seq| *seq > 0),
        next_min_retained_seq,
    }
}

/// Decision produced by [`SseGapCoalescer`] for an incoming event or timer tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SseGapDecision {
    /// Event is contiguous (`seq == applied + 1`) and may be applied immediately.
    Apply,
    /// Event was already applied (`seq <= applied`) and should be ignored idempotently.
    IgnoreDuplicate,
    /// A gap (`seq > applied + 1`) was detected; schedule a single coalesced resync at `due_at_ms`.
    ScheduleResync {
        /// Cursor to pass to `GET /api/sync?since=`.
        since: SyncCursor,
        /// Monotonic caller-supplied millisecond deadline for the resync.
        due_at_ms: u64,
    },
    /// Grace window elapsed with the gap still open; trigger `GET /api/sync?since=`.
    ResyncDue {
        /// Cursor to pass to `GET /api/sync?since=`.
        since: SyncCursor,
    },
}

/// Pure deterministic SSE sequence tracker and reorder-gap coalescer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseGapCoalescer {
    applied_seq: u64,
    grace_ms: u64,
    pending_since: Option<u64>,
    pending_due_at_ms: Option<u64>,
    highest_seen_gap_seq: Option<u64>,
}

impl SseGapCoalescer {
    /// Creates a coalescer starting from `initial_seq` with `grace_ms` reorder tolerance.
    #[must_use]
    pub const fn new(initial_seq: SyncCursor, grace_ms: u64) -> Self {
        Self {
            applied_seq: initial_seq.get(),
            grace_ms,
            pending_since: None,
            pending_due_at_ms: None,
            highest_seen_gap_seq: None,
        }
    }

    /// Last contiguous sequence number applied locally.
    #[must_use]
    pub const fn applied_seq(&self) -> SyncCursor {
        SyncCursor::new(self.applied_seq)
    }

    /// Pending resync deadline, if a gap is currently waiting out the grace window.
    #[must_use]
    pub const fn pending_due_at_ms(&self) -> Option<u64> {
        self.pending_due_at_ms
    }

    /// Processes an incoming SSE event carrying `seq` at caller clock instant `now_ms`.
    pub fn on_event(&mut self, seq: SyncCursor, now_ms: u64) -> SseGapDecision {
        let incoming = seq.get();
        if incoming <= self.applied_seq {
            return SseGapDecision::IgnoreDuplicate;
        }
        if incoming == self.applied_seq.saturating_add(1) {
            self.applied_seq = incoming;
            if self
                .highest_seen_gap_seq
                .is_some_and(|gap| self.applied_seq >= gap)
            {
                self.pending_since = None;
                self.pending_due_at_ms = None;
                self.highest_seen_gap_seq = None;
            }
            return SseGapDecision::Apply;
        }
        self.highest_seen_gap_seq = Some(
            self.highest_seen_gap_seq
                .map_or(incoming, |prev| prev.max(incoming)),
        );
        let since = *self.pending_since.get_or_insert(self.applied_seq);
        let due_at_ms = *self
            .pending_due_at_ms
            .get_or_insert_with(|| now_ms.saturating_add(self.grace_ms));
        SseGapDecision::ScheduleResync {
            since: SyncCursor::new(since),
            due_at_ms,
        }
    }

    /// Checks whether the coalesced gap grace window has elapsed at `now_ms`.
    pub fn on_tick(&mut self, now_ms: u64) -> Option<SseGapDecision> {
        let due = self.pending_due_at_ms?;
        if now_ms < due {
            return None;
        }
        let since = self.pending_since.unwrap_or(self.applied_seq);
        self.pending_since = None;
        self.pending_due_at_ms = None;
        self.highest_seen_gap_seq = None;
        Some(SseGapDecision::ResyncDue {
            since: SyncCursor::new(since),
        })
    }

    /// Advances the tracker after a completed delta sync response at `synced_seq`.
    pub fn on_synced(&mut self, synced_seq: SyncCursor) {
        if synced_seq.get() >= self.applied_seq {
            self.applied_seq = synced_seq.get();
            self.pending_since = None;
            self.pending_due_at_ms = None;
            self.highest_seen_gap_seq = None;
        }
    }
}

/// Evaluates whether a chat message in `room_id` with `(message_id, created_at)` is visible under
/// `scope` (fail-closed).
#[must_use]
pub fn is_message_visible_in_scope(
    scope: &ReadableScope,
    room_id: RoomId,
    room_space: Option<SpaceId>,
    message_id: MessageId,
    created_at: Timestamp,
) -> bool {
    match scope {
        ReadableScope::Denied => false,
        ReadableScope::GuestRoom { room, cutoff, .. } => {
            if room_id != *room {
                return false;
            }
            cutoff_allows(*cutoff, message_id, created_at)
        }
        ReadableScope::Space { space, room_cutoff } => {
            if room_space.is_some_and(|s| s != *space) {
                return false;
            }
            match room_cutoff {
                Some((cutoff_room, cutoff)) if *cutoff_room == room_id => {
                    cutoff_allows(Some(*cutoff), message_id, created_at)
                }
                _ => true,
            }
        }
    }
}

/// Helper applying [`effective_history_cutoff`] for a single member's join metadata.
#[must_use]
pub fn message_visible_for_member(
    share_past_messages: bool,
    history_cutoff_message_id: Option<MessageId>,
    joined_at: Timestamp,
    message_id: MessageId,
    created_at: Timestamp,
) -> bool {
    let cutoff =
        effective_history_cutoff(share_past_messages, history_cutoff_message_id, joined_at);
    cutoff_allows(cutoff, message_id, created_at)
}

fn cutoff_allows(
    cutoff: Option<HistoryCutoff>,
    message_id: MessageId,
    created_at: Timestamp,
) -> bool {
    match cutoff {
        None => true,
        Some(HistoryCutoff::AfterMessage(id)) => message_id.get() > id.get(),
        Some(HistoryCutoff::AtOrAfterTimestamp(ts)) => {
            created_at.as_nanosecond() >= ts.as_nanosecond()
        }
    }
}

/// Evaluates whether a `sync_changes` entry is visible under `scope` BEFORE entity hydration or
/// serialization (fail-closed).
///
/// For `SyncEntityKind::Message` upserts under a cutoff, `message_meta` MUST be provided; when
/// absent the predicate fails closed (`false`).
#[must_use]
pub fn is_change_visible_in_scope(
    scope: &ReadableScope,
    change: &SyncChangeMeta,
    message_meta: Option<(MessageId, Timestamp)>,
) -> bool {
    match scope {
        ReadableScope::Denied => false,
        ReadableScope::GuestRoom { room, cutoff, .. } => {
            if change.room_id != Some(*room) {
                return false;
            }
            match change.entity_kind {
                SyncEntityKind::Message if change.op == SyncOp::Upsert => match message_meta {
                    Some((id, ts)) => cutoff_allows(*cutoff, id, ts),
                    None => cutoff.is_none(),
                },
                SyncEntityKind::Space => false,
                SyncEntityKind::Room
                | SyncEntityKind::Agent
                | SyncEntityKind::RoomMember
                | SyncEntityKind::Message
                | SyncEntityKind::Thread
                | SyncEntityKind::Approval
                | SyncEntityKind::EntityCache => true,
            }
        }
        ReadableScope::Space { space, room_cutoff } => {
            let space_allowed = match change.space_id {
                Some(s) => s == *space,
                None => change.room_id.is_none() && change.entity_kind == SyncEntityKind::Approval,
            };
            if !space_allowed {
                return false;
            }
            if change.entity_kind == SyncEntityKind::Message
                && change.op == SyncOp::Upsert
                && let Some((cutoff_room, cutoff)) = room_cutoff
                && change.room_id == Some(*cutoff_room)
            {
                return match message_meta {
                    Some((id, ts)) => cutoff_allows(Some(*cutoff), id, ts),
                    None => false,
                };
            }
            true
        }
    }
}

/// Filters a batch of change metadata rows strictly through `scope` before hydration.
#[must_use]
pub fn filter_changes_for_scope<'a>(
    scope: &ReadableScope,
    changes: &'a [SyncChangeMeta],
    mut message_meta: impl FnMut(&SyncChangeMeta) -> Option<(MessageId, Timestamp)>,
) -> Vec<&'a SyncChangeMeta> {
    changes
        .iter()
        .filter(|change| {
            let meta = if change.entity_kind == SyncEntityKind::Message {
                message_meta(change)
            } else {
                None
            };
            is_change_visible_in_scope(scope, change, meta)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::agents::AgentId;
    use crate::memory::recall::{ActorRoomMembership, compute_readable_scope};

    use super::*;

    fn ts(sec: i64) -> Timestamp {
        Timestamp::from_second(sec).unwrap()
    }

    fn change(
        seq: u64,
        kind: SyncEntityKind,
        entity_id: &str,
        room_id: Option<i64>,
        space_id: Option<i64>,
        op: SyncOp,
    ) -> SyncChangeMeta {
        SyncChangeMeta {
            seq: SyncCursor::new(seq),
            entity_kind: kind,
            entity_id: entity_id.to_owned(),
            room_id: room_id.map(RoomId::new),
            space_id: space_id.map(SpaceId::new),
            op,
            created_at: ts(1_800_000_000),
        }
    }

    #[test]
    fn sync_entity_kind_and_op_round_trip() {
        for (kind, wire) in [
            (SyncEntityKind::Space, "space"),
            (SyncEntityKind::Room, "room"),
            (SyncEntityKind::Agent, "agent"),
            (SyncEntityKind::RoomMember, "room_member"),
            (SyncEntityKind::Message, "message"),
            (SyncEntityKind::Thread, "thread"),
            (SyncEntityKind::Approval, "approval"),
            (SyncEntityKind::EntityCache, "entity_cache"),
        ] {
            assert_eq!(kind.as_str(), wire);
            assert_eq!(SyncEntityKind::parse(wire), Some(kind));
        }
        assert_eq!(SyncEntityKind::parse("unknown"), None);
        assert_eq!(SyncOp::parse("upsert"), Some(SyncOp::Upsert));
        assert_eq!(SyncOp::parse("delete"), Some(SyncOp::Delete));
        assert_eq!(SyncOp::parse("merge"), None);
    }

    #[test]
    fn plan_sync_handles_bootstrap_delta_pruned_and_ahead() {
        let rooms = [RoomId::new(2), RoomId::new(1), RoomId::new(2)];
        assert_eq!(
            plan_sync(
                SyncCursor::ZERO,
                SyncCursor::new(100),
                SyncCursor::new(10),
                &rooms,
                None
            ),
            SyncPlan::Bootstrap {
                rooms: vec![RoomId::new(2), RoomId::new(1)],
                limit: DEFAULT_SYNC_LIMIT,
            }
        );

        assert_eq!(
            plan_sync(
                SyncCursor::new(10),
                SyncCursor::new(100),
                SyncCursor::new(10),
                &rooms,
                Some(5_000)
            ),
            SyncPlan::Delta {
                since: SyncCursor::new(10),
                rooms: vec![RoomId::new(2), RoomId::new(1)],
                limit: MAX_SYNC_LIMIT,
            }
        );

        assert_eq!(
            plan_sync(
                SyncCursor::new(100),
                SyncCursor::new(100),
                SyncCursor::new(10),
                &[],
                Some(0)
            ),
            SyncPlan::Delta {
                since: SyncCursor::new(100),
                rooms: Vec::new(),
                limit: 1,
            }
        );

        assert_eq!(
            plan_sync(
                SyncCursor::new(9),
                SyncCursor::new(100),
                SyncCursor::new(10),
                &[],
                Some(50)
            ),
            SyncPlan::ResetRequired {
                reason: ResetReason::CursorPruned,
                rooms: Vec::new(),
                limit: 50,
            }
        );

        assert_eq!(
            plan_sync(
                SyncCursor::new(101),
                SyncCursor::new(100),
                SyncCursor::new(10),
                &[],
                Some(50)
            ),
            SyncPlan::ResetRequired {
                reason: ResetReason::CursorAhead,
                rooms: Vec::new(),
                limit: 50,
            }
        );
    }

    #[test]
    fn room_list_cap_and_pagination_slicing() {
        let many: Vec<RoomId> = (1..=80).map(RoomId::new).collect();
        let normalized = normalize_room_list(&many);
        assert_eq!(normalized.len(), MAX_SYNC_ROOMS);
        assert_eq!(normalized[0], RoomId::new(1));
        assert_eq!(
            normalized[MAX_SYNC_ROOMS - 1],
            RoomId::new(i64::try_from(MAX_SYNC_ROOMS).unwrap())
        );

        let (page, has_more) = slice_change_page(vec![1, 2, 3], 2);
        assert_eq!(page, vec![1, 2]);
        assert!(has_more);

        let (page, has_more) = slice_change_page(vec![1, 2], 2);
        assert_eq!(page, vec![1, 2]);
        assert!(!has_more);

        let (page, has_more) = slice_change_page(Vec::<i32>::new(), 2);
        assert_eq!(page, Vec::<i32>::new());
        assert!(!has_more);
    }

    #[test]
    fn retention_prune_plan_takes_max_cutoff_monotonically() {
        let policy = RetentionPolicy::default();
        assert_eq!(policy.max_rows, 50_000);
        assert_eq!(policy.max_age_ms, 14 * 24 * 60 * 60 * 1_000);

        assert_eq!(
            plan_retention_prune(5, None, None),
            PrunePlan {
                prune_through_seq: None,
                next_min_retained_seq: 5,
            }
        );
        assert_eq!(
            plan_retention_prune(5, Some(12), Some(8)),
            PrunePlan {
                prune_through_seq: Some(12),
                next_min_retained_seq: 12,
            }
        );
        assert_eq!(
            plan_retention_prune(20, Some(10), Some(15)),
            PrunePlan {
                prune_through_seq: Some(15),
                next_min_retained_seq: 20,
            }
        );
    }

    #[test]
    fn sse_gap_coalescer_handles_duplicates_reorder_and_coalesced_resync() {
        let mut coalescer = SseGapCoalescer::new(SyncCursor::new(10), SSE_GAP_GRACE_MS);
        assert_eq!(
            coalescer.on_event(SyncCursor::new(10), 0),
            SseGapDecision::IgnoreDuplicate
        );
        assert_eq!(
            coalescer.on_event(SyncCursor::new(9), 0),
            SseGapDecision::IgnoreDuplicate
        );
        assert_eq!(
            coalescer.on_event(SyncCursor::new(11), 50),
            SseGapDecision::Apply
        );
        assert_eq!(coalescer.applied_seq(), SyncCursor::new(11));

        assert_eq!(
            coalescer.on_event(SyncCursor::new(13), 100),
            SseGapDecision::ScheduleResync {
                since: SyncCursor::new(11),
                due_at_ms: 350,
            }
        );
        // Further gap events coalesce onto the original deadline.
        assert_eq!(
            coalescer.on_event(SyncCursor::new(14), 200),
            SseGapDecision::ScheduleResync {
                since: SyncCursor::new(11),
                due_at_ms: 350,
            }
        );
        assert_eq!(coalescer.on_tick(349), None);
        assert_eq!(
            coalescer.on_tick(350),
            Some(SseGapDecision::ResyncDue {
                since: SyncCursor::new(11),
            })
        );
        assert_eq!(coalescer.on_tick(400), None);

        // Out-of-order fill clears a pending gap if contiguous event arrives in time.
        assert_eq!(
            coalescer.on_event(SyncCursor::new(13), 500),
            SseGapDecision::ScheduleResync {
                since: SyncCursor::new(11),
                due_at_ms: 750,
            }
        );
        assert_eq!(
            coalescer.on_event(SyncCursor::new(12), 520),
            SseGapDecision::Apply
        );
        assert_eq!(
            coalescer.on_event(SyncCursor::new(13), 530),
            SseGapDecision::Apply
        );
        assert_eq!(coalescer.pending_due_at_ms(), None);

        coalescer.on_synced(SyncCursor::new(20));
        assert_eq!(coalescer.applied_seq(), SyncCursor::new(20));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies denied, guest cutoff, metadata fail-closed, sibling, space, and member scope cases together"
    )]
    fn readable_scope_filters_deltas_and_messages_fail_closed() {
        let denied = compute_readable_scope(&ActorRoomMembership::NotMember);
        let msg_in_14 = change(
            1,
            SyncEntityKind::Message,
            "100",
            Some(14),
            Some(1),
            SyncOp::Upsert,
        );
        assert!(!is_change_visible_in_scope(
            &denied,
            &msg_in_14,
            Some((MessageId::new(100), ts(200)))
        ));
        assert!(!is_message_visible_in_scope(
            &denied,
            RoomId::new(14),
            Some(SpaceId::new(1)),
            MessageId::new(100),
            ts(200)
        ));

        let guest = compute_readable_scope(&ActorRoomMembership::Guest {
            agent_id: AgentId::parse("helper").unwrap(),
            room: RoomId::new(14),
            share_past_messages: false,
            history_cutoff_message_id: Some(MessageId::new(50)),
            joined_at: ts(100),
        });
        assert!(!is_change_visible_in_scope(
            &guest,
            &msg_in_14,
            Some((MessageId::new(50), ts(200)))
        ));
        assert!(is_change_visible_in_scope(
            &guest,
            &msg_in_14,
            Some((MessageId::new(51), ts(200)))
        ));
        // Missing message metadata under a cutoff fails closed.
        assert!(!is_change_visible_in_scope(&guest, &msg_in_14, None));
        // Sibling room and Space metadata are never visible to a guest.
        let sibling = change(
            2,
            SyncEntityKind::Message,
            "101",
            Some(15),
            Some(1),
            SyncOp::Upsert,
        );
        let space_ev = change(3, SyncEntityKind::Space, "1", None, Some(1), SyncOp::Upsert);
        let roster_ev = change(
            4,
            SyncEntityKind::RoomMember,
            "14:helper",
            Some(14),
            Some(1),
            SyncOp::Delete,
        );
        assert!(!is_change_visible_in_scope(
            &guest,
            &sibling,
            Some((MessageId::new(101), ts(200)))
        ));
        assert!(!is_change_visible_in_scope(&guest, &space_ev, None));
        assert!(is_change_visible_in_scope(&guest, &roster_ev, None));

        // Fallback timestamp cutoff when no cutoff message id was captured.
        let guest_ts = compute_readable_scope(&ActorRoomMembership::Guest {
            agent_id: AgentId::parse("helper").unwrap(),
            room: RoomId::new(14),
            share_past_messages: false,
            history_cutoff_message_id: None,
            joined_at: ts(100),
        });
        assert!(!is_message_visible_in_scope(
            &guest_ts,
            RoomId::new(14),
            Some(SpaceId::new(1)),
            MessageId::new(99),
            ts(99)
        ));
        assert!(is_message_visible_in_scope(
            &guest_ts,
            RoomId::new(14),
            Some(SpaceId::new(1)),
            MessageId::new(99),
            ts(100)
        ));
        assert!(!message_visible_for_member(
            false,
            Some(MessageId::new(50)),
            ts(100),
            MessageId::new(49),
            ts(500)
        ));
        assert!(message_visible_for_member(
            true,
            Some(MessageId::new(50)),
            ts(100),
            MessageId::new(1),
            ts(1)
        ));

        // Same-Space member cutoff applies only inside cutoff_room.
        let member = compute_readable_scope(&ActorRoomMembership::Member {
            agent_id: AgentId::parse("alpha").unwrap(),
            room: RoomId::new(14),
            room_space: SpaceId::new(2),
            share_past_messages: false,
            history_cutoff_message_id: Some(MessageId::new(50)),
            joined_at: ts(100),
        });
        let m_s2_r14 = change(
            5,
            SyncEntityKind::Message,
            "40",
            Some(14),
            Some(2),
            SyncOp::Upsert,
        );
        let m_s2_r15 = change(
            6,
            SyncEntityKind::Message,
            "40",
            Some(15),
            Some(2),
            SyncOp::Upsert,
        );
        let m_s1_r1 = change(
            7,
            SyncEntityKind::Message,
            "99",
            Some(1),
            Some(1),
            SyncOp::Upsert,
        );
        let batch = [m_s2_r14, m_s2_r15, m_s1_r1];
        let kept = filter_changes_for_scope(&member, &batch, |c| {
            Some((MessageId::new(c.entity_id.parse().unwrap()), ts(200)))
        });
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].seq, SyncCursor::new(6));
    }

    #[test]
    fn bootstrap_clamp_helpers_bound_stage_one_and_full_requests() {
        assert_eq!(clamp_bootstrap_rooms(None), MAX_SYNC_ROOMS);
        assert_eq!(clamp_bootstrap_rooms(Some(0)), 0);
        assert_eq!(clamp_bootstrap_rooms(Some(1)), 1);
        assert_eq!(
            clamp_bootstrap_rooms(Some(MAX_SYNC_ROOMS + 50)),
            MAX_SYNC_ROOMS
        );

        assert_eq!(
            clamp_bootstrap_messages_per_room(None),
            DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM
        );
        assert_eq!(clamp_bootstrap_messages_per_room(Some(0)), 0);
        assert_eq!(clamp_bootstrap_messages_per_room(Some(20)), 20);
        assert_eq!(
            clamp_bootstrap_messages_per_room(Some(DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM + 20)),
            DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM
        );
    }
}
