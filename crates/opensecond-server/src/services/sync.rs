//! Delta sync service (`GET /api/sync`), fail-closed `ReadableScope` projection, typed SSE `v=5`
//! entity event hub (`GET /api/live?v=5&scope=home`), and periodic `sync_changes` pruning.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::Write as _;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

use axum::body::Bytes;
use axum::response::sse::Event;
use flate2::Compression;
use flate2::write::GzEncoder;
use jiff::Timestamp;
use opensecond_api::agents::AgentRow;
use opensecond_api::approvals::Approval;
use opensecond_api::canonical_threads::{ThreadListQuery, ThreadSummary};
use opensecond_api::chat::ChatMessage;
use opensecond_api::ids::ConfiguredAgentId;
use opensecond_api::live::{
    CompressedSseFrame, MESSAGE_EVENT, SSE_COMPRESS_MIN_BYTES, SseCompressMode, ZSTD_FRAME_EVENT,
};
use opensecond_api::room_context::RoomContextUsage;
use opensecond_api::room_notifications::RoomNotificationPrefs as ApiRoomNotificationPrefs;
use opensecond_api::rooms::RoomRow;
use opensecond_api::scopes::GroupMemberView;
use opensecond_api::spaces::SpaceView;
use opensecond_api::sync::{
    AGENT_UPDATED_EVENT, APPROVAL_UPDATED_EVENT, AgentUpdatedEvent, ApprovalUpdatedEvent,
    GROUP_INFO_UPDATED_EVENT, GroupInfoUpdatedEvent, ROOM_UPDATED_EVENT, RoomUpdatedEvent,
    SPACE_UPDATED_EVENT, SpaceUpdatedEvent, SyncAgentSummary, SyncEntityEntry,
    SyncEntityKind as ApiSyncEntityKind, SyncGroupMemberSummary, SyncGroupSummary, SyncMessage,
    SyncResponse, SyncRoomMember, SyncTombstone, THREAD_UPDATED_EVENT, ThreadUpdatedEvent,
};
use opensecond_api::tasks::ProjectStatus;
use opensecond_core::agents::AgentId;
use opensecond_core::memory::recall::ReadableScope;
use opensecond_core::message::{Author, Message, preview};
use opensecond_core::room::Room;
use opensecond_core::space::Space;
use opensecond_core::sync::{
    DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM, MAX_SYNC_ROOMS, RetentionPolicy, SyncCursor,
    SyncEntityKind, SyncOp, SyncPlan, clamp_bootstrap_messages_per_room, clamp_bootstrap_rooms,
    is_change_visible_in_scope, is_message_visible_in_scope, plan_sync, slice_change_page,
};
use opensecond_core::{ApprovalId, Clock, MessageId, RoomId, SpaceId};
use opensecond_db::{Database, DbError, StoredSyncChange, SyncChangeStore};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::app::{AppState, Inner};
use crate::convert::{message_to_api, room_to_api, timestamp_to_api};
use crate::services::chat::{chat_lines, one_line};
use crate::services::room_notifications::prefs_to_api;
use crate::services::scopes::ScopeSnapshot;

/// Interval between periodic `sync_changes` retention prune sweeps.
pub const SYNC_PRUNE_EVERY: Duration = Duration::from_hours(1);

/// Broadcast capacity for live typed SSE `v=5` entity events.
const SYNC_EVENTS_CAPACITY: usize = 256;

/// Maximum preview characters for `RoomRow::last`.
const ROOM_LAST_PREVIEW_CHARS: usize = 120;

/// Maximum rows hydrated in a single SSE `Last-Event-ID` replay window.
const SSE_REPLAY_LIMIT: usize = 500;

/// Maximum serialized sync envelopes cached in memory for repeat/pre-compressed hits.
const SYNC_CACHE_MAX_ENTRIES: usize = 64;

/// Minimum raw payload size (bytes) eligible for cached `zstd`/`gzip` pre-compression.
const SYNC_PRECOMPRESS_MIN_BYTES: usize = 1024;

/// Minimum raw payload size (bytes) eligible for cached static Zstd dictionary compression.
const SYNC_DICT_PRECOMPRESS_MIN_BYTES: usize = 256;

/// Maximum preview characters for `SyncGroupSummary::brief_preview`.
const GROUP_BRIEF_PREVIEW_CHARS: usize = 160;

/// Cached serialized `GET /api/sync` response with lazy `zstd`/`gzip`/dictionary variants.
#[derive(Debug)]
pub struct CachedSyncBody {
    /// Weak `ETag` header value.
    pub etag: String,
    /// Raw JSON payload bytes.
    pub body: Bytes,
    gzip: OnceLock<Option<Bytes>>,
    zstd: OnceLock<Option<Bytes>>,
    zstd_dict_v1: OnceLock<Option<Bytes>>,
}

impl CachedSyncBody {
    #[must_use]
    fn new(etag: String, body: Bytes) -> Self {
        Self {
            etag,
            body,
            gzip: OnceLock::new(),
            zstd: OnceLock::new(),
            zstd_dict_v1: OnceLock::new(),
        }
    }

    /// Returns cached gzip-compressed bytes when `body` meets the pre-compression threshold.
    #[must_use]
    pub fn gzip_bytes(&self) -> Option<Bytes> {
        self.gzip
            .get_or_init(|| {
                if self.body.len() < SYNC_PRECOMPRESS_MIN_BYTES {
                    return None;
                }
                let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
                encoder.write_all(&self.body).ok()?;
                let compressed = encoder.finish().ok()?;
                (compressed.len() < self.body.len()).then(|| Bytes::from(compressed))
            })
            .clone()
    }

    /// Returns cached zstd-compressed bytes when `body` meets the pre-compression threshold.
    #[must_use]
    pub fn zstd_bytes(&self) -> Option<Bytes> {
        self.zstd
            .get_or_init(|| {
                if self.body.len() < SYNC_PRECOMPRESS_MIN_BYTES {
                    return None;
                }
                let compressed = zstd::bulk::compress(&self.body, 3).ok()?;
                (compressed.len() < self.body.len()).then(|| Bytes::from(compressed))
            })
            .clone()
    }

    /// Returns cached `v1` dictionary-compressed Zstd bytes when `body` meets the dictionary
    /// threshold and compresses smaller than raw JSON.
    #[must_use]
    pub fn zstd_dict_v1_bytes(&self) -> Option<Bytes> {
        self.zstd_dict_v1
            .get_or_init(|| {
                if self.body.len() < SYNC_DICT_PRECOMPRESS_MIN_BYTES {
                    return None;
                }
                let compressed = crate::services::sync_dict::compress_with_dict_v1(&self.body)?;
                (compressed.len() < self.body.len()).then(|| Bytes::from(compressed))
            })
            .clone()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SyncCacheKey {
    scope: String,
    schema_epoch: String,
    since: u64,
    requested_rooms: Vec<RoomId>,
    limit: usize,
    rooms_limit: usize,
    messages_per_room: usize,
    include_summaries: bool,
    head_seq: u64,
}

#[derive(Debug, Default)]
struct SyncResponseCache {
    order: VecDeque<SyncCacheKey>,
    entries: HashMap<SyncCacheKey, Arc<CachedSyncBody>>,
}

impl SyncResponseCache {
    fn get(&self, key: &SyncCacheKey) -> Option<Arc<CachedSyncBody>> {
        self.entries.get(key).cloned()
    }

    fn insert(&mut self, key: SyncCacheKey, value: Arc<CachedSyncBody>) {
        if let std::collections::hash_map::Entry::Occupied(mut entry) =
            self.entries.entry(key.clone())
        {
            entry.insert(value);
            return;
        }
        while self.order.len() >= SYNC_CACHE_MAX_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }
}

/// Authorization and visibility scope applied before hydrating or serializing sync payloads.
#[derive(Clone, Debug)]
pub enum SyncAccessScope {
    /// Paired owner device without narrowing agent scope.
    OwnerWorkspace,
    /// Narrowed to an agent's fail-closed `ReadableScope` across rooms and home Space.
    Scoped {
        /// Target agent id.
        agent: AgentId,
        /// Agent's home Space, when configured and enabled.
        home_space: Option<SpaceId>,
        /// Per-room computed `ReadableScope` (rooms absent or `Denied` fail closed).
        room_scopes: BTreeMap<RoomId, ReadableScope>,
    },
}

impl SyncAccessScope {
    /// Distinct cache-key suffix ensuring owner and agent-scoped `ETags` never collide.
    #[must_use]
    pub fn etag_scope_key(&self) -> String {
        match self {
            Self::OwnerWorkspace => "owner".to_owned(),
            Self::Scoped { agent, .. } => format!("agent:{}", agent.as_str()),
        }
    }

    /// Whether `room` is readable at all under this scope.
    #[must_use]
    pub fn allows_room(&self, room: RoomId) -> bool {
        match self {
            Self::OwnerWorkspace => true,
            Self::Scoped { room_scopes, .. } => {
                matches!(
                    room_scopes.get(&room),
                    Some(ReadableScope::GuestRoom { .. } | ReadableScope::Space { .. })
                )
            }
        }
    }

    /// Whether `space` is visible under this scope.
    #[must_use]
    pub fn allows_space(&self, space: SpaceId) -> bool {
        match self {
            Self::OwnerWorkspace => true,
            Self::Scoped { home_space, .. } => *home_space == Some(space),
        }
    }

    /// Whether a message in `room` is visible under this scope and its history cutoff.
    #[must_use]
    pub fn allows_message(
        &self,
        room: RoomId,
        message_id: MessageId,
        created_at: Timestamp,
    ) -> bool {
        match self {
            Self::OwnerWorkspace => true,
            Self::Scoped { room_scopes, .. } => match room_scopes.get(&room) {
                Some(scope) => {
                    is_message_visible_in_scope(scope, room, None, message_id, created_at)
                }
                None => false,
            },
        }
    }

    /// Whether a `sync_changes` entry is visible under this scope BEFORE entity hydration.
    #[must_use]
    pub fn allows_change(
        &self,
        change: &StoredSyncChange,
        message_meta: Option<(MessageId, Timestamp)>,
    ) -> bool {
        match self {
            Self::OwnerWorkspace => true,
            Self::Scoped {
                agent,
                home_space,
                room_scopes,
            } => {
                if let Some(room) = change.room_id {
                    let Some(scope) = room_scopes.get(&room) else {
                        return false;
                    };
                    return is_change_visible_in_scope(scope, &change.meta(), message_meta);
                }
                match change.entity_kind {
                    SyncEntityKind::Agent => {
                        change.entity_id == agent.as_str()
                            || (change.space_id.is_some() && change.space_id == *home_space)
                    }
                    SyncEntityKind::Space | SyncEntityKind::Approval => {
                        change.space_id.is_some() && change.space_id == *home_space
                    }
                    SyncEntityKind::Room
                    | SyncEntityKind::RoomMember
                    | SyncEntityKind::Message
                    | SyncEntityKind::Thread
                    | SyncEntityKind::EntityCache => false,
                }
            }
        }
    }
}

/// Errors resolving a caller's [`SyncAccessScope`] or building a sync envelope.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SyncServiceError {
    /// The supplied `asAgent` query parameter was malformed.
    #[error("{0}")]
    InvalidAgent(String),
    /// The requested agent or room scope is denied (fail-closed).
    #[error("{0}")]
    Denied(String),
    /// Storage failed while reading or pruning sync state.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Typed live entity event broadcast on SSE `v=5` streams (`scope=home` and room-scoped replay).
#[derive(Clone, Debug)]
pub enum SyncLiveEvent {
    /// Committed chat message with monotonic `sync_changes.seq` and visibility metadata.
    ChatMessage {
        /// Monotonic sequence number.
        seq: u64,
        /// Owning room id.
        room_id: RoomId,
        /// Owning Space id, when known.
        space_id: Option<SpaceId>,
        /// Committed message id (used for history-cutoff enforcement).
        message_id: MessageId,
        /// Message creation timestamp (used for history-cutoff enforcement).
        created_at: Timestamp,
        /// Active turn id, when attached to a running turn.
        turn: Option<u64>,
        /// Speaking agent id, when attributed to an agent.
        agent_id: Option<String>,
        /// Speaking agent display name, when known.
        agent_name: Option<String>,
        /// Optional optimistic client idempotency key.
        client_id: Option<String>,
        /// Whether authored by a cross-Space or bounded-thread Guest.
        is_guest_authored: bool,
        /// Full serialized chat message body.
        message: Box<ChatMessage>,
    },
    /// Agent Info create, update, or deletion.
    AgentUpdated {
        /// Owning Space id, when known.
        space_id: Option<SpaceId>,
        /// Wire event payload.
        payload: Box<AgentUpdatedEvent>,
    },
    /// Room create, update, archive, restore, or deletion.
    RoomUpdated {
        /// Owning Space id, when known.
        space_id: Option<SpaceId>,
        /// Wire event payload.
        payload: Box<RoomUpdatedEvent>,
    },
    /// Group Info roster, mode, brief, or lead mutation.
    GroupInfoUpdated {
        /// Owning Space id, when known.
        space_id: Option<SpaceId>,
        /// Wire event payload.
        payload: Box<GroupInfoUpdatedEvent>,
    },
    /// Canonical Thread summary create, update, or deletion.
    ThreadUpdated {
        /// Owning Space id, when known.
        space_id: Option<SpaceId>,
        /// Wire event payload.
        payload: Box<ThreadUpdatedEvent>,
    },
    /// Approval create, update, or deletion.
    ApprovalUpdated {
        /// Owning Space id, when known.
        space_id: Option<SpaceId>,
        /// Wire event payload.
        payload: Box<ApprovalUpdatedEvent>,
    },
    /// Space create, update, or deletion.
    SpaceUpdated {
        /// Wire event payload.
        payload: Box<SpaceUpdatedEvent>,
    },
}

impl SyncLiveEvent {
    /// Returns this event's monotonic `sync_changes.seq`.
    #[must_use]
    pub const fn seq(&self) -> u64 {
        match self {
            Self::ChatMessage { seq, .. } => *seq,
            Self::AgentUpdated { payload, .. } => payload.seq,
            Self::RoomUpdated { payload, .. } => payload.seq,
            Self::GroupInfoUpdated { payload, .. } => payload.seq,
            Self::ThreadUpdated { payload, .. } => payload.seq,
            Self::ApprovalUpdated { payload, .. } => payload.seq,
            Self::SpaceUpdated { payload } => payload.seq,
        }
    }

    /// Returns the room id associated with this event, if room-scoped.
    #[must_use]
    pub const fn room_id(&self) -> Option<RoomId> {
        match self {
            Self::ChatMessage { room_id, .. } => Some(*room_id),
            Self::RoomUpdated { payload, .. } => Some(RoomId::new(payload.room_id.get())),
            Self::GroupInfoUpdated { payload, .. } => Some(RoomId::new(payload.room_id.get())),
            Self::ThreadUpdated { payload, .. } => Some(RoomId::new(payload.thread_id.get())),
            Self::AgentUpdated { .. }
            | Self::ApprovalUpdated { .. }
            | Self::SpaceUpdated { .. } => None,
        }
    }

    /// Whether this event is a `chat_message` frame.
    #[must_use]
    pub const fn is_chat_message(&self) -> bool {
        matches!(self, Self::ChatMessage { .. })
    }

    /// Fail-closed visibility check evaluated BEFORE serializing this event to SSE JSON.
    #[must_use]
    pub fn visible_in(&self, scope: &SyncAccessScope) -> bool {
        match scope {
            SyncAccessScope::OwnerWorkspace => true,
            SyncAccessScope::Scoped {
                agent, home_space, ..
            } => match self {
                Self::ChatMessage {
                    room_id,
                    message_id,
                    created_at,
                    ..
                } => scope.allows_message(*room_id, *message_id, *created_at),
                Self::RoomUpdated { payload, .. } => {
                    scope.allows_room(RoomId::new(payload.room_id.get()))
                }
                Self::GroupInfoUpdated { payload, .. } => {
                    scope.allows_room(RoomId::new(payload.room_id.get()))
                }
                Self::ThreadUpdated { payload, .. } => {
                    scope.allows_room(RoomId::new(payload.thread_id.get()))
                }
                Self::AgentUpdated { space_id, payload } => {
                    payload.agent_id == agent.as_str()
                        || (space_id.is_some() && *space_id == *home_space)
                }
                Self::ApprovalUpdated { space_id, .. } => {
                    space_id.is_some() && *space_id == *home_space
                }
                Self::SpaceUpdated { payload } => {
                    *home_space == Some(SpaceId::new(payload.space_id))
                }
            },
        }
    }

    /// Serializes this event to an SSE frame with `id: <seq>` and Wave 2B's typed `event:` name,
    /// redacting pre-cutoff `RoomUpdated` previews when `scope` is narrowed.
    pub fn to_sse_event_for_scope(&self, scope: &SyncAccessScope) -> Event {
        self.to_sse_event_for_scope_with_compression(scope, None)
    }

    /// Serializes this event to an SSE frame with `id: <seq>`, optional per-frame Zstd
    /// compression for large `chat_message` payloads, and pre-cutoff `RoomUpdated` redaction.
    pub fn to_sse_event_for_scope_with_compression(
        &self,
        scope: &SyncAccessScope,
        compress: Option<SseCompressMode>,
    ) -> Event {
        if let Self::RoomUpdated { space_id, payload } = self
            && matches!(scope, SyncAccessScope::Scoped { .. })
            && let Some(room) = payload.room.as_ref()
        {
            let allowed = match (room.last_id, room.last_at.as_ref()) {
                (Some(last_id), Some(last_at)) => {
                    last_at.as_str().parse::<Timestamp>().is_ok_and(|ts| {
                        scope.allows_message(
                            RoomId::new(room.id.get()),
                            MessageId::new(last_id.get()),
                            ts,
                        )
                    })
                }
                (None, None) => true,
                _ => false,
            };
            if !allowed {
                let mut redacted = (**payload).clone();
                if let Some(r) = redacted.room.as_mut() {
                    r.last = None;
                    r.last_id = None;
                    r.last_at = None;
                    r.last_mine = false;
                }
                return Self::RoomUpdated {
                    space_id: *space_id,
                    payload: Box::new(redacted),
                }
                .to_sse_event();
            }
        }
        if let Self::ChatMessage {
            seq,
            room_id,
            turn,
            agent_id,
            agent_name,
            client_id,
            is_guest_authored,
            message,
            ..
        } = self
        {
            let frame = opensecond_api::live::LiveMessageEvent {
                seq: Some(*seq),
                room_id: Some(room_to_api(*room_id)),
                turn: *turn,
                message: (**message).clone(),
                agent_id: agent_id.clone(),
                agent_name: agent_name.clone(),
                client_id: client_id.clone(),
                is_guest_authored: *is_guest_authored,
            };
            let json = serde_json::to_string(&frame).unwrap_or_else(|_| "{}".to_owned());
            return format_chat_message_sse(json, (*seq > 0).then_some(*seq), compress);
        }
        self.to_sse_event()
    }

    /// Serializes this event to an SSE frame with `id: <seq>` and Wave 2B's typed `event:` name.
    pub fn to_sse_event(&self) -> Event {
        let (event_name, json) = match self {
            Self::ChatMessage {
                seq,
                room_id,
                turn,
                agent_id,
                agent_name,
                client_id,
                is_guest_authored,
                message,
                ..
            } => {
                let frame = opensecond_api::live::LiveMessageEvent {
                    seq: Some(*seq),
                    room_id: Some(room_to_api(*room_id)),
                    turn: *turn,
                    message: (**message).clone(),
                    agent_id: agent_id.clone(),
                    agent_name: agent_name.clone(),
                    client_id: client_id.clone(),
                    is_guest_authored: *is_guest_authored,
                };
                (MESSAGE_EVENT, serde_json::to_string(&frame))
            }
            Self::AgentUpdated { payload, .. } => {
                (AGENT_UPDATED_EVENT, serde_json::to_string(payload))
            }
            Self::RoomUpdated { payload, .. } => {
                (ROOM_UPDATED_EVENT, serde_json::to_string(payload))
            }
            Self::GroupInfoUpdated { payload, .. } => {
                (GROUP_INFO_UPDATED_EVENT, serde_json::to_string(payload))
            }
            Self::ThreadUpdated { payload, .. } => {
                (THREAD_UPDATED_EVENT, serde_json::to_string(payload))
            }
            Self::ApprovalUpdated { payload, .. } => {
                (APPROVAL_UPDATED_EVENT, serde_json::to_string(payload))
            }
            Self::SpaceUpdated { payload } => (SPACE_UPDATED_EVENT, serde_json::to_string(payload)),
        };
        let mut sse = Event::default()
            .event(event_name)
            .data(json.unwrap_or_else(|_| "{}".to_owned()));
        let seq = self.seq();
        if seq > 0 {
            sse = sse.id(seq.to_string());
        }
        sse
    }
}

fn encode_chat_message_sse_payload(
    raw_json: String,
    compress: Option<SseCompressMode>,
) -> (&'static str, String) {
    if compress == Some(SseCompressMode::Zstd)
        && raw_json.len() > SSE_COMPRESS_MIN_BYTES
        && let Ok(compressed) = zstd::bulk::compress(raw_json.as_bytes(), 3)
        && compressed.len() < raw_json.len()
        && let Ok(wrapped) = {
            use base64::Engine as _;
            let frame = CompressedSseFrame {
                event: MESSAGE_EVENT.to_owned(),
                encoding: SseCompressMode::Zstd.as_str().to_owned(),
                data: base64::engine::general_purpose::STANDARD.encode(&compressed),
            };
            serde_json::to_string(&frame)
        }
        && wrapped.len() < raw_json.len()
    {
        (ZSTD_FRAME_EVENT, wrapped)
    } else {
        (MESSAGE_EVENT, raw_json)
    }
}

/// Formats a serialized `chat_message` SSE payload, optionally wrapping payloads strictly larger
/// than [`SSE_COMPRESS_MIN_BYTES`] in `event: zstd` when the compressed envelope is smaller than raw.
pub(crate) fn format_chat_message_sse(
    raw_json: String,
    sse_id: Option<u64>,
    compress: Option<SseCompressMode>,
) -> Event {
    let (event_name, payload) = encode_chat_message_sse_payload(raw_json, compress);
    let mut sse = Event::default().event(event_name).data(payload);
    if let Some(id) = sse_id.filter(|id| *id > 0) {
        sse = sse.id(id.to_string());
    }
    sse
}

/// Request parameters already validated by `routes/sync.rs`.
#[derive(Clone, Debug)]
pub struct SyncRequest<'a> {
    /// Client's last applied cursor (`0` for bootstrap).
    pub since: u64,
    /// Optional validated, capped list of prioritized room IDs.
    pub requested_rooms: Vec<RoomId>,
    /// Clamped page limit (`1..=1000`).
    pub limit: usize,
    /// Optional `If-None-Match` header value.
    pub if_none_match: Option<&'a str>,
    /// Pre-resolved access scope.
    pub access_scope: &'a SyncAccessScope,
    /// Optional cap on rooms hydrated with messages during bootstrap (`0..=MAX_SYNC_ROOMS`).
    pub rooms_limit: Option<usize>,
    /// Optional cap on messages hydrated per room during bootstrap.
    pub messages_per_room: Option<usize>,
    /// Whether to fold compact agent/group/context/pin/notification summaries into the envelope.
    pub include_summaries: bool,
}

/// Result of serving `GET /api/sync`.
#[derive(Clone, Debug)]
pub enum SyncBuildOutcome {
    /// Strong/weak `ETag` matched at head; return `304 Not Modified`.
    NotModified {
        /// Weak `ETag` header value.
        etag: String,
    },
    /// Cached serialized envelope with lazy `zstd`/`gzip` variants and weak `ETag`.
    Envelope {
        /// Serialized and lazily pre-compressible sync envelope.
        cached: Arc<CachedSyncBody>,
    },
}

/// Coordinator for `GET /api/sync`, `sync_changes` pruning, and SSE `v=5` live entity events.
#[derive(Clone, Debug)]
pub struct SyncService {
    db: Database,
    clock: Arc<dyn Clock>,
    events: broadcast::Sender<SyncLiveEvent>,
    cache: Arc<Mutex<SyncResponseCache>>,
    inner: Arc<OnceLock<Weak<Inner>>>,
}

impl SyncService {
    /// Creates an unbound [`SyncService`]; call `Self::bind` once `AppState`'s `Inner` exists.
    #[must_use]
    pub fn new(db: Database, clock: Arc<dyn Clock>) -> Self {
        let (events, _) = broadcast::channel(SYNC_EVENTS_CAPACITY);
        Self {
            db,
            clock,
            events,
            cache: Arc::default(),
            inner: Arc::default(),
        }
    }

    /// Binds a weak reference to `AppState`'s `Inner` so delta hydration and publishers can read
    /// sibling services without introducing a top-level field on `AppState::Inner`.
    pub(crate) fn bind(&self, inner: Weak<Inner>) {
        drop(self.inner.set(inner));
    }

    fn app(&self) -> Option<AppState> {
        self.inner
            .get()
            .and_then(Weak::upgrade)
            .map(AppState::from_inner)
    }

    /// Underlying `sync_changes` store.
    #[must_use]
    pub fn store(&self) -> SyncChangeStore {
        self.db.sync_changes()
    }

    /// Subscribes to subsequent typed SSE `v=5` entity events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<SyncLiveEvent> {
        self.events.subscribe()
    }

    /// Publishes an already-constructed live event to SSE `v=5` subscribers.
    pub fn publish_raw(&self, event: SyncLiveEvent) {
        drop(self.events.send(event));
    }

    /// Looks up the latest `sync_changes.seq` for `(kind, entity_id)`.
    pub async fn latest_seq(&self, kind: SyncEntityKind, entity_id: &str) -> u64 {
        self.db
            .sync_changes()
            .latest_seq_for_entity(kind, entity_id)
            .await
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    /// Returns the current global monotonic `sync_changes` watermark.
    pub async fn latest_global_seq(&self) -> u64 {
        self.db.sync_changes().head_seq().await.unwrap_or(0)
    }

    /// Computes the weak `ETag` for a sync response without baking `since` into the tag so a
    /// full bootstrap response's `ETag` matches a subsequent `since=<head_seq>` poll.
    #[must_use]
    pub fn compute_etag(
        schema_epoch: &str,
        seq: u64,
        scope: &SyncAccessScope,
        has_more: bool,
    ) -> String {
        Self::compute_etag_for_shape(
            schema_epoch,
            seq,
            scope,
            has_more,
            MAX_SYNC_ROOMS,
            DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM,
            false,
        )
    }

    #[must_use]
    fn compute_etag_for_shape(
        schema_epoch: &str,
        seq: u64,
        scope: &SyncAccessScope,
        has_more: bool,
        rooms_limit: usize,
        messages_per_room: usize,
        include_summaries: bool,
    ) -> String {
        let page_suffix = if has_more { ":p" } else { "" };
        let shape_suffix = if rooms_limit == MAX_SYNC_ROOMS
            && messages_per_room == DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM
        {
            String::new()
        } else {
            format!(":r{rooms_limit}m{messages_per_room}")
        };
        let summaries_suffix = if include_summaries { ":s" } else { "" };
        format!(
            "W/\"sync:{schema_epoch}:{seq}:{}{page_suffix}{shape_suffix}{summaries_suffix}\"",
            scope.etag_scope_key()
        )
    }

    /// Resolves the fail-closed [`SyncAccessScope`] for `as_agent` and `requested_rooms`.
    ///
    /// # Errors
    ///
    /// [`SyncServiceError::InvalidAgent`] on malformed agent id, [`SyncServiceError::Denied`]
    /// when the agent is missing/disabled or lacks access to a requested room, or
    /// [`SyncServiceError::Database`] on storage failures.
    pub async fn resolve_access_scope(
        &self,
        as_agent: Option<&str>,
        requested_rooms: &[RoomId],
    ) -> Result<SyncAccessScope, SyncServiceError> {
        let Some(raw) = as_agent.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(SyncAccessScope::OwnerWorkspace);
        };
        let agent = AgentId::parse(raw)
            .map_err(|_| SyncServiceError::InvalidAgent(format!("invalid agent id '{raw}'")))?;
        let snapshot = if let Some(app) = self.app() {
            app.agent_turns().scopes().snapshot().await?
        } else {
            return Err(SyncServiceError::Denied(
                "scope resolver unavailable".to_owned(),
            ));
        };
        let agent_record = if agent.is_main() {
            snapshot.agents.get(&agent).cloned()
        } else {
            let Some(record) = snapshot.agents.get(&agent).cloned() else {
                return Err(SyncServiceError::Denied(
                    "agent is not configured".to_owned(),
                ));
            };
            if !record.enabled {
                return Err(SyncServiceError::Denied("agent is disabled".to_owned()));
            }
            Some(record)
        };
        let home_space = agent_record
            .as_ref()
            .map(|r| r.home_space)
            .or_else(|| agent.is_main().then_some(SpaceId::PERSONAL));
        let mut room_scopes = BTreeMap::new();
        for &room_id in snapshot.metas.keys() {
            room_scopes.insert(room_id, snapshot.readable_scope(room_id, &agent));
        }
        for &room_id in requested_rooms {
            let scope = room_scopes
                .entry(room_id)
                .or_insert_with(|| snapshot.readable_scope(room_id, &agent));
            if matches!(scope, ReadableScope::Denied) {
                return Err(SyncServiceError::Denied(format!(
                    "agent '{agent}' cannot read room {}",
                    room_id.get()
                )));
            }
        }
        if requested_rooms.is_empty()
            && home_space.is_none()
            && room_scopes
                .values()
                .all(|scope| matches!(scope, ReadableScope::Denied))
        {
            return Err(SyncServiceError::Denied(format!(
                "agent '{agent}' has no readable scopes"
            )));
        }
        Ok(SyncAccessScope::Scoped {
            agent,
            home_space,
            room_scopes,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "renders bootstrap, reset, or delta envelope with cache/ETag shape parameters"
    )]
    async fn render_sync_envelope(
        &self,
        plan: SyncPlan,
        head_seq: u64,
        schema_epoch: &str,
        access_scope: &SyncAccessScope,
        eff_rooms_limit: usize,
        eff_messages_per_room: usize,
        include_summaries: bool,
    ) -> Result<Arc<CachedSyncBody>, SyncServiceError> {
        let response = match plan {
            SyncPlan::Bootstrap { rooms, .. } => {
                Box::pin(self.build_full_envelope(
                    head_seq,
                    false,
                    schema_epoch,
                    &rooms,
                    access_scope,
                    eff_rooms_limit,
                    eff_messages_per_room,
                    include_summaries,
                ))
                .await?
            }
            SyncPlan::ResetRequired { rooms, .. } => {
                Box::pin(self.build_full_envelope(
                    head_seq,
                    true,
                    schema_epoch,
                    &rooms,
                    access_scope,
                    eff_rooms_limit,
                    eff_messages_per_room,
                    include_summaries,
                ))
                .await?
            }
            SyncPlan::Delta { since, limit, .. } => {
                Box::pin(self.build_delta_envelope(
                    since.get(),
                    head_seq,
                    limit,
                    schema_epoch,
                    access_scope,
                    include_summaries,
                ))
                .await?
            }
        };
        let etag = Self::compute_etag_for_shape(
            schema_epoch,
            response.seq,
            access_scope,
            response.has_more,
            eff_rooms_limit,
            eff_messages_per_room,
            include_summaries,
        );
        let body = Bytes::from(serde_json::to_vec(&response).map_err(|err| {
            SyncServiceError::Denied(format!("failed to serialize sync envelope: {err}"))
        })?);
        Ok(Arc::new(CachedSyncBody::new(etag, body)))
    }

    /// Serves `GET /api/sync` using parallel read-only queries and a fast-path `304 Not Modified`.
    /// Builds a `GET /api/sync` response (bootstrap or delta) or returns `304 Not Modified`.
    ///
    /// # Errors
    ///
    /// [`SyncServiceError::Database`] on storage failures.
    pub async fn build_sync(
        &self,
        req: SyncRequest<'_>,
    ) -> Result<SyncBuildOutcome, SyncServiceError> {
        let store = self.db.sync_changes();
        let (head_seq, metadata) = tokio::try_join!(store.head_seq(), store.metadata())?;
        let plan = plan_sync(
            SyncCursor::new(req.since),
            SyncCursor::new(head_seq),
            SyncCursor::new(metadata.min_retained_seq),
            &req.requested_rooms,
            Some(req.limit),
        );
        let (eff_rooms_limit, eff_messages_per_room) = match &plan {
            SyncPlan::Delta { .. } => (MAX_SYNC_ROOMS, DEFAULT_BOOTSTRAP_MESSAGES_PER_ROOM),
            SyncPlan::Bootstrap { .. } | SyncPlan::ResetRequired { .. } => (
                clamp_bootstrap_rooms(req.rooms_limit),
                clamp_bootstrap_messages_per_room(req.messages_per_room),
            ),
        };
        let head_etag = Self::compute_etag_for_shape(
            &metadata.schema_epoch,
            head_seq,
            req.access_scope,
            false,
            eff_rooms_limit,
            eff_messages_per_room,
            req.include_summaries,
        );
        let can_fast_304 = match &plan {
            SyncPlan::Bootstrap { .. } => true,
            SyncPlan::Delta { since, .. } => since.get() == head_seq,
            SyncPlan::ResetRequired { .. } => false,
        };
        if can_fast_304
            && req
                .if_none_match
                .is_some_and(|hdr| weak_etag_matches(hdr, &head_etag))
        {
            return Ok(SyncBuildOutcome::NotModified { etag: head_etag });
        }

        let cache_key = SyncCacheKey {
            scope: req.access_scope.etag_scope_key(),
            schema_epoch: metadata.schema_epoch.clone(),
            since: req.since,
            requested_rooms: req.requested_rooms.clone(),
            limit: req.limit,
            rooms_limit: eff_rooms_limit,
            messages_per_room: eff_messages_per_room,
            include_summaries: req.include_summaries,
            head_seq,
        };
        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&cache_key)
        {
            if req
                .if_none_match
                .is_some_and(|hdr| weak_etag_matches(hdr, &cached.etag))
            {
                return Ok(SyncBuildOutcome::NotModified {
                    etag: cached.etag.clone(),
                });
            }
            return Ok(SyncBuildOutcome::Envelope { cached });
        }

        let cached = self
            .render_sync_envelope(
                plan,
                head_seq,
                &metadata.schema_epoch,
                req.access_scope,
                eff_rooms_limit,
                eff_messages_per_room,
                req.include_summaries,
            )
            .await?;
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(cache_key, Arc::clone(&cached));
        Ok(SyncBuildOutcome::Envelope { cached })
    }

    /// Replays persisted `sync_changes` strictly after `since` into ascending-`seq` live events,
    /// enforcing `scope` and optional `room_filter` BEFORE entity hydration.
    ///
    /// # Errors
    ///
    /// [`DbError`] on storage failures.
    pub async fn replay_since(
        &self,
        since: u64,
        scope: &SyncAccessScope,
        room_filter: Option<RoomId>,
    ) -> Result<Vec<SyncLiveEvent>, DbError> {
        let store = self.db.sync_changes();
        let rows = match room_filter {
            Some(room) => {
                store
                    .query_since_for_room(room, since, SSE_REPLAY_LIMIT)
                    .await?
            }
            None => store.query_since(since, SSE_REPLAY_LIMIT).await?,
        };
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let msg_ids: Vec<MessageId> = rows
            .iter()
            .filter(|r| r.entity_kind == SyncEntityKind::Message && r.op == SyncOp::Upsert)
            .filter_map(|r| r.entity_id.parse::<i64>().ok().map(MessageId::new))
            .collect();
        let msg_rows: BTreeMap<MessageId, Message> = if msg_ids.is_empty() {
            BTreeMap::new()
        } else {
            self.db
                .messages()
                .get_many(&msg_ids)
                .await?
                .into_iter()
                .map(|m| (m.id, m))
                .collect()
        };
        let mut out = Vec::new();
        for row in rows {
            if room_filter.is_some_and(|rf| row.room_id != Some(rf)) {
                continue;
            }
            let meta = if row.entity_kind == SyncEntityKind::Message && row.op == SyncOp::Upsert {
                row.entity_id
                    .parse::<i64>()
                    .ok()
                    .map(MessageId::new)
                    .and_then(|id| msg_rows.get(&id).map(|m| (m.id, m.created_at)))
            } else {
                None
            };
            if !scope.allows_change(&row, meta) {
                continue;
            }
            if let Some(ev) = Box::pin(self.hydrate_live_event(&row, &msg_rows)).await?
                && ev.visible_in(scope)
            {
                out.push(ev);
            }
        }
        Ok(out)
    }

    /// Runs one retention prune pass using [`RetentionPolicy::default`] (50,000 rows / 14 days).
    ///
    /// # Errors
    ///
    /// [`DbError`] if pruning fails.
    pub async fn prune_now(&self) -> Result<opensecond_db::PruneOutcome, DbError> {
        self.db
            .sync_changes()
            .prune(self.clock.now(), RetentionPolicy::default())
            .await
    }

    /// Periodically prunes expired `sync_changes` rows until `stop` is cancelled.
    pub async fn keep_pruning(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            match self.prune_now().await {
                Ok(outcome) if outcome.deleted_rows > 0 => {
                    tracing::info!(
                        deleted = outcome.deleted_rows,
                        min_retained_seq = outcome.min_retained_seq,
                        "pruned sync_changes rows"
                    );
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, "sync_changes retention prune failed");
                }
            }
        }
    }

    /// Publishes a committed `chat_message` live event using its recorded `sync_changes.seq`.
    pub async fn publish_message(
        &self,
        room: RoomId,
        turn: Option<u64>,
        message: &Message,
        chat_message: &ChatMessage,
        agent_id: Option<String>,
        agent_name: Option<String>,
    ) -> u64 {
        let seq = self
            .latest_seq(SyncEntityKind::Message, &message.id.get().to_string())
            .await;
        let space_id = self.db.rooms().space_of(room).await.ok().flatten();
        self.publish_raw(SyncLiveEvent::ChatMessage {
            seq,
            room_id: room,
            space_id,
            message_id: message.id,
            created_at: message.created_at,
            turn,
            agent_id,
            agent_name,
            client_id: message.client_id.clone(),
            is_guest_authored: message.author_is_guest,
            message: Box::new(chat_message.clone()),
        });
        seq
    }

    /// Publishes an `agent_updated` live event after creating, updating, or deleting an agent.
    pub async fn publish_agent(&self, agent_id: &str, deleted: bool) {
        let seq = self.latest_seq(SyncEntityKind::Agent, agent_id).await;
        let (agent, space_id) = if deleted {
            (None, None)
        } else if let Some(app) = self.app() {
            let parsed = AgentId::parse(agent_id).ok();
            let space_id = match &parsed {
                Some(id) => app
                    .agents()
                    .store()
                    .get(id)
                    .await
                    .ok()
                    .flatten()
                    .map(|a| a.home_space),
                None => None,
            };
            let row = match &parsed {
                Some(id) => app.agents().row_for(id).await.ok().flatten(),
                None => None,
            };
            (row, space_id)
        } else {
            (None, None)
        };
        self.publish_raw(SyncLiveEvent::AgentUpdated {
            space_id,
            payload: Box::new(AgentUpdatedEvent {
                seq,
                agent_id: agent_id.to_owned(),
                deleted,
                agent,
            }),
        });
    }

    /// Publishes a `room_updated` live event after creating, updating, archiving, restoring, or
    /// deleting a room.
    pub async fn publish_room(&self, room_id: RoomId, space_hint: Option<SpaceId>, deleted: bool) {
        let seq = self
            .latest_seq(SyncEntityKind::Room, &room_id.get().to_string())
            .await;
        let (room, space_id) = if deleted {
            (None, space_hint)
        } else {
            match self.hydrate_room_row(room_id).await {
                Ok(Some((row, space))) => (Some(row), Some(space)),
                _ => (None, space_hint),
            }
        };
        self.publish_raw(SyncLiveEvent::RoomUpdated {
            space_id,
            payload: Box::new(RoomUpdatedEvent {
                seq,
                room_id: room_to_api(room_id),
                deleted,
                room,
            }),
        });
    }

    /// Publishes a `group_info_updated` live event after roster, mode, brief, or lead mutations.
    pub async fn publish_group_info(
        &self,
        room_id: RoomId,
        explicit_seq: Option<u64>,
        group_info: Option<opensecond_api::scopes::GroupInfoResponse>,
        removed_agent_id: Option<String>,
    ) {
        let seq = match explicit_seq {
            Some(seq) if seq > 0 => seq,
            _ => {
                if let Some(ref removed) = removed_agent_id {
                    self.latest_seq(
                        SyncEntityKind::RoomMember,
                        &format!("{}:{removed}", room_id.get()),
                    )
                    .await
                } else {
                    self.latest_seq(SyncEntityKind::Room, &room_id.get().to_string())
                        .await
                }
            }
        };
        let space_id = group_info.as_ref().map(|g| SpaceId::new(g.space_id));
        let resolved_space = match space_id {
            Some(s) => Some(s),
            None => self.db.rooms().space_of(room_id).await.ok().flatten(),
        };
        let members = group_info.as_ref().map(|g| g.members.clone());
        self.publish_raw(SyncLiveEvent::GroupInfoUpdated {
            space_id: resolved_space,
            payload: Box::new(GroupInfoUpdatedEvent {
                seq,
                room_id: room_to_api(room_id),
                group_info,
                members,
                member: None,
                removed_agent_id,
            }),
        });
    }

    /// Publishes a `thread_updated` live event after canonical Thread mutations.
    pub async fn publish_thread(&self, thread_id: RoomId, deleted: bool) {
        self.publish_thread_with_kind(thread_id, deleted, None)
            .await;
    }

    /// Publishes a `thread_updated` live event annotated with an optional `change_kind`
    /// (`status`, `evidence`, `check`, `assignment`, `relation`, `build`).
    pub async fn publish_thread_with_kind(
        &self,
        thread_id: RoomId,
        deleted: bool,
        change_kind: Option<&str>,
    ) {
        let seq = self
            .latest_seq(SyncEntityKind::Thread, &thread_id.get().to_string())
            .await;
        let (thread, space_id) = if deleted {
            (None, None)
        } else if let Some(app) = self.app() {
            match Box::pin(
                app.canonical_threads()
                    .detail(&thread_id.get().to_string(), None),
            )
            .await
            {
                Ok(detail) => {
                    let sp = SpaceId::new(detail.summary.space_id);
                    (Some(detail.summary), Some(sp))
                }
                Err(_) => (
                    None,
                    self.db.rooms().space_of(thread_id).await.ok().flatten(),
                ),
            }
        } else {
            (None, None)
        };
        self.publish_raw(SyncLiveEvent::ThreadUpdated {
            space_id,
            payload: Box::new(ThreadUpdatedEvent {
                seq,
                thread_id: room_to_api(thread_id),
                deleted,
                thread,
                change_kind: change_kind.map(str::to_owned),
            }),
        });
    }

    /// Publishes an `approval_updated` live event after approval state transitions.
    pub async fn publish_approval(
        &self,
        approval_id: ApprovalId,
        space_hint: Option<SpaceId>,
        deleted: bool,
    ) {
        let seq = self
            .latest_seq(SyncEntityKind::Approval, &approval_id.get().to_string())
            .await;
        let (approval, space_id) = if deleted {
            (None, space_hint)
        } else if let Some(app) = self.app() {
            let approval = app.approvals().approval(approval_id).await.ok();
            let space_id = match space_hint {
                Some(s) => Some(s),
                None => match approval.as_ref() {
                    Some(a) => app
                        .agents()
                        .store()
                        .get(&AgentId::parse(a.agent.as_str()).unwrap_or(AgentId::MAIN))
                        .await
                        .ok()
                        .flatten()
                        .map(|ag| ag.home_space),
                    None => None,
                },
            };
            (approval, space_id)
        } else {
            (None, space_hint)
        };
        self.publish_raw(SyncLiveEvent::ApprovalUpdated {
            space_id,
            payload: Box::new(ApprovalUpdatedEvent {
                seq,
                approval_id: opensecond_api::ids::ApprovalId::new(approval_id.get()),
                deleted,
                approval,
            }),
        });
    }

    /// Publishes a `space_updated` live event after Space create, update, or deletion.
    pub async fn publish_space(&self, space_id: SpaceId, space: Option<Space>, deleted: bool) {
        let seq = self
            .latest_seq(SyncEntityKind::Space, &space_id.get().to_string())
            .await;
        self.publish_raw(SyncLiveEvent::SpaceUpdated {
            payload: Box::new(SpaceUpdatedEvent {
                seq,
                space_id: space_id.get(),
                deleted,
                space: space.as_ref().map(space_to_view),
            }),
        });
    }

    #[expect(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "parallel bootstrap/reset envelope assembly across all Wave 2B mirror tables"
    )]
    async fn build_full_envelope(
        &self,
        head_seq: u64,
        reset: bool,
        schema_epoch: &str,
        requested_rooms: &[RoomId],
        scope: &SyncAccessScope,
        rooms_limit: usize,
        messages_per_room: usize,
        include_summaries: bool,
    ) -> Result<SyncResponse, SyncServiceError> {
        let Some(app) = self.app() else {
            return Err(SyncServiceError::Denied("sync service unbound".to_owned()));
        };
        let now = self.clock.now();
        let (spaces_raw, rooms_raw, agents_raw, snapshot, notifs_raw, approvals_raw, threads_page) =
            tokio::try_join!(
                async {
                    self.db
                        .spaces()
                        .list()
                        .await
                        .map_err(SyncServiceError::from)
                },
                async { self.db.rooms().list().await.map_err(SyncServiceError::from) },
                async {
                    app.agents()
                        .all_rows()
                        .await
                        .map_err(SyncServiceError::from)
                },
                async {
                    app.agent_turns()
                        .scopes()
                        .snapshot()
                        .await
                        .map_err(SyncServiceError::from)
                },
                async {
                    self.db
                        .room_notifications()
                        .list()
                        .await
                        .map_err(SyncServiceError::from)
                },
                async {
                    Ok::<Vec<Approval>, SyncServiceError>(
                        app.approvals().list(None, None).await.unwrap_or_default(),
                    )
                },
                async {
                    Ok::<Vec<ThreadSummary>, SyncServiceError>(
                        app.canonical_threads()
                            .list(
                                &ThreadListQuery {
                                    include_archived: Some(true),
                                    ..ThreadListQuery::default()
                                },
                                None,
                            )
                            .await
                            .map_or_default(|p| p.threads),
                    )
                },
            )?;

        let spaces: Vec<SpaceView> = spaces_raw
            .iter()
            .filter(|s| scope.allows_space(s.id))
            .map(space_to_view)
            .collect();
        let visible_rooms: Vec<&Room> = rooms_raw
            .iter()
            .filter(|r| scope.allows_room(r.id))
            .collect();
        let notif_map: BTreeMap<
            RoomId,
            opensecond_core::room_notifications::RoomNotificationPrefs,
        > = notifs_raw.into_iter().map(|n| (n.room, n.prefs)).collect();

        let all_visible_ids: Vec<RoomId> = visible_rooms.iter().map(|r| r.id).collect();
        let messages_store = self.db.messages();
        let (last_per_room, unread_by_room) = tokio::try_join!(
            messages_store.latest_per_rooms(&all_visible_ids, 1),
            messages_store.count_unread_many(&all_visible_ids),
        )?;
        let message_rooms = if rooms_limit == 0 || messages_per_room == 0 {
            Vec::new()
        } else {
            select_bootstrap_message_rooms(
                requested_rooms,
                &visible_rooms,
                &last_per_room,
                &threads_page,
                scope,
                rooms_limit,
            )
        };
        let messages_raw = if message_rooms.is_empty() || messages_per_room == 0 {
            BTreeMap::new()
        } else {
            messages_store
                .latest_per_rooms(&message_rooms, messages_per_room as u64)
                .await?
        };

        let stars: BTreeSet<RoomId> = app
            .agent_turns()
            .scopes()
            .store()
            .stars(opensecond_core::scope::OWNER_USER)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let space_names: BTreeMap<SpaceId, String> =
            spaces_raw.iter().map(|s| (s.id, s.name.clone())).collect();
        let active_agents = app.live().active_agent_ids();

        let has_ops_target = crate::plugins::ops_host::has_ops_target_room(&self.db).await;
        let family_rooms = self.db.family().all_room_ids().await.unwrap_or_default();
        let live = app.live();
        let mut rooms: Vec<RoomRow> = visible_rooms
            .iter()
            .map(|r| {
                let last = last_per_room
                    .get(&r.id)
                    .and_then(|v| v.last())
                    .filter(|m| scope.allows_message(r.id, m.id, m.created_at));
                let is_family = family_rooms.contains(&r.id)
                    || r.parent.is_some_and(|p| family_rooms.contains(&p));
                build_room_row(
                    r,
                    &snapshot,
                    last,
                    notif_map.get(&r.id),
                    stars.contains(&r.id),
                    has_ops_target,
                    is_family,
                    unread_by_room.get(&r.id).copied().unwrap_or(0),
                    live,
                )
            })
            .collect();
        let projects_of: BTreeMap<i64, opensecond_api::ids::ProjectId> = visible_rooms
            .iter()
            .filter_map(|r| {
                Some((
                    r.id.get(),
                    opensecond_api::ids::ProjectId::new(r.project?.get()),
                ))
            })
            .collect();
        let provider_status = app.agent_provider().status().await.ok();
        let default_provider_driver = provider_status
            .as_ref()
            .and_then(|s| s.provider.as_ref().map(|p| p.as_str().to_owned()));
        fill_live_room_metadata(
            &app,
            &mut rooms,
            &projects_of,
            &threads_page,
            default_provider_driver.as_deref(),
            now,
        )
        .await;

        let mut agents: Vec<AgentRow> = agents_raw
            .into_iter()
            .filter(|a| match scope {
                SyncAccessScope::OwnerWorkspace => true,
                SyncAccessScope::Scoped {
                    agent, home_space, ..
                } => {
                    a.id.as_str() == agent.as_str()
                        || (*home_space == Some(SpaceId::new(a.home_space)))
                }
            })
            .collect();
        let room_last_at: BTreeMap<i64, opensecond_api::time::Timestamp> = rooms
            .iter()
            .filter_map(|r| r.last_at.as_ref().map(|ts| (r.id.get(), ts.clone())))
            .collect();
        populate_agents_last_active_at(&mut agents, &room_last_at, &threads_page);

        let mut room_members = Vec::new();
        let mut group_summaries = Vec::new();
        let group_info = app.group_info();
        for r in &visible_rooms {
            let (views, _) = group_info
                .build_member_views(
                    &snapshot,
                    r.id,
                    r.lead_agent_id.as_ref(),
                    &space_names,
                    &active_agents,
                )
                .await;
            if include_summaries {
                group_summaries.push(build_group_summary(r, &snapshot, &views));
            }
            for member in views {
                room_members.push(SyncRoomMember {
                    room_id: room_to_api(r.id),
                    member,
                });
            }
        }

        let agent_summaries = if include_summaries {
            self.build_agent_summaries(
                &app,
                &agents,
                &snapshot,
                &active_agents,
                provider_status.as_ref(),
            )
            .await
        } else {
            Vec::new()
        };
        let room_contexts = if include_summaries {
            self.load_room_contexts(&all_visible_ids).await
        } else {
            BTreeMap::new()
        };

        let messages_by_room = self
            .hydrate_sync_messages_map(messages_raw, scope, now)
            .await?;

        let threads: Vec<ThreadSummary> = threads_page
            .into_iter()
            .filter(|t| scope.allows_room(RoomId::new(t.id.get())))
            .collect();

        let approvals: Vec<Approval> = match scope {
            SyncAccessScope::OwnerWorkspace => approvals_raw,
            SyncAccessScope::Scoped { home_space, .. } => approvals_raw
                .into_iter()
                .filter(|a| {
                    AgentId::parse(a.agent.as_str())
                        .ok()
                        .and_then(|id| snapshot.agents.get(&id))
                        .is_some_and(|ag| *home_space == Some(ag.home_space))
                })
                .collect(),
        };

        let mut entities = Vec::new();
        let mut room_notifications = BTreeMap::new();
        for (room_id, prefs) in &notif_map {
            if scope.allows_room(*room_id) {
                let api_prefs = prefs_to_api(prefs);
                if include_summaries {
                    room_notifications.insert(room_id.get().to_string(), api_prefs.clone());
                }
                if let Ok(payload) = serde_json::to_value(api_prefs) {
                    entities.push(SyncEntityEntry {
                        kind: "room_notifications".to_owned(),
                        entity_key: room_id.get().to_string(),
                        room_id: Some(room_to_api(*room_id)),
                        payload,
                        etag: None,
                        sync_seq: Some(head_seq),
                        expires_at: None,
                    });
                }
            }
        }
        let mut pinned_counts = BTreeMap::new();
        for r in &visible_rooms {
            if let Ok((pinned, _)) = self.db.pinned_messages().list_for_room(r.id).await
                && !pinned.is_empty()
            {
                let ids: Vec<i64> = pinned
                    .into_iter()
                    .filter(|p| scope.allows_message(r.id, p.message.id, p.message.created_at))
                    .map(|p| p.message.id.get())
                    .collect();
                if !ids.is_empty() {
                    if include_summaries {
                        pinned_counts.insert(
                            r.id.get().to_string(),
                            u32::try_from(ids.len()).unwrap_or(u32::MAX),
                        );
                    }
                    if let Ok(payload) = serde_json::to_value(ids) {
                        entities.push(SyncEntityEntry {
                            kind: "pinned_messages".to_owned(),
                            entity_key: r.id.get().to_string(),
                            room_id: Some(room_to_api(r.id)),
                            payload,
                            etag: None,
                            sync_seq: Some(head_seq),
                            expires_at: None,
                        });
                    }
                }
            }
        }

        Ok(SyncResponse {
            seq: head_seq,
            reset,
            has_more: false,
            server_time: timestamp_to_api(now),
            server_schema_epoch: schema_epoch.to_owned(),
            spaces,
            rooms,
            agents,
            room_members,
            messages_by_room,
            threads,
            approvals,
            entities,
            tombstones: Vec::new(),
            agent_summaries,
            group_summaries,
            room_contexts,
            pinned_counts,
            room_notifications,
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "incremental delta slicing, scope filtering before hydration, deduplication, and parallel fetch"
    )]
    async fn build_delta_envelope(
        &self,
        since: u64,
        head_seq: u64,
        limit: usize,
        schema_epoch: &str,
        scope: &SyncAccessScope,
        include_summaries: bool,
    ) -> Result<SyncResponse, SyncServiceError> {
        let Some(app) = self.app() else {
            return Err(SyncServiceError::Denied("sync service unbound".to_owned()));
        };
        let now = self.clock.now();
        let raw_rows = self
            .db
            .sync_changes()
            .query_since(since, limit.saturating_add(1))
            .await?;
        let (page_rows, has_more) = slice_change_page(raw_rows, limit);
        let next_seq = if has_more {
            SyncCursor::new(page_rows.last().map_or(since, |row| row.seq))
        } else {
            SyncCursor::new(head_seq.max(page_rows.last().map_or(since, |row| row.seq)))
        };

        let msg_ids: Vec<MessageId> = page_rows
            .iter()
            .filter(|r| r.entity_kind == SyncEntityKind::Message && r.op == SyncOp::Upsert)
            .filter_map(|r| r.entity_id.parse::<i64>().ok().map(MessageId::new))
            .collect();
        let msg_lookup: BTreeMap<MessageId, Message> = if msg_ids.is_empty() {
            BTreeMap::new()
        } else {
            self.db
                .messages()
                .get_many(&msg_ids)
                .await?
                .into_iter()
                .map(|m| (m.id, m))
                .collect()
        };

        // Filter strictly through ReadableScope + cutoff BEFORE hydration, then collapse duplicate
        // entries per (entity_kind, entity_id) keeping the final operation and seq.
        let mut final_by_key: BTreeMap<(SyncEntityKind, String), StoredSyncChange> =
            BTreeMap::new();
        for row in page_rows {
            let meta = if row.entity_kind == SyncEntityKind::Message && row.op == SyncOp::Upsert {
                row.entity_id
                    .parse::<i64>()
                    .ok()
                    .map(MessageId::new)
                    .and_then(|id| msg_lookup.get(&id).map(|m| (m.id, m.created_at)))
            } else {
                None
            };
            if !scope.allows_change(&row, meta) {
                continue;
            }
            let key = (row.entity_kind, row.entity_id.clone());
            final_by_key.insert(key, row);
        }

        let mut space_ids = BTreeSet::new();
        let mut explicit_room_ids = BTreeSet::new();
        let mut message_room_ids = BTreeSet::new();
        let mut deleted_room_ids = BTreeSet::new();
        let mut agent_ids = BTreeSet::new();
        let mut member_keys: Vec<(RoomId, String, u64)> = Vec::new();
        let mut message_upserts = Vec::new();
        let mut thread_ids = BTreeSet::new();
        let mut approval_ids = BTreeSet::new();
        let mut entity_keys: Vec<(String, String, Option<RoomId>, u64)> = Vec::new();
        let mut tombstones = Vec::new();

        for change in final_by_key.into_values() {
            if change.op == SyncOp::Delete {
                if change.entity_kind == SyncEntityKind::Room
                    && let Ok(id) = change.entity_id.parse::<i64>()
                {
                    deleted_room_ids.insert(RoomId::new(id));
                }
                tombstones.push(SyncTombstone {
                    entity_kind: api_entity_kind(change.entity_kind),
                    entity_id: change.entity_id,
                    room_id: change.room_id.map(room_to_api),
                    seq: Some(change.seq),
                });
                continue;
            }
            match change.entity_kind {
                SyncEntityKind::Space => {
                    if let Ok(id) = change.entity_id.parse::<i64>() {
                        space_ids.insert(SpaceId::new(id));
                    }
                }
                SyncEntityKind::Room => {
                    if let Ok(id) = change.entity_id.parse::<i64>() {
                        explicit_room_ids.insert(RoomId::new(id));
                    }
                }
                SyncEntityKind::Agent => {
                    agent_ids.insert(change.entity_id);
                }
                SyncEntityKind::RoomMember => {
                    if let Some((room_s, agent_s)) = change.entity_id.split_once(':')
                        && let Ok(rid) = room_s.parse::<i64>()
                    {
                        member_keys.push((RoomId::new(rid), agent_s.to_owned(), change.seq));
                    }
                }
                SyncEntityKind::Message => {
                    if let Ok(id) = change.entity_id.parse::<i64>() {
                        if let Some(rid) = change.room_id {
                            message_room_ids.insert(rid);
                        }
                        message_upserts.push((MessageId::new(id), change.seq, change.room_id));
                    }
                }
                SyncEntityKind::Thread => {
                    if let Ok(id) = change.entity_id.parse::<i64>() {
                        thread_ids.insert(RoomId::new(id));
                    }
                }
                SyncEntityKind::Approval => {
                    if let Ok(id) = change.entity_id.parse::<i64>() {
                        approval_ids.insert(ApprovalId::new(id));
                    }
                }
                SyncEntityKind::EntityCache => {
                    if let Some((kind, key)) = change.entity_id.split_once(':') {
                        entity_keys.push((
                            kind.to_owned(),
                            key.to_owned(),
                            change.room_id,
                            change.seq,
                        ));
                    }
                }
            }
        }

        let mut room_ids = explicit_room_ids.clone();
        for rid in message_room_ids {
            if !deleted_room_ids.contains(&rid) && scope.allows_room(rid) {
                room_ids.insert(rid);
            }
        }

        let (spaces_raw, rooms_list, snapshot, all_agents, all_notifs) = tokio::try_join!(
            async {
                if space_ids.is_empty() {
                    Ok(Vec::new())
                } else {
                    self.db
                        .spaces()
                        .list()
                        .await
                        .map_err(SyncServiceError::from)
                }
            },
            async {
                if room_ids.is_empty() {
                    Ok(Vec::new())
                } else {
                    let ids: Vec<RoomId> = room_ids.iter().copied().collect();
                    self.db
                        .rooms()
                        .get_many(&ids)
                        .await
                        .map_err(SyncServiceError::from)
                }
            },
            async {
                app.agent_turns()
                    .scopes()
                    .snapshot()
                    .await
                    .map_err(SyncServiceError::from)
            },
            async {
                if agent_ids.is_empty() {
                    Ok(Vec::new())
                } else {
                    app.agents()
                        .all_rows()
                        .await
                        .map_err(SyncServiceError::from)
                }
            },
            async {
                if room_ids.is_empty() && entity_keys.is_empty() {
                    Ok(Vec::new())
                } else {
                    self.db
                        .room_notifications()
                        .list()
                        .await
                        .map_err(SyncServiceError::from)
                }
            },
        )?;

        let mut spaces = Vec::new();
        let spaces_by_id: BTreeMap<SpaceId, Space> =
            spaces_raw.into_iter().map(|s| (s.id, s)).collect();
        for sid in space_ids {
            match spaces_by_id.get(&sid) {
                Some(space) if scope.allows_space(sid) => spaces.push(space_to_view(space)),
                None => tombstones.push(SyncTombstone {
                    entity_kind: ApiSyncEntityKind::Space,
                    entity_id: sid.get().to_string(),
                    room_id: None,
                    seq: None,
                }),
                _ => {}
            }
        }

        let notif_map: BTreeMap<
            RoomId,
            opensecond_core::room_notifications::RoomNotificationPrefs,
        > = all_notifs.into_iter().map(|n| (n.room, n.prefs)).collect();
        let stars: BTreeSet<RoomId> = if room_ids.is_empty() {
            BTreeSet::new()
        } else {
            app.agent_turns()
                .scopes()
                .store()
                .stars(opensecond_core::scope::OWNER_USER)
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        };
        let room_ids_vec: Vec<RoomId> = rooms_list.iter().map(|r| r.id).collect();
        let (last_per_room, unread_by_room) = if room_ids_vec.is_empty() {
            (BTreeMap::new(), BTreeMap::new())
        } else {
            let messages_store = self.db.messages();
            tokio::try_join!(
                messages_store.latest_per_rooms(&room_ids_vec, 1),
                messages_store.count_unread_many(&room_ids_vec),
            )?
        };
        let rooms_by_id: BTreeMap<RoomId, Room> =
            rooms_list.into_iter().map(|r| (r.id, r)).collect();
        let has_ops_target = crate::plugins::ops_host::has_ops_target_room(&self.db).await;
        let family_rooms = self.db.family().all_room_ids().await.unwrap_or_default();
        let live = app.live();
        let mut rooms = Vec::new();
        let mut projects_of = BTreeMap::new();
        for rid in room_ids {
            match rooms_by_id.get(&rid) {
                Some(r) if scope.allows_room(rid) => {
                    if let Some(pid) = r.project {
                        projects_of
                            .insert(r.id.get(), opensecond_api::ids::ProjectId::new(pid.get()));
                    }
                    let last = last_per_room
                        .get(&rid)
                        .and_then(|v| v.last())
                        .filter(|m| scope.allows_message(r.id, m.id, m.created_at));
                    let is_family = family_rooms.contains(&r.id)
                        || r.parent.is_some_and(|p| family_rooms.contains(&p));
                    rooms.push(build_room_row(
                        r,
                        &snapshot,
                        last,
                        notif_map.get(&rid),
                        stars.contains(&rid),
                        has_ops_target,
                        is_family,
                        unread_by_room.get(&rid).copied().unwrap_or(0),
                        live,
                    ));
                }
                None if explicit_room_ids.contains(&rid) => tombstones.push(SyncTombstone {
                    entity_kind: ApiSyncEntityKind::Room,
                    entity_id: rid.get().to_string(),
                    room_id: Some(room_to_api(rid)),
                    seq: None,
                }),
                _ => {}
            }
        }

        let agent_map: BTreeMap<String, AgentRow> = all_agents
            .into_iter()
            .map(|a| (a.id.as_str().to_owned(), a))
            .collect();
        let mut agents = Vec::new();
        for aid in agent_ids {
            match agent_map.get(&aid) {
                Some(row) => agents.push(row.clone()),
                None => tombstones.push(SyncTombstone {
                    entity_kind: ApiSyncEntityKind::Agent,
                    entity_id: aid,
                    room_id: None,
                    seq: None,
                }),
            }
        }

        let threads_for_meta: Vec<ThreadSummary> = if !rooms.is_empty() || !agents.is_empty() {
            app.canonical_threads()
                .list(
                    &ThreadListQuery {
                        include_archived: Some(true),
                        ..ThreadListQuery::default()
                    },
                    None,
                )
                .await
                .map_or_default(|p| p.threads)
        } else {
            Vec::new()
        };
        let provider_status = if !rooms.is_empty() || (include_summaries && !agents.is_empty()) {
            app.agent_provider().status().await.ok()
        } else {
            None
        };
        if !rooms.is_empty() {
            let default_provider_driver = provider_status
                .as_ref()
                .and_then(|s| s.provider.as_ref().map(|p| p.as_str().to_owned()));
            fill_live_room_metadata(
                &app,
                &mut rooms,
                &projects_of,
                &threads_for_meta,
                default_provider_driver.as_deref(),
                now,
            )
            .await;
        }
        if !agents.is_empty() {
            let mut room_last_at: BTreeMap<i64, opensecond_api::time::Timestamp> = rooms
                .iter()
                .filter_map(|r| r.last_at.as_ref().map(|ts| (r.id.get(), ts.clone())))
                .collect();
            let missing_dm_ids: Vec<RoomId> = agents
                .iter()
                .filter_map(|a| a.dm_room_id.or(a.room))
                .filter(|rid| !room_last_at.contains_key(&rid.get()))
                .map(|rid| RoomId::new(rid.get()))
                .collect();
            if !missing_dm_ids.is_empty()
                && let Ok(dm_last_map) = self
                    .db
                    .messages()
                    .latest_per_rooms(&missing_dm_ids, 1)
                    .await
            {
                for (rid, msgs) in dm_last_map {
                    if let Some(m) = msgs.last()
                        && scope.allows_message(rid, m.id, m.created_at)
                    {
                        room_last_at.insert(rid.get(), timestamp_to_api(m.created_at));
                    }
                }
            }
            populate_agents_last_active_at(&mut agents, &room_last_at, &threads_for_meta);
        }

        let mut room_members = Vec::new();
        let mut group_summary_rooms: BTreeSet<RoomId> = if include_summaries {
            rooms_by_id
                .keys()
                .copied()
                .filter(|rid| explicit_room_ids.contains(rid) && scope.allows_room(*rid))
                .collect()
        } else {
            BTreeSet::new()
        };
        let mut group_summaries = Vec::new();
        let mut active_agents_opt: Option<BTreeSet<String>> = None;
        if !member_keys.is_empty() {
            let space_names = app
                .agent_turns()
                .scopes()
                .space_names()
                .await
                .unwrap_or_default();
            let active_agents = app.live().active_agent_ids();
            let group_info = app.group_info();
            let mut by_room: BTreeMap<RoomId, Vec<(String, u64)>> = BTreeMap::new();
            for (rid, aid, seq) in member_keys {
                by_room.entry(rid).or_default().push((aid, seq));
            }
            for (rid, entries) in by_room {
                if !scope.allows_room(rid) {
                    continue;
                }
                let room_opt = self.db.rooms().get(rid).await?;
                let lead = room_opt.as_ref().and_then(|r| r.lead_agent_id.clone());
                let (views, _) = group_info
                    .build_member_views(&snapshot, rid, lead.as_ref(), &space_names, &active_agents)
                    .await;
                if include_summaries && let Some(ref room) = room_opt {
                    group_summaries.push(build_group_summary(room, &snapshot, &views));
                    group_summary_rooms.remove(&rid);
                }
                let view_map: BTreeMap<String, GroupMemberView> = views
                    .into_iter()
                    .map(|v| (v.agent_id.as_str().to_owned(), v))
                    .collect();
                for (aid, seq) in entries {
                    match view_map.get(&aid) {
                        Some(member) => room_members.push(SyncRoomMember {
                            room_id: room_to_api(rid),
                            member: member.clone(),
                        }),
                        None => tombstones.push(SyncTombstone {
                            entity_kind: ApiSyncEntityKind::RoomMember,
                            entity_id: format!("{}:{aid}", rid.get()),
                            room_id: Some(room_to_api(rid)),
                            seq: Some(seq),
                        }),
                    }
                }
            }
            active_agents_opt = Some(active_agents);
        }
        if include_summaries && !group_summary_rooms.is_empty() {
            let space_names = app
                .agent_turns()
                .scopes()
                .space_names()
                .await
                .unwrap_or_default();
            let active_agents =
                active_agents_opt.get_or_insert_with(|| app.live().active_agent_ids());
            let group_info = app.group_info();
            for rid in &group_summary_rooms {
                if let Some(room) = rooms_by_id.get(rid) {
                    let (views, _) = group_info
                        .build_member_views(
                            &snapshot,
                            *rid,
                            room.lead_agent_id.as_ref(),
                            &space_names,
                            active_agents,
                        )
                        .await;
                    group_summaries.push(build_group_summary(room, &snapshot, &views));
                }
            }
        }
        let agent_summaries = if include_summaries && !agents.is_empty() {
            let active_agents =
                active_agents_opt.get_or_insert_with(|| app.live().active_agent_ids());
            self.build_agent_summaries(
                &app,
                &agents,
                &snapshot,
                active_agents,
                provider_status.as_ref(),
            )
            .await
        } else {
            Vec::new()
        };
        let visible_delta_rooms: Vec<RoomId> = rooms_by_id
            .keys()
            .copied()
            .filter(|rid| scope.allows_room(*rid))
            .collect();
        let room_contexts = if include_summaries && !visible_delta_rooms.is_empty() {
            self.load_room_contexts(&visible_delta_rooms).await
        } else {
            BTreeMap::new()
        };

        let mut msg_groups: BTreeMap<RoomId, Vec<Message>> = BTreeMap::new();
        for (mid, seq, room_hint) in message_upserts {
            match msg_lookup.get(&mid) {
                Some(m) if scope.allows_message(m.room, m.id, m.created_at) => {
                    msg_groups.entry(m.room).or_default().push(m.clone());
                }
                None => tombstones.push(SyncTombstone {
                    entity_kind: ApiSyncEntityKind::Message,
                    entity_id: mid.get().to_string(),
                    room_id: room_hint.map(room_to_api),
                    seq: Some(seq),
                }),
                _ => {}
            }
        }
        let messages_by_room = self
            .hydrate_sync_messages_map(msg_groups, scope, now)
            .await?;

        let mut threads = Vec::new();
        for tid in thread_ids {
            if !scope.allows_room(tid) {
                continue;
            }
            match Box::pin(app.canonical_threads().detail(&tid.get().to_string(), None)).await {
                Ok(detail) => threads.push(detail.summary),
                Err(_) => tombstones.push(SyncTombstone {
                    entity_kind: ApiSyncEntityKind::Thread,
                    entity_id: tid.get().to_string(),
                    room_id: Some(room_to_api(tid)),
                    seq: None,
                }),
            }
        }

        let mut approvals = Vec::new();
        for aid in approval_ids {
            match app.approvals().approval(aid).await {
                Ok(approval) => approvals.push(approval),
                Err(_) => tombstones.push(SyncTombstone {
                    entity_kind: ApiSyncEntityKind::Approval,
                    entity_id: aid.get().to_string(),
                    room_id: None,
                    seq: None,
                }),
            }
        }

        let mut entities = Vec::new();
        let mut pinned_counts = BTreeMap::new();
        let mut room_notifications = BTreeMap::new();
        if include_summaries {
            for rid in &visible_delta_rooms {
                if let Some(prefs) = notif_map.get(rid) {
                    room_notifications.insert(rid.get().to_string(), prefs_to_api(prefs));
                }
            }
        }
        for (kind, key, room_hint, seq) in entity_keys {
            if let Some(rid) = room_hint
                && !scope.allows_room(rid)
            {
                continue;
            }
            match kind.as_str() {
                "room_notifications" => {
                    if let Ok(rid) = key.parse::<i64>().map(RoomId::new)
                        && let Some(prefs) = notif_map.get(&rid)
                    {
                        let api_prefs = prefs_to_api(prefs);
                        if include_summaries {
                            room_notifications.insert(rid.get().to_string(), api_prefs.clone());
                        }
                        if let Ok(payload) = serde_json::to_value(api_prefs) {
                            entities.push(SyncEntityEntry {
                                kind,
                                entity_key: key,
                                room_id: Some(room_to_api(rid)),
                                payload,
                                etag: None,
                                sync_seq: Some(seq),
                                expires_at: None,
                            });
                        }
                    } else {
                        tombstones.push(SyncTombstone {
                            entity_kind: ApiSyncEntityKind::EntityCache,
                            entity_id: format!("{kind}:{key}"),
                            room_id: room_hint.map(room_to_api),
                            seq: Some(seq),
                        });
                    }
                }
                "pinned_messages" => {
                    if let Ok(rid) = key.parse::<i64>().map(RoomId::new)
                        && let Ok((pinned, _)) = self.db.pinned_messages().list_for_room(rid).await
                    {
                        let ids: Vec<i64> = pinned
                            .into_iter()
                            .filter(|p| {
                                scope.allows_message(rid, p.message.id, p.message.created_at)
                            })
                            .map(|p| p.message.id.get())
                            .collect();
                        if include_summaries {
                            pinned_counts.insert(
                                rid.get().to_string(),
                                u32::try_from(ids.len()).unwrap_or(u32::MAX),
                            );
                        }
                        if let Ok(payload) = serde_json::to_value(ids) {
                            entities.push(SyncEntityEntry {
                                kind,
                                entity_key: key,
                                room_id: Some(room_to_api(rid)),
                                payload,
                                etag: None,
                                sync_seq: Some(seq),
                                expires_at: None,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        if include_summaries {
            for rid in &visible_delta_rooms {
                let key = rid.get().to_string();
                if pinned_counts.contains_key(&key) {
                    continue;
                }
                if let Ok((pinned, _)) = self.db.pinned_messages().list_for_room(*rid).await
                    && !pinned.is_empty()
                {
                    let count = pinned
                        .into_iter()
                        .filter(|p| scope.allows_message(*rid, p.message.id, p.message.created_at))
                        .count();
                    if count > 0 {
                        pinned_counts.insert(key, u32::try_from(count).unwrap_or(u32::MAX));
                    }
                }
            }
        }

        Ok(SyncResponse {
            seq: next_seq.get(),
            reset: false,
            has_more,
            server_time: timestamp_to_api(now),
            server_schema_epoch: schema_epoch.to_owned(),
            spaces,
            rooms,
            agents,
            room_members,
            messages_by_room,
            threads,
            approvals,
            entities,
            tombstones,
            agent_summaries,
            group_summaries,
            room_contexts,
            pinned_counts,
            room_notifications,
        })
    }

    async fn build_agent_summaries(
        &self,
        app: &AppState,
        agents: &[AgentRow],
        snapshot: &ScopeSnapshot,
        active_agents: &BTreeSet<String>,
        provider_status: Option<&opensecond_api::agent_provider::AgentProvider>,
    ) -> Vec<SyncAgentSummary> {
        let fetched_status;
        let status = if let Some(status) = provider_status {
            Some(status)
        } else {
            fetched_status = app.agent_provider().status().await.ok();
            fetched_status.as_ref()
        };
        let default_provider = status
            .as_ref()
            .and_then(|s| s.provider.as_ref().map(|p| p.as_str().to_owned()));
        let default_model = status.and_then(|s| s.model.as_deref());
        let group_info = app.group_info();
        let agents_store = app.agents().store();
        let mut out = Vec::with_capacity(agents.len());
        for row in agents {
            let parsed_id = AgentId::parse(row.id.as_str()).ok();
            let core_agent = parsed_id.as_ref().and_then(|id| snapshot.agents.get(id));
            let availability_status = match core_agent {
                Some(agent) => crate::services::group_info::availability_to_api(
                    group_info.availability_for(agent, active_agents).await,
                ),
                None if row.enabled => opensecond_api::agents::AgentAvailabilityStatus::Active,
                None => opensecond_api::agents::AgentAvailabilityStatus::Offline,
            };
            let brain = app.compute().get_agent_brain(row.id.as_str()).await.ok();
            let primary = brain.as_ref().and_then(|b| b.primary.as_ref());
            let model_label = Some(opensecond_core::group_info::format_model_compute_label(
                primary.map(|p| p.device.as_str()),
                primary.map(|p| p.instance_id.as_str()),
                default_provider.as_deref(),
                default_model,
            ));
            let mut caps = BTreeSet::new();
            if let Some(ref aid) = parsed_id {
                if let Ok(tools) = agents_store.tools(aid).await {
                    for tool in tools {
                        match tool {
                            opensecond_core::agents::AgentTool::Server { name } => {
                                caps.insert(format!("tool:{name}"));
                            }
                            opensecond_core::agents::AgentTool::Mcp { name, .. } => {
                                caps.insert(format!("mcp:{name}"));
                            }
                        }
                    }
                }
                if let Ok(channels) = agents_store.channels(aid).await {
                    for channel in channels {
                        caps.insert(format!("channel:{}", channel.kind.as_str()));
                    }
                }
            }
            if core_agent.is_some_and(|a| a.worker_shell) {
                caps.insert("worker_shell".to_owned());
            }
            let role = core_agent.and_then(|a| a.role.clone());
            let notification_mode = core_agent
                .map(|a| crate::services::room_notifications::mode_to_api(a.notification_mode));
            out.push(SyncAgentSummary {
                agent_id: row.id.clone(),
                name: row.name.clone(),
                role,
                enabled: row.enabled,
                availability_status,
                principal_kind: row.principal_kind,
                home_space_id: row.home_space,
                model_label,
                capabilities: caps.into_iter().collect(),
                pending_approvals: row.pending_approvals,
                notification_mode,
                avatar: core_agent.and_then(|a| a.avatar.clone()),
                accent: core_agent.and_then(|a| a.accent.clone()),
                last_active_at: row.last_active_at.clone(),
            });
        }
        out
    }

    async fn load_room_contexts(&self, room_ids: &[RoomId]) -> BTreeMap<String, RoomContextUsage> {
        let mut out = BTreeMap::new();
        let store = self.db.room_context();
        for &rid in room_ids {
            if let Ok(Some(snap)) = store.get(rid).await {
                out.insert(
                    rid.get().to_string(),
                    crate::services::room_context::snapshot_to_api(&snap),
                );
            }
        }
        out
    }

    async fn hydrate_room_row(
        &self,
        room_id: RoomId,
    ) -> Result<Option<(RoomRow, SpaceId)>, SyncServiceError> {
        let Some(app) = self.app() else {
            return Ok(None);
        };
        let Some(room) = self.db.rooms().get(room_id).await? else {
            return Ok(None);
        };
        let snapshot = app.agent_turns().scopes().snapshot().await?;
        let space_id = snapshot
            .metas
            .get(&room_id)
            .map_or(SpaceId::PERSONAL, |m| m.space);
        let messages_store = self.db.messages();
        let (last, unread) = tokio::try_join!(
            messages_store.last_said(room_id),
            messages_store.count_unread(room.id, room.seen_through),
        )?;
        let notif = self
            .db
            .room_notifications()
            .get(room_id)
            .await?
            .map(|n| n.prefs);
        let starred = app
            .agent_turns()
            .scopes()
            .store()
            .stars(opensecond_core::scope::OWNER_USER)
            .await
            .unwrap_or_default()
            .into_iter()
            .any(|(id, _)| id == room_id);
        let has_ops_target = crate::plugins::ops_host::has_ops_target_room(&self.db).await;
        let family_rooms = self.db.family().all_room_ids().await.unwrap_or_default();
        let is_family = family_rooms.contains(&room.id)
            || room.parent.is_some_and(|p| family_rooms.contains(&p));
        let mut rows = vec![build_room_row(
            &room,
            &snapshot,
            last.as_ref(),
            notif.as_ref(),
            starred,
            has_ops_target,
            is_family,
            unread,
            app.live(),
        )];
        let projects_of: BTreeMap<i64, opensecond_api::ids::ProjectId> = room
            .project
            .into_iter()
            .map(|pid| {
                (
                    room.id.get(),
                    opensecond_api::ids::ProjectId::new(pid.get()),
                )
            })
            .collect();
        let thread_opt = Box::pin(
            app.canonical_threads()
                .detail(&room_id.get().to_string(), None),
        )
        .await
        .ok()
        .map(|d| d.summary);
        let threads_slice = thread_opt.as_slice();
        let default_provider_driver = app
            .agent_provider()
            .status()
            .await
            .ok()
            .and_then(|s| s.provider.map(|p| p.as_str().to_owned()));
        fill_live_room_metadata(
            &app,
            &mut rows,
            &projects_of,
            threads_slice,
            default_provider_driver.as_deref(),
            self.clock.now(),
        )
        .await;
        Ok(rows.pop().map(|row| (row, space_id)))
    }

    async fn hydrate_sync_messages_map(
        &self,
        mut by_room: BTreeMap<RoomId, Vec<Message>>,
        scope: &SyncAccessScope,
        now: Timestamp,
    ) -> Result<BTreeMap<String, Vec<SyncMessage>>, DbError> {
        let mut out = BTreeMap::new();
        for (room_id, mut msgs) in std::mem::take(&mut by_room) {
            msgs.retain(|m| scope.allows_message(room_id, m.id, m.created_at));
            if msgs.is_empty() {
                continue;
            }
            msgs.sort_by_key(|m| m.id.get());
            let hydrated = self.hydrate_chat_messages(&msgs, now).await?;
            let entries: Vec<SyncMessage> = msgs
                .into_iter()
                .zip(hydrated)
                .map(|(core_msg, chat_msg)| SyncMessage {
                    client_id: core_msg.client_id,
                    is_guest_authored: core_msg.author_is_guest,
                    message: chat_msg,
                })
                .collect();
            out.insert(room_id.get().to_string(), entries);
        }
        Ok(out)
    }

    async fn hydrate_chat_messages(
        &self,
        messages: &[Message],
        now: Timestamp,
    ) -> Result<Vec<ChatMessage>, DbError> {
        let ids: Vec<MessageId> = messages.iter().map(|m| m.id).collect();
        let messages_store = self.db.messages();
        let files_store = self.db.files();
        let pinned_store = self.db.pinned_messages();
        let (quotes_map, files_map, pinned_ids) = tokio::try_join!(
            messages_store.quotes(&ids),
            files_store.of_messages(&ids),
            pinned_store.pinned_ids_in(&ids),
        )?;
        let quote_target_ids: Vec<MessageId> = quotes_map
            .values()
            .flat_map(|v| v.iter().map(|q| q.target))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let quoted_msgs = if quote_target_ids.is_empty() {
            Vec::new()
        } else {
            self.db.messages().get_many(&quote_target_ids).await?
        };
        let mut lines = chat_lines(
            messages,
            &quoted_msgs,
            &quotes_map,
            &BTreeMap::new(),
            &files_map,
            &pinned_ids,
            now,
        );
        fill_recalled_from(&messages_store, &mut lines).await;
        if let Err(error) =
            crate::services::message_blocks::fill(&self.db.message_blocks(), &mut lines).await
        {
            tracing::warn!(%error, "sync message_blocks enrichment failed");
        }
        if let Err(error) =
            crate::services::suggested_replies::fill(&self.db.suggested_replies(), &mut lines).await
        {
            tracing::warn!(%error, "sync suggested_replies enrichment failed");
        }
        if let Err(error) =
            crate::services::proposals::fill(&self.db.message_proposals(), &mut lines).await
        {
            tracing::warn!(%error, "sync message_proposals enrichment failed");
        }
        if lines.iter().any(|l| l.mine) {
            let room_ids: BTreeSet<i64> = messages.iter().map(|m| m.room.get()).collect();
            let mut queued_ids = BTreeSet::new();
            if let Ok(rows) = self.db.settings().list_prefix("threadQueued:").await {
                for (key, raw_json) in rows {
                    if key
                        .strip_prefix("threadQueued:")
                        .and_then(|s| s.parse::<i64>().ok())
                        .is_some_and(|rid| room_ids.contains(&rid))
                        && let Ok(entries) = serde_json::from_str::<
                            Vec<crate::services::task_threads::QueuedThreadTurn>,
                        >(&raw_json)
                    {
                        queued_ids.extend(entries.into_iter().map(|e| e.message_id));
                    }
                }
            }
            if !queued_ids.is_empty() {
                for line in &mut lines {
                    if line.mine && queued_ids.contains(&line.id.get()) {
                        line.queued = true;
                    }
                }
            }
        }
        Ok(lines)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "hydrates one SSE v=5 typed event across all entity kinds from sync_changes"
    )]
    async fn hydrate_live_event(
        &self,
        row: &StoredSyncChange,
        msg_rows: &BTreeMap<MessageId, Message>,
    ) -> Result<Option<SyncLiveEvent>, DbError> {
        let Some(app) = self.app() else {
            return Ok(None);
        };
        let now = self.clock.now();
        match row.entity_kind {
            SyncEntityKind::Message => {
                let Ok(id) = row.entity_id.parse::<i64>().map(MessageId::new) else {
                    return Ok(None);
                };
                if row.op == SyncOp::Delete {
                    return Ok(None);
                }
                let Some(msg) = msg_rows.get(&id) else {
                    return Ok(None);
                };
                let mut hydrated = self
                    .hydrate_chat_messages(std::slice::from_ref(msg), now)
                    .await?;
                let Some(chat_msg) = hydrated.pop() else {
                    return Ok(None);
                };
                Ok(Some(SyncLiveEvent::ChatMessage {
                    seq: row.seq,
                    room_id: msg.room,
                    space_id: row.space_id,
                    message_id: msg.id,
                    created_at: msg.created_at,
                    turn: None,
                    agent_id: msg.author_agent_id.as_ref().map(|a| a.as_str().to_owned()),
                    agent_name: None,
                    client_id: msg.client_id.clone(),
                    is_guest_authored: msg.author_is_guest,
                    message: Box::new(chat_msg),
                }))
            }
            SyncEntityKind::Agent => {
                let deleted = row.op == SyncOp::Delete;
                let agent = if deleted {
                    None
                } else if let Ok(aid) = AgentId::parse(&row.entity_id) {
                    app.agents().row_for(&aid).await.ok().flatten()
                } else {
                    None
                };
                Ok(Some(SyncLiveEvent::AgentUpdated {
                    space_id: row.space_id,
                    payload: Box::new(AgentUpdatedEvent {
                        seq: row.seq,
                        agent_id: row.entity_id.clone(),
                        deleted: deleted || agent.is_none(),
                        agent,
                    }),
                }))
            }
            SyncEntityKind::Room => {
                let Ok(rid) = row.entity_id.parse::<i64>().map(RoomId::new) else {
                    return Ok(None);
                };
                let deleted = row.op == SyncOp::Delete;
                let (room, space_id) = if deleted {
                    (None, row.space_id)
                } else {
                    match self.hydrate_room_row(rid).await {
                        Ok(Some((r, sp))) => (Some(r), Some(sp)),
                        _ => (None, row.space_id),
                    }
                };
                Ok(Some(SyncLiveEvent::RoomUpdated {
                    space_id,
                    payload: Box::new(RoomUpdatedEvent {
                        seq: row.seq,
                        room_id: room_to_api(rid),
                        deleted: deleted || room.is_none(),
                        room,
                    }),
                }))
            }
            SyncEntityKind::RoomMember => {
                let Some(rid) = row.room_id else {
                    return Ok(None);
                };
                let removed_agent_id = (row.op == SyncOp::Delete)
                    .then(|| row.entity_id.split_once(':').map(|(_, aid)| aid.to_owned()))
                    .flatten();
                let group_info = app.group_info().get_info(rid).await.ok();
                let members = group_info.as_ref().map(|g| g.members.clone());
                Ok(Some(SyncLiveEvent::GroupInfoUpdated {
                    space_id: row.space_id,
                    payload: Box::new(GroupInfoUpdatedEvent {
                        seq: row.seq,
                        room_id: room_to_api(rid),
                        group_info,
                        members,
                        member: None,
                        removed_agent_id,
                    }),
                }))
            }
            SyncEntityKind::Thread => {
                let Ok(tid) = row.entity_id.parse::<i64>().map(RoomId::new) else {
                    return Ok(None);
                };
                let deleted = row.op == SyncOp::Delete;
                let thread = if deleted {
                    None
                } else {
                    Box::pin(app.canonical_threads().detail(&tid.get().to_string(), None))
                        .await
                        .ok()
                        .map(|d| d.summary)
                };
                Ok(Some(SyncLiveEvent::ThreadUpdated {
                    space_id: row.space_id,
                    payload: Box::new(ThreadUpdatedEvent {
                        seq: row.seq,
                        thread_id: room_to_api(tid),
                        deleted: deleted || thread.is_none(),
                        thread,
                        change_kind: None,
                    }),
                }))
            }
            SyncEntityKind::Approval => {
                let Ok(aid) = row.entity_id.parse::<i64>().map(ApprovalId::new) else {
                    return Ok(None);
                };
                let deleted = row.op == SyncOp::Delete;
                let approval = if deleted {
                    None
                } else {
                    app.approvals().approval(aid).await.ok()
                };
                Ok(Some(SyncLiveEvent::ApprovalUpdated {
                    space_id: row.space_id,
                    payload: Box::new(ApprovalUpdatedEvent {
                        seq: row.seq,
                        approval_id: opensecond_api::ids::ApprovalId::new(aid.get()),
                        deleted: deleted || approval.is_none(),
                        approval,
                    }),
                }))
            }
            SyncEntityKind::Space => {
                let Ok(sid) = row.entity_id.parse::<i64>().map(SpaceId::new) else {
                    return Ok(None);
                };
                let deleted = row.op == SyncOp::Delete;
                let space = if deleted {
                    None
                } else {
                    self.db.spaces().get(sid).await?.as_ref().map(space_to_view)
                };
                Ok(Some(SyncLiveEvent::SpaceUpdated {
                    payload: Box::new(SpaceUpdatedEvent {
                        seq: row.seq,
                        space_id: sid.get(),
                        deleted: deleted || space.is_none(),
                        space,
                    }),
                }))
            }
            SyncEntityKind::EntityCache => Ok(None),
        }
    }
}

fn build_group_summary(
    room: &Room,
    snapshot: &ScopeSnapshot,
    member_views: &[GroupMemberView],
) -> SyncGroupSummary {
    let agent_count = crate::services::group_info::saturating_u32(member_views.len());
    let guest_count = crate::services::group_info::saturating_u32(
        member_views.iter().filter(|m| m.is_guest).count(),
    );
    let external_count =
        crate::services::group_info::saturating_u32(snapshot.external_of(room.id).count());
    let member_count = 1_u32
        .saturating_add(agent_count)
        .saturating_add(external_count);
    let brief_preview = room
        .group_brief
        .as_deref()
        .map(one_line)
        .filter(|s| !s.is_empty())
        .map(|s| preview(&s, GROUP_BRIEF_PREVIEW_CHARS));
    let brief_version = u32::try_from(room.group_brief_version.max(0)).unwrap_or(0);
    let members = member_views
        .iter()
        .map(|m| SyncGroupMemberSummary {
            agent_id: m.agent_id.clone(),
            name: m.name.clone(),
            role: m.role.clone(),
            mode: m.mode,
            is_lead: m.is_lead,
            is_guest: m.is_guest,
            availability_status: m.availability_status,
        })
        .collect();
    SyncGroupSummary {
        room_id: room_to_api(room.id),
        member_count,
        agent_count,
        guest_count,
        lead_agent_id: room
            .lead_agent_id
            .as_ref()
            .map(|id| ConfiguredAgentId::new(id.as_str())),
        brief_preview,
        brief_version,
        members,
    }
}

fn api_entity_kind(kind: SyncEntityKind) -> ApiSyncEntityKind {
    match kind {
        SyncEntityKind::Space => ApiSyncEntityKind::Space,
        SyncEntityKind::Room => ApiSyncEntityKind::Room,
        SyncEntityKind::Agent => ApiSyncEntityKind::Agent,
        SyncEntityKind::RoomMember => ApiSyncEntityKind::RoomMember,
        SyncEntityKind::Message => ApiSyncEntityKind::Message,
        SyncEntityKind::Thread => ApiSyncEntityKind::Thread,
        SyncEntityKind::Approval => ApiSyncEntityKind::Approval,
        SyncEntityKind::EntityCache => ApiSyncEntityKind::EntityCache,
    }
}

fn space_to_view(space: &Space) -> SpaceView {
    SpaceView {
        id: space.id.get(),
        name: space.name.clone(),
        kind: space.kind.as_str().to_owned(),
        personal: space.is_personal(),
        slug: space.slug.clone(),
        description: space.description.clone(),
        accent: space.accent.clone(),
        default_model: space.default_model.clone(),
        home: space.home.map(RoomId::get),
        created_at: timestamp_to_api(space.created_at),
    }
}

async fn fill_live_room_metadata(
    app: &AppState,
    rooms: &mut [RoomRow],
    projects_of: &BTreeMap<i64, opensecond_api::ids::ProjectId>,
    threads: &[ThreadSummary],
    default_provider_driver: Option<&str>,
    now: Timestamp,
) {
    if rooms.is_empty() {
        return;
    }
    if let Ok(plan) = app.tasks().plan_state_for(true).await {
        let today = now.to_zoned_datetime(app.tasks().zone().clone()).date();
        crate::services::room_asks::fill(rooms, projects_of, &plan.projects, &plan.issues, today);
    }
    let room_overrides: BTreeMap<RoomId, opensecond_core::compute::RoomComputeOverride> =
        if let [single] = rooms {
            match app
                .compute()
                .get_room_override(RoomId::new(single.id.get()))
                .await
            {
                Ok(Some(ov)) => BTreeMap::from([(ov.room_id, ov)]),
                Ok(None) => BTreeMap::new(),
                Err(error) => {
                    tracing::debug!(%error, "sync: failed to read room compute override");
                    BTreeMap::new()
                }
            }
        } else {
            match app.compute().list_room_overrides().await {
                Ok(list) => list.into_iter().map(|ov| (ov.room_id, ov)).collect(),
                Err(error) => {
                    tracing::debug!(%error, "sync: failed to read room compute overrides");
                    BTreeMap::new()
                }
            }
        };
    crate::services::room_meta::enrich_room_rows(
        rooms,
        &crate::services::room_meta::RoomMetaContext {
            live: app.live(),
            room_targets: app.room_targets(),
            runners: app.runners(),
            threads,
            room_overrides: &room_overrides,
            default_provider_driver,
            now,
        },
    )
    .await;
}

fn populate_agents_last_active_at(
    agents: &mut [AgentRow],
    room_last_at: &BTreeMap<i64, opensecond_api::time::Timestamp>,
    threads: &[ThreadSummary],
) {
    let mut thread_last_by_agent: BTreeMap<String, opensecond_api::time::Timestamp> =
        BTreeMap::new();
    for thread in threads {
        let Some(agent_id) = thread
            .assignee_agent_id
            .as_ref()
            .map(ConfiguredAgentId::as_str)
            .or(thread.agent_id.as_deref())
        else {
            continue;
        };
        let ts = match thread.last_at.as_ref() {
            Some(last_at) if last_at > &thread.updated_at => last_at,
            _ => &thread.updated_at,
        };
        if let Some(existing) = thread_last_by_agent.get_mut(agent_id) {
            if ts > existing {
                existing.clone_from(ts);
            }
        } else {
            thread_last_by_agent.insert(agent_id.to_owned(), ts.clone());
        }
    }
    for agent in agents {
        let mut best = agent.last_active_at.clone();
        if let Some(dm_id) = agent.dm_room_id.or(agent.room)
            && let Some(ts) = room_last_at.get(&dm_id.get())
            && best.as_ref().is_none_or(|cur| ts > cur)
        {
            best = Some(ts.clone());
        }
        if let Some(ts) = thread_last_by_agent.get(agent.id.as_str())
            && best.as_ref().is_none_or(|cur| ts > cur)
        {
            best = Some(ts.clone());
        }
        agent.last_active_at = best;
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "assembles a RoomRow from pre-fetched room metadata, unread count, live turns, and scope snapshot"
)]
fn build_room_row(
    room: &Room,
    snapshot: &ScopeSnapshot,
    last: Option<&Message>,
    notifs: Option<&opensecond_core::room_notifications::RoomNotificationPrefs>,
    starred: bool,
    has_ops_target: bool,
    is_family: bool,
    unread: u64,
    live_hub: &crate::services::live::LiveHub,
) -> RoomRow {
    let archived = room.is_archived() && !room.is_main();
    let live = live_hub.now(room.id);
    let working: Vec<String> = live
        .iter()
        .chain(live_hub.lanes(room.id).iter())
        .filter_map(|entry| entry.agent_id.clone())
        .collect();
    let meta = snapshot.metas.get(&room.id);
    let roster_agents = snapshot
        .stored
        .get(&room.id)
        .filter(|v| !v.is_empty())
        .map(|entries| {
            entries
                .iter()
                .map(|e| {
                    let record = snapshot.agents.get(&e.agent);
                    opensecond_api::scopes::ScopeAgent {
                        agent: e.agent.as_str().to_owned(),
                        name: record.map(|a| a.name.clone()),
                        mode: e.mode.as_str().to_owned(),
                        is_lead: Some(room.lead_agent_id.as_ref() == Some(&e.agent)),
                        lane_policy: e.lane_policy.as_str().to_owned(),
                        role: e.role.as_str().to_owned(),
                        share_past_messages: Some(e.share_past_messages),
                        is_guest: Some(e.role.is_guest()),
                        home_space: record.map(|a| a.home_space.get()),
                        home_space_name: None,
                        joined_at: Some(timestamp_to_api(e.added_at)),
                        principal_kind: record.map(|a| {
                            crate::services::agents::wire::principal_kind_to_api(a.principal_kind)
                        }),
                    }
                })
                .collect()
        });
    let api_notifs: Option<ApiRoomNotificationPrefs> =
        notifs.filter(|p| !p.is_default()).map(prefs_to_api);
    RoomRow {
        id: room_to_api(room.id),
        name: room.name.clone(),
        project: None,
        goal: None,
        active: !archived,
        status: if archived {
            ProjectStatus::Archived
        } else {
            ProjectStatus::Active
        },
        paused_until: None,
        unread: if archived {
            0
        } else {
            u32::try_from(unread).unwrap_or(u32::MAX)
        },
        needs: 0,
        ask: None,
        ask_id: None,
        busy: live.is_some() || !working.is_empty(),
        doing: live.and_then(|entry| entry.doing),
        working,
        last: last.map(|m| preview(&one_line(&m.text), ROOM_LAST_PREVIEW_CHARS)),
        last_at: last.map(|m| timestamp_to_api(m.created_at)),
        last_mine: last.is_some_and(|m| m.author == Author::User),
        last_id: last.map(|m| message_to_api(m.id)),
        parent: room.parent.map(room_to_api),
        task: room.task.map(crate::convert::task_to_api),
        anchor: room.anchor.map(message_to_api),
        notifications: api_notifs,
        space: meta.map(|m| m.space.get()),
        visibility: meta.map(|m| m.visibility.as_str().to_owned()),
        kind: meta.map(|m| m.lifetime.as_str().to_owned()),
        starred: Some(starred),
        agents: roster_agents,
        external_connections: None,
        group_brief: room.group_brief.clone(),
        group_brief_version: u32::try_from(room.group_brief_version.max(0)).unwrap_or(0),
        group_brief_updated_by: room.group_brief_updated_by.clone(),
        lead_agent_id: room
            .lead_agent_id
            .as_ref()
            .map(|id| ConfiguredAgentId::new(id.as_str())),
        can_report: has_ops_target && !archived && !is_family,
        assigned_agent_id: None,
        provider_driver: None,
        project_name: None,
        device_name: None,
        device_online: None,
        device_last_seen: None,
        device_is_cloud: false,
        branch: None,
        worktree: false,
        diff_added: None,
        diff_removed: None,
        diff_files: None,
        pr_number: None,
        pr_state: None,
        settled: false,
    }
}

/// RFC 9110 weak `ETag` comparison supporting comma-separated tags and `*`.
#[must_use]
pub fn weak_etag_matches(header_value: &str, candidate: &str) -> bool {
    let cand = strip_weak_tag(candidate);
    header_value.split(',').any(|part| {
        let trimmed = part.trim();
        trimmed == "*" || strip_weak_tag(trimmed) == cand
    })
}

/// Selects rooms whose recent messages are hydrated on `/api/sync` bootstrap/reset:
/// honors `requested_rooms` first, then fills up to `cap` with unarchived visible rooms
/// (channels, DMs, and active/recent task threads) that have at least one visible message,
/// ordered by newest activity descending.
fn select_bootstrap_message_rooms(
    requested_rooms: &[RoomId],
    visible_rooms: &[&Room],
    last_per_room: &BTreeMap<RoomId, Vec<Message>>,
    threads: &[ThreadSummary],
    scope: &SyncAccessScope,
    cap: usize,
) -> Vec<RoomId> {
    let mut selected: Vec<RoomId> = Vec::with_capacity(cap);
    for &rid in requested_rooms {
        if selected.len() >= cap {
            return selected;
        }
        if scope.allows_room(rid) && !selected.contains(&rid) {
            selected.push(rid);
        }
    }

    let mut thread_activity: BTreeMap<RoomId, Timestamp> = BTreeMap::new();
    for t in threads {
        let rid = RoomId::new(t.id.get());
        let raw_ts = t.last_at.as_ref().unwrap_or(&t.updated_at);
        if let Ok(ts) = raw_ts.as_str().parse::<Timestamp>() {
            thread_activity
                .entry(rid)
                .and_modify(|prev| {
                    if ts > *prev {
                        *prev = ts;
                    }
                })
                .or_insert(ts);
        }
    }

    let mut candidates: Vec<(Timestamp, i64, RoomId)> = Vec::new();
    for r in visible_rooms {
        if r.is_archived() || selected.contains(&r.id) {
            continue;
        }
        let Some(last) = last_per_room
            .get(&r.id)
            .and_then(|v| v.last())
            .filter(|m| scope.allows_message(r.id, m.id, m.created_at))
        else {
            continue;
        };
        let activity_at = thread_activity
            .get(&r.id)
            .copied()
            .map_or(last.created_at, |t_ts| t_ts.max(last.created_at));
        candidates.push((activity_at, last.id.get(), r.id));
    }

    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    for (_, _, rid) in candidates {
        if selected.len() >= cap {
            break;
        }
        selected.push(rid);
    }
    selected
}

fn strip_weak_tag(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.strip_prefix("W/").unwrap_or(trimmed)
}

pub(crate) async fn fill_recalled_from(
    messages_store: &opensecond_db::MessageStore,
    lines: &mut [ChatMessage],
) {
    if lines.is_empty() {
        return;
    }
    let ids: Vec<MessageId> = lines
        .iter()
        .map(|line| MessageId::new(line.id.get()))
        .collect();
    let map = match messages_store.recalled_from_for_messages(&ids).await {
        Ok(map) => map,
        Err(error) => {
            tracing::warn!(%error, "failed to load message memory attributions");
            return;
        }
    };
    if map.is_empty() {
        return;
    }
    for line in lines {
        let id = MessageId::new(line.id.get());
        if let Some(json) = map.get(&id) {
            line.recalled_from = crate::services::chat::parse_recalled_from(Some(json.as_str()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensecond_api::execution::{
        AttentionSurface, ExecutionActivity, ThreadGroup, ThreadState, ThreadStatus,
    };
    use opensecond_core::memory::recall::HistoryCutoff;

    fn test_room(id: i64, archived: bool) -> Room {
        let now = "2026-12-20T00:00:00Z".parse::<Timestamp>().unwrap();
        Room {
            id: RoomId::new(id),
            name: format!("room-{id}"),
            created_at: now,
            seen_at: None,
            seen_through: None,
            project: None,
            parent: (id != 1).then_some(RoomId::MAIN),
            task: None,
            anchor: None,
            archived_at: archived.then_some(now),
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        }
    }

    fn test_msg(room_id: i64, msg_id: i64, at: &str) -> Message {
        Message {
            id: MessageId::new(msg_id),
            room: RoomId::new(room_id),
            author: Author::User,
            text: format!("msg-{msg_id}"),
            created_at: at.parse::<Timestamp>().unwrap(),
            reply_to: None,
            author_agent_id: None,
            author_is_guest: false,
            client_id: None,
            hop: 0,
            run_id: None,
        }
    }

    fn test_thread(room_id: i64, updated_at: &str, last_at: Option<&str>) -> ThreadSummary {
        ThreadSummary {
            id: room_to_api(RoomId::new(room_id)),
            handle: format!("thread-{room_id}"),
            title: format!("Thread {room_id}"),
            space_id: 1,
            channel_id: room_to_api(RoomId::MAIN),
            parent_thread_id: None,
            anchor_message_id: None,
            anchor_preview: None,
            status: ThreadStatus::Active,
            activity: ExecutionActivity::Idle,
            work_state: None,
            thread_group: ThreadGroup::Working,
            thread_state: ThreadState::Running,
            surface: AttentionSurface::HomeDirect,
            drawer_lead: None,
            status_label: "Working".to_owned(),
            status_summary: String::new(),
            phase: None,
            agent_id: None,
            assignee_kind: None,
            assignee_agent_id: None,
            fence_token: None,
            pinned: false,
            unread: 0,
            replies: 1,
            last_message: Some("hi".to_owned()),
            last_at: last_at.map(opensecond_api::time::Timestamp::new),
            created_at: opensecond_api::time::Timestamp::new("2026-12-20T00:00:00Z"),
            updated_at: opensecond_api::time::Timestamp::new(updated_at),
            work: None,
            execution: None,
            work_item: None,
        }
    }

    #[test]
    fn select_bootstrap_message_rooms_sorts_by_recency_threads_and_skips_empty_or_archived() {
        let r1 = test_room(1, false);
        let r2 = test_room(2, false);
        let r3 = test_room(3, true); // archived
        let r4 = test_room(4, false); // empty
        let r5 = test_room(5, false); // task thread with newer updated_at
        let r6 = test_room(6, false); // explicitly requested
        let visible = vec![&r1, &r2, &r3, &r4, &r5, &r6];

        let mut last_per_room = BTreeMap::new();
        last_per_room.insert(
            RoomId::new(1),
            vec![test_msg(1, 10, "2026-12-20T10:00:00Z")],
        );
        last_per_room.insert(
            RoomId::new(2),
            vec![test_msg(2, 20, "2026-12-20T12:00:00Z")],
        );
        last_per_room.insert(
            RoomId::new(3),
            vec![test_msg(3, 30, "2026-12-20T15:00:00Z")],
        );
        last_per_room.insert(
            RoomId::new(5),
            vec![test_msg(5, 50, "2026-12-20T11:00:00Z")],
        );
        last_per_room.insert(
            RoomId::new(6),
            vec![test_msg(6, 60, "2026-12-20T09:00:00Z")],
        );

        let threads = vec![test_thread(5, "2026-12-20T14:00:00Z", None)];

        let picked = select_bootstrap_message_rooms(
            &[RoomId::new(6)],
            &visible,
            &last_per_room,
            &threads,
            &SyncAccessScope::OwnerWorkspace,
            3,
        );
        // Requested room 6 first, then thread 5 (updated 14:00), then room 2 (12:00).
        // Archived room 3 and empty room 4 are excluded.
        assert_eq!(picked, vec![RoomId::new(6), RoomId::new(5), RoomId::new(2)]);
    }

    #[test]
    fn select_bootstrap_message_rooms_enforces_scoped_message_cutoff() {
        let r1 = test_room(1, false);
        let r2 = test_room(2, false);
        let visible = vec![&r1, &r2];
        let mut last_per_room = BTreeMap::new();
        last_per_room.insert(RoomId::new(1), vec![test_msg(1, 5, "2026-12-20T10:00:00Z")]);
        last_per_room.insert(
            RoomId::new(2),
            vec![test_msg(2, 100, "2026-12-20T09:00:00Z")],
        );

        let guest = AgentId::parse("guest").unwrap();
        let mut room_scopes = BTreeMap::new();
        room_scopes.insert(
            RoomId::new(1),
            ReadableScope::GuestRoom {
                room: RoomId::new(1),
                agent_id: guest.clone(),
                cutoff: Some(HistoryCutoff::AfterMessage(MessageId::new(10))),
            },
        );
        room_scopes.insert(
            RoomId::new(2),
            ReadableScope::GuestRoom {
                room: RoomId::new(2),
                agent_id: guest.clone(),
                cutoff: None,
            },
        );
        let scope = SyncAccessScope::Scoped {
            agent: guest,
            home_space: None,
            room_scopes,
        };
        let picked = select_bootstrap_message_rooms(
            &[],
            &visible,
            &last_per_room,
            &[],
            &scope,
            MAX_SYNC_ROOMS,
        );
        // Room 1's latest message (id=5) is before cutoff (10), so it must not be selected.
        assert_eq!(picked, vec![RoomId::new(2)]);
    }

    #[test]
    fn format_chat_message_sse_handles_threshold_compression_and_incompressible_fallback() {
        use base64::Engine as _;

        // 1. Small payload (<= 2,048 bytes) remains plain chat_message even with zstd enabled.
        let small_json = r#"{"text":"short"}"#.to_owned();
        let (small_event, small_payload) =
            encode_chat_message_sse_payload(small_json.clone(), Some(SseCompressMode::Zstd));
        assert_eq!(small_event, MESSAGE_EVENT);
        assert_eq!(small_payload, small_json);

        // 2. Large compressible payload (> 2,048 bytes) emits event: zstd with >= 3x shrink.
        let raw_large = serde_json::json!({
            "seq": 99,
            "text": "## Section\n\n- Reviewed item with no blockers.\n".repeat(120)
        })
        .to_string();
        assert!(raw_large.len() > SSE_COMPRESS_MIN_BYTES);
        let (compressed_event, wrapped) =
            encode_chat_message_sse_payload(raw_large.clone(), Some(SseCompressMode::Zstd));
        assert_eq!(compressed_event, ZSTD_FRAME_EVENT);
        assert!(
            wrapped.len() * 3 < raw_large.len(),
            "expected >= 3x shrinkage (wrapped={} raw={})",
            wrapped.len(),
            raw_large.len()
        );
        let frame: CompressedSseFrame = serde_json::from_str(&wrapped).unwrap();
        assert_eq!(frame.event, MESSAGE_EVENT);
        assert_eq!(frame.encoding, "zstd");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&frame.data)
            .unwrap();
        let decoded = zstd::stream::decode_all(&bytes[..]).unwrap();
        assert_eq!(String::from_utf8(decoded).unwrap(), raw_large);

        // 3. Large incompressible payload (> 2,048 bytes) falls back to plain chat_message.
        let mut state: u64 = 0x1234_5678_9abc_def0;
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!#$%&()*+,-./:;<=>?@[]^_`{|}~";
        let mut noise = String::with_capacity(3_000);
        for _ in 0..3_000 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let idx = ((state >> 32) as usize) % alphabet.len();
            noise.push(alphabet[idx] as char);
        }
        let raw_noise = serde_json::json!({ "text": noise }).to_string();
        assert!(raw_noise.len() > SSE_COMPRESS_MIN_BYTES);
        let (fallback_event, fallback_payload) =
            encode_chat_message_sse_payload(raw_noise.clone(), Some(SseCompressMode::Zstd));
        assert_eq!(fallback_event, MESSAGE_EVENT);
        assert_eq!(fallback_payload, raw_noise);

        // 4. Non-opting client (compress == None) leaves large payload untouched.
        let (plain_event, plain_payload) = encode_chat_message_sse_payload(raw_large.clone(), None);
        assert_eq!(plain_event, MESSAGE_EVENT);
        assert_eq!(plain_payload, raw_large);
    }
}
