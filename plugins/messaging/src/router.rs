//! Message intake routing bridge built on `opensecond-route`.
//!
//! Every inbound chat discovered by [`super::news::News`] passes through this zero-I/O decision
//! pipeline before any message body is read, transcribed, or dispatched to a room:
//!
//! - **Stage 0 (`TrustLattice`):** enforces [`INTAKE_PRIVACY`]. Chats or sources marked
//!   local-only receive `TrustLabel { secrecy: Secrecy::PersonalPrivate, cloud_allowed: false }`
//!   so `opensecond_route::Admissible<IntakeAction>` compiles out every cloud destination
//!   ([`IntakeAction::RouteMain`] and cloud [`IntakeAction::RouteRoom`]) before rules or scorers
//!   run.
//! - **Stage 1 (`RuleTable`):** routes deterministically to owning Space/Channel/Project rooms
//!   from explicit overrides, WhatsApp room links, person-card project/Space links,
//!   `connector_routing_rules`, and `space_bindings` instead of dumping everything into
//!   `RoomId::MAIN`.
//! - **Stage 2 (`RoomProfileScorer`):** a zero-cloud, deterministic TF-IDF scorer compares the
//!   chat's own metadata (name, channel, correspondent, person-card project, topic hints) with
//!   each admitted room's profile (its name, its Space's name, slug and description, its
//!   project, and the agents working in that Space). It only ever sees the `Admissible` set, so
//!   for a local-only chat the cloud rooms and Main were already compiled out at Stage 0.
//! - **Stage 3 (`SplitConformalGate`):** a room is committed only when it clearly wins; weak or
//!   ambiguous matches abstain, so unassigned cloud-allowed chats fail safe to
//!   [`IntakeAction::RouteMain`]; local-only chats, abstentions without an admitted fallback,
//!   and denials fail closed to [`IntakeAction::SilentIndex`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use opensecond_core::messaging::whatsapp::WaChat;
use opensecond_core::messaging::{mail, slack};
use opensecond_core::room::Room;
use opensecond_core::scope::{OWNER_USER, ScopeMeta};
use opensecond_core::space::Space;
use opensecond_core::task::board::Project;
use opensecond_core::{RoomId, SpaceId};
use opensecond_route::{
    Admissible, AttributeMatcher, BanditCalibrator, Candidate, DecisionEngine, DecisionTrace,
    Integrity, RouteOutcome, RouteRequest, RoutingAttributes, Rule, RuleAction, RuleTable,
    ScoreDistribution, Secrecy, SemanticScorer, SinkClearance, SplitConformalGate, TrustLabel,
    TrustLattice,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::host::{ConnectorRoutingRule, IntakeRoutingStorage, MessagingStorageError, SettingKey};

/// Setting key storing per-chat/per-source privacy classifications and explicit room overrides.
pub const INTAKE_PRIVACY: SettingKey<IntakePrivacyConfig> = SettingKey::new("intakePrivacy");

/// Persisted intake privacy and routing overrides.
///
/// All collections default to empty so existing installations keep working with zero migrations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntakePrivacyConfig {
    /// Exact chat IDs that must never leave local storage for cloud rooms or `RoomId::MAIN`.
    #[serde(default)]
    pub local_only_chats: BTreeSet<String>,
    /// Transport, raw source, or account keys (e.g. `"whatsapp"`, `"imessage"`, `"gmail:home"`)
    /// that must never leave local storage for cloud rooms or `RoomId::MAIN`.
    #[serde(default)]
    pub local_only_sources: BTreeSet<String>,
    /// Room IDs explicitly cleared as local-only sinks (`allows_cloud = false`).
    /// Rooms not listed here are treated as cloud-backed (`allows_cloud = true`).
    #[serde(default)]
    pub local_only_rooms: BTreeSet<i64>,
    /// Explicit chat ID to destination room ID overrides (highest Stage 1 priority).
    #[serde(default)]
    pub chat_room_overrides: BTreeMap<String, i64>,
    /// Explicit transport/account key to destination room ID overrides.
    #[serde(default)]
    pub source_room_overrides: BTreeMap<String, i64>,
}

/// Candidate destination produced by the intake routing engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IntakeAction {
    /// Keep locally without emitting any room event (always local-only safe).
    SilentIndex,
    /// Route to a specific owner room, marked local-only or cloud-backed.
    RouteRoom {
        /// Destination room ID.
        room_id: RoomId,
        /// Whether this destination transmits or persists data in cloud infrastructure.
        cloud_allowed: bool,
    },
    /// Fallback route to `RoomId::MAIN` (cloud-backed).
    RouteMain,
}

impl IntakeAction {
    /// Stage 0 DIFC sink clearance for this destination.
    #[must_use]
    pub fn clearance(self) -> SinkClearance<String> {
        match self {
            Self::SilentIndex
            | Self::RouteRoom {
                cloud_allowed: false,
                ..
            } => SinkClearance::new(Secrecy::PersonalPrivate, false, OWNER_USER.to_owned()),
            Self::RouteRoom {
                cloud_allowed: true,
                ..
            }
            | Self::RouteMain => SinkClearance::new(Secrecy::Internal, true, OWNER_USER.to_owned()),
        }
    }

    /// Whether this destination sends data to cloud infrastructure.
    #[must_use]
    pub const fn allows_cloud(self) -> bool {
        match self {
            Self::SilentIndex => false,
            Self::RouteRoom { cloud_allowed, .. } => cloud_allowed,
            Self::RouteMain => true,
        }
    }

    /// Destination room ID, or `None` for [`Self::SilentIndex`].
    #[must_use]
    pub const fn target_room(self) -> Option<RoomId> {
        match self {
            Self::SilentIndex => None,
            Self::RouteRoom { room_id, .. } => Some(room_id),
            Self::RouteMain => Some(RoomId::MAIN),
        }
    }
}

/// Extracts the final fail-closed [`IntakeAction`] from an `opensecond-route` outcome.
///
/// Denials and abstentions without an admitted fallback always resolve to
/// [`IntakeAction::SilentIndex`], never [`IntakeAction::RouteMain`].
#[must_use]
pub fn resolved_action(outcome: &RouteOutcome<IntakeAction>) -> IntakeAction {
    match outcome {
        RouteOutcome::Routed { action, .. } => *action,
        RouteOutcome::Abstain { safe_fallback, .. } => {
            safe_fallback.unwrap_or(IntakeAction::SilentIndex)
        }
        RouteOutcome::Denied { .. } => IntakeAction::SilentIndex,
    }
}

/// Normalized chat metadata fed into Stage 0 and Stage 1 of the intake routing pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntakeEvent {
    /// Original chat ID (e.g. `"wa:1"`, `"slack:acme:#eng"`, `"email:work:cto@example.com"`).
    pub chat_id: String,
    /// Trimmed, lowercased chat ID used for case-insensitive matching.
    pub chat_id_key: String,
    /// Display name of the chat or correspondent.
    pub name: String,
    /// Normalized transport name (`"slack"`, `"email"`, `"whatsapp"`, `"imessage"`, `"sms"`).
    pub transport: String,
    /// Raw source label reported by the collector.
    pub raw_source: String,
    /// Normalized account key (`"slack:<ws>"`, `"gmail:<acct>"`, `"whatsapp:owner"`), if any.
    pub account: Option<String>,
    /// Exact `opensecond-rebac` object IDs matching `space_bindings`.
    pub connection_objects: Vec<String>,
    /// Normalized channel or correspondent key.
    pub channel: Option<String>,
    /// Normalized sender/chat name.
    pub sender: Option<String>,
    /// Whether the chat is a group channel or group DM.
    pub is_group: bool,
    /// Lowercased project name from the linked person card, if any.
    pub person_project: Option<String>,
    /// Non-Personal Space ID from the linked person card, if any.
    pub person_space: Option<SpaceId>,
    /// Extra local-only topic cues (a subject line, a group description) for Stage 2 scoring.
    /// Never sent anywhere: the scorer runs in-process.
    pub topic_hints: Vec<String>,
}

impl IntakeEvent {
    /// Builds a normalized [`IntakeEvent`] from a collector chat summary and optional card links.
    #[must_use]
    pub fn from_chat(
        chat_id: &str,
        name: &str,
        source: &str,
        is_group: bool,
        person_project: Option<&str>,
        person_space: Option<SpaceId>,
    ) -> Self {
        let trimmed_chat = chat_id.trim();
        let chat_id_key = trimmed_chat.to_lowercase();
        let trimmed_source = source.trim();
        let source_lower = trimmed_source.to_lowercase();
        let (transport, account, connection_objects, channel) =
            classify_origin(trimmed_chat, &chat_id_key, &source_lower);
        let sender = normalized_nonempty(name);
        let person_project = person_project.and_then(normalized_nonempty);
        let person_space = person_space.filter(|space| *space != SpaceId::PERSONAL);

        Self {
            chat_id: trimmed_chat.to_owned(),
            chat_id_key,
            name: name.to_owned(),
            transport,
            raw_source: trimmed_source.to_owned(),
            account,
            connection_objects,
            channel,
            sender,
            is_group,
            person_project,
            person_space,
            topic_hints: Vec::new(),
        }
    }

    /// Adds a local topic cue (a subject line, a group description) for Stage 2 scoring.
    #[must_use]
    pub fn with_topic_hint(mut self, hint: impl Into<String>) -> Self {
        self.topic_hints.push(hint.into());
        self
    }
}

impl RoutingAttributes for IntakeEvent {
    fn source(&self) -> Option<&str> {
        Some(self.transport.as_str())
    }

    fn channel(&self) -> Option<&str> {
        self.channel.as_deref()
    }

    fn account(&self) -> Option<&str> {
        self.account.as_deref()
    }

    fn sender(&self) -> Option<&str> {
        self.sender.as_deref()
    }

    fn reply_pin(&self) -> Option<&str> {
        Some(self.chat_id_key.as_str())
    }

    fn has_tag(&self, tag: &str) -> bool {
        if tag == "group" {
            return self.is_group;
        }
        if tag == "dm" {
            return !self.is_group;
        }
        if tag == "gmail" {
            return self.transport == "email";
        }
        if let Some(project) = tag.strip_prefix("project:") {
            return self.person_project.as_deref() == Some(project);
        }
        if let Some(space_id) = tag.strip_prefix("space:") {
            return self
                .person_space
                .is_some_and(|space| space.get().to_string() == space_id);
        }
        if let Some(object) = tag.strip_prefix("conn_obj:") {
            return self.connection_objects.iter().any(|item| item == object);
        }
        false
    }
}

/// Returns `true` when `event` is restricted to local-only handling under `privacy`.
#[must_use]
pub fn is_local_only(privacy: &IntakePrivacyConfig, event: &IntakeEvent) -> bool {
    if privacy
        .local_only_chats
        .iter()
        .any(|chat| chat.trim().to_lowercase() == event.chat_id_key)
    {
        return true;
    }

    if privacy.local_only_sources.is_empty() {
        return false;
    }

    let source_keys = event_source_keys(event);
    privacy.local_only_sources.iter().any(|entry| {
        let normalized = entry.trim().to_lowercase();
        !normalized.is_empty() && source_keys.iter().any(|key| key == &normalized)
    })
}

/// Builds the Stage 0 DIFC [`TrustLabel`] for `event` under `privacy`.
#[must_use]
pub fn trust_label_for(privacy: &IntakePrivacyConfig, event: &IntakeEvent) -> TrustLabel<String> {
    if is_local_only(privacy, event) {
        TrustLabel::new(
            Secrecy::PersonalPrivate,
            Integrity::Untrusted,
            [OWNER_USER.to_owned()],
            false,
        )
    } else {
        TrustLabel::new(
            Secrecy::Internal,
            Integrity::Untrusted,
            [OWNER_USER.to_owned()],
            true,
        )
    }
}

/// Point-in-time snapshot of all local policy, room, Space, project, and connector state needed to
/// build an [`IntakeRouteEngine`] with zero I/O.
#[derive(Clone, Debug, Default)]
pub struct IntakeRoutingSnapshot {
    /// Privacy policy and explicit chat/source room overrides.
    pub privacy: IntakePrivacyConfig,
    /// Owner's top-level rooms.
    pub rooms: Vec<Room>,
    /// Scope metadata for rooms (Space membership and ongoing/bounded lifetime).
    pub scopes: Vec<ScopeMeta>,
    /// Configured Spaces.
    pub spaces: Vec<Space>,
    /// Configured projects.
    pub projects: Vec<Project>,
    /// Connection-to-Space bindings from `space_bindings`.
    pub space_bindings: Vec<(String, SpaceId)>,
    /// Multi-account connector routing rules from `connector_routing_rules`.
    pub connector_routing: Vec<ConnectorRoutingRule>,
    /// Linked WhatsApp chats carrying optional destination room IDs.
    pub wa_chats: Vec<WaChat>,
    /// Rooms belonging to configured non-main agents (excluded as intake destinations).
    pub agent_rooms: BTreeSet<RoomId>,
    /// Topic cues per Space: the names of the agents working in it (Stage 2 room profiles).
    pub space_cues: BTreeMap<SpaceId, Vec<String>>,
}

/// Pre-compiled, zero-I/O intake routing engine wrapping `opensecond_route::DecisionEngine`.
#[derive(Debug)]
pub struct IntakeRouteEngine<S = RoomProfileScorer>
where
    S: SemanticScorer<IntakeEvent, IntakeAction>,
{
    privacy: IntakePrivacyConfig,
    candidates: Vec<Candidate<IntakeAction, String>>,
    engine: DecisionEngine<IntakeEvent, IntakeAction, S, String>,
}

impl IntakeRouteEngine<RoomProfileScorer> {
    /// Compiles an engine using the local [`RoomProfileScorer`] built from the same snapshot.
    #[must_use]
    pub fn from_snapshot(snapshot: &IntakeRoutingSnapshot) -> Self {
        Self::from_snapshot_with_scorer(snapshot, RoomProfileScorer::from_snapshot(snapshot))
    }
}

impl<S> IntakeRouteEngine<S>
where
    S: SemanticScorer<IntakeEvent, IntakeAction>,
{
    /// Compiles an engine with a caller-supplied Stage 2 [`SemanticScorer`].
    #[must_use]
    pub fn from_snapshot_with_scorer(snapshot: &IntakeRoutingSnapshot, scorer: S) -> Self {
        let index = SnapshotIndex::build(snapshot);
        let candidates = build_candidates(&index.active_rooms, &snapshot.privacy);
        let rules = build_rule_table(snapshot, &index);
        let gate = default_conformal_gate();

        let engine = DecisionEngine::new(
            TrustLattice::new(),
            rules,
            scorer,
            gate,
            BanditCalibrator::default(),
        );

        Self {
            privacy: snapshot.privacy.clone(),
            candidates,
            engine,
        }
    }

    /// Evaluates one inbound chat through Stages 0–3 and returns its auditable [`DecisionTrace`].
    #[must_use]
    pub fn decide(&self, event: &IntakeEvent, now_ms: i64) -> DecisionTrace<IntakeAction> {
        let label = trust_label_for(&self.privacy, event);
        let safe_fallback = if label.cloud_allowed {
            Some(IntakeAction::RouteMain)
        } else {
            Some(IntakeAction::SilentIndex)
        };
        self.engine.decide(&RouteRequest {
            ctx: event,
            label: &label,
            candidates: self.candidates.clone(),
            safe_fallback,
            context_key: event.account.as_deref(),
            now_ms,
        })
    }
}

/// Loads [`IntakeRoutingSnapshot`] from [`IntakeRoutingStorage`] and builds
/// [`IntakeRouteEngine`]s.
#[derive(Clone, Debug)]
pub struct IntakeRouter {
    storage: Arc<dyn IntakeRoutingStorage>,
}

impl IntakeRouter {
    /// Constructs a router backed by `storage`.
    #[must_use]
    pub fn new(storage: Arc<dyn IntakeRoutingStorage>) -> Self {
        Self { storage }
    }

    /// Reads the current privacy policy and routing state.
    ///
    /// Propagates storage and decoding errors instead of defaulting so privacy checks never fail
    /// open.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`] if any backing store query or privacy decode fails.
    pub async fn load_snapshot(&self) -> Result<IntakeRoutingSnapshot, MessagingStorageError> {
        let data = self.storage.load_snapshot().await?;
        let privacy = match data.privacy_json {
            Some(value) if !value.is_null() => serde_json::from_value(value).map_err(|err| {
                MessagingStorageError(format!("decode setting {}: {err}", INTAKE_PRIVACY.name()))
            })?,
            _ => IntakePrivacyConfig::default(),
        };

        Ok(IntakeRoutingSnapshot {
            privacy,
            rooms: data.rooms,
            scopes: data.scopes,
            spaces: data.spaces,
            projects: data.projects,
            space_bindings: data.space_bindings,
            connector_routing: data.connector_routing,
            wa_chats: data.wa_chats,
            agent_rooms: data.agent_rooms,
            space_cues: data.space_cues,
        })
    }

    /// Loads a fresh snapshot and compiles an [`IntakeRouteEngine`].
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`] if reading routing policy or metadata fails.
    pub async fn load_engine(&self) -> Result<IntakeRouteEngine, MessagingStorageError> {
        let snapshot = self.load_snapshot().await?;
        Ok(IntakeRouteEngine::from_snapshot(&snapshot))
    }
}

struct SnapshotIndex<'a> {
    active_rooms: Vec<&'a Room>,
    active_room_ids: BTreeSet<RoomId>,
    space_channels: BTreeMap<SpaceId, Vec<&'a Room>>,
    space_owning_room: BTreeMap<SpaceId, RoomId>,
    project_room: BTreeMap<String, RoomId>,
    room_by_name: BTreeMap<String, RoomId>,
    non_personal_spaces: Vec<&'a Space>,
}

impl<'a> SnapshotIndex<'a> {
    fn build(snapshot: &'a IntakeRoutingSnapshot) -> Self {
        let mut active_rooms: Vec<&'a Room> = snapshot
            .rooms
            .iter()
            .filter(|room| {
                !room.is_archived()
                    && !room.is_thread()
                    && !snapshot.agent_rooms.contains(&room.id)
                    && !room.is_main()
            })
            .collect();
        active_rooms.sort_by_key(|room| room.id);

        let active_room_ids: BTreeSet<RoomId> = active_rooms.iter().map(|room| room.id).collect();
        let active_by_id: BTreeMap<RoomId, &'a Room> =
            active_rooms.iter().map(|room| (room.id, *room)).collect();

        let mut space_channels: BTreeMap<SpaceId, Vec<&'a Room>> = BTreeMap::new();
        for meta in &snapshot.scopes {
            if meta.is_ongoing()
                && let Some(room) = active_by_id.get(&meta.room)
            {
                space_channels.entry(meta.space).or_default().push(*room);
            }
        }
        for channels in space_channels.values_mut() {
            channels.sort_by_key(|room| room.id);
        }

        let non_personal_spaces: Vec<&'a Space> = snapshot
            .spaces
            .iter()
            .filter(|space| !space.is_personal())
            .collect();

        let mut space_owning_room = BTreeMap::new();
        for space in &non_personal_spaces {
            let owner = space
                .home
                .filter(|home| active_room_ids.contains(home))
                .or_else(|| {
                    space_channels
                        .get(&space.id)
                        .and_then(|channels| channels.first().map(|room| room.id))
                });
            if let Some(room_id) = owner {
                space_owning_room.insert(space.id, room_id);
            }
        }

        let mut project_room = BTreeMap::new();
        for project in &snapshot.projects {
            let Some(name) = normalized_nonempty(&project.name) else {
                continue;
            };
            if let Some(room) = active_rooms
                .iter()
                .find(|room| room.project == Some(project.id))
            {
                project_room.entry(name).or_insert(room.id);
            }
        }

        let mut room_by_name = BTreeMap::new();
        for room in &active_rooms {
            if let Some(name) = normalized_nonempty(&room.name) {
                let bare = name.trim_start_matches('#');
                room_by_name.entry(name.clone()).or_insert(room.id);
                if !bare.is_empty() && bare != name {
                    room_by_name.entry(bare.to_owned()).or_insert(room.id);
                }
            }
        }

        Self {
            active_rooms,
            active_room_ids,
            space_channels,
            space_owning_room,
            project_room,
            room_by_name,
            non_personal_spaces,
        }
    }

    fn action_for(&self, room_id: RoomId, privacy: &IntakePrivacyConfig) -> Option<IntakeAction> {
        if room_id == RoomId::MAIN {
            return Some(IntakeAction::RouteMain);
        }
        if !self.active_room_ids.contains(&room_id) {
            return None;
        }
        let cloud_allowed = !privacy.local_only_rooms.contains(&room_id.get());
        Some(IntakeAction::RouteRoom {
            room_id,
            cloud_allowed,
        })
    }

    fn resolve_project_key(&self, raw_key: &str) -> Option<(RoomId, Option<SpaceId>)> {
        let key = normalized_nonempty(raw_key)?;
        let bare = key.trim_start_matches('#');
        if bare.is_empty() {
            return None;
        }

        for space in &self.non_personal_spaces {
            let slug_matches = space
                .slug
                .as_deref()
                .and_then(normalized_nonempty)
                .is_some_and(|slug| slug == bare);
            let name_matches =
                normalized_nonempty(&space.name).is_some_and(|name| name == key || name == bare);
            if (slug_matches || name_matches)
                && let Some(room_id) = self.space_owning_room.get(&space.id)
            {
                return Some((*room_id, Some(space.id)));
            }
        }

        if let Some(room_id) = self
            .project_room
            .get(&key)
            .or_else(|| self.project_room.get(bare))
        {
            return Some((*room_id, None));
        }

        self.room_by_name
            .get(&key)
            .or_else(|| self.room_by_name.get(bare))
            .map(|room_id| (*room_id, None))
    }
}

fn build_candidates(
    active_rooms: &[&Room],
    privacy: &IntakePrivacyConfig,
) -> Vec<Candidate<IntakeAction, String>> {
    let mut candidates = Vec::with_capacity(active_rooms.len() + 2);
    candidates.push(Candidate {
        action: IntakeAction::SilentIndex,
        clearance: IntakeAction::SilentIndex.clearance(),
    });
    for room in active_rooms {
        let action = IntakeAction::RouteRoom {
            room_id: room.id,
            cloud_allowed: !privacy.local_only_rooms.contains(&room.id.get()),
        };
        candidates.push(Candidate {
            action,
            clearance: action.clearance(),
        });
    }
    candidates.push(Candidate {
        action: IntakeAction::RouteMain,
        clearance: IntakeAction::RouteMain.clearance(),
    });
    candidates
}

fn build_rule_table(
    snapshot: &IntakeRoutingSnapshot,
    index: &SnapshotIndex<'_>,
) -> RuleTable<IntakeEvent, IntakeAction> {
    let mut table = RuleTable::new();
    let privacy = &snapshot.privacy;

    add_chat_override_rules(&mut table, privacy, index);
    add_source_override_rules(&mut table, privacy, index);
    add_whatsapp_room_rules(&mut table, &snapshot.wa_chats, privacy, index);
    add_person_card_rules(&mut table, privacy, index);
    add_connector_routing_rules(&mut table, &snapshot.connector_routing, privacy, index);
    add_space_binding_rules(&mut table, &snapshot.space_bindings, privacy, index);

    table
}

fn add_chat_override_rules(
    table: &mut RuleTable<IntakeEvent, IntakeAction>,
    privacy: &IntakePrivacyConfig,
    index: &SnapshotIndex<'_>,
) {
    for (raw_chat, raw_room) in &privacy.chat_room_overrides {
        let Some(chat_key) = normalized_nonempty(raw_chat) else {
            continue;
        };
        let Some(action) = index.action_for(RoomId::new(*raw_room), privacy) else {
            continue;
        };
        table.add_rule(Rule::from_attributes(
            format!("chat_override:{chat_key}"),
            10,
            "explicit chat room override",
            RuleAction::Force(action),
            AttributeMatcher::new().with_reply_pin(chat_key),
        ));
    }
}

fn add_source_override_rules(
    table: &mut RuleTable<IntakeEvent, IntakeAction>,
    privacy: &IntakePrivacyConfig,
    index: &SnapshotIndex<'_>,
) {
    for (raw_source, raw_room) in &privacy.source_room_overrides {
        let Some(key) = normalized_nonempty(raw_source) else {
            continue;
        };
        let Some(action) = index.action_for(RoomId::new(*raw_room), privacy) else {
            continue;
        };
        let (rule_key, matcher) = if key.contains(':') {
            let normalized = key
                .strip_prefix("email:")
                .map_or_else(|| key.clone(), |rest| format!("gmail:{rest}"));
            (
                normalized.clone(),
                AttributeMatcher::new().with_account(normalized),
            )
        } else {
            let normalized = if key == "gmail" || key == "mail" {
                "email".to_owned()
            } else {
                key.clone()
            };
            (
                normalized.clone(),
                AttributeMatcher::new().with_source(normalized),
            )
        };
        table.add_rule(Rule::from_attributes(
            format!("source_override:{rule_key}"),
            20,
            "explicit source room override",
            RuleAction::Force(action),
            matcher,
        ));
    }
}

fn add_whatsapp_room_rules(
    table: &mut RuleTable<IntakeEvent, IntakeAction>,
    wa_chats: &[WaChat],
    privacy: &IntakePrivacyConfig,
    index: &SnapshotIndex<'_>,
) {
    for chat in wa_chats {
        let Some(room_id) = chat.room else {
            continue;
        };
        let Some(action) = index.action_for(room_id, privacy) else {
            continue;
        };
        let mut keys = BTreeSet::new();
        if let Some(jid) = normalized_nonempty(&chat.jid) {
            keys.insert(format!("wa:{jid}"));
            keys.insert(jid);
        }
        if let Some(via) = chat.via.as_deref().and_then(normalized_nonempty) {
            keys.insert(format!("wa:{via}"));
            keys.insert(via);
        }
        for key in keys {
            table.add_rule(Rule::from_attributes(
                format!("wa_room:{key}"),
                25,
                "whatsapp chat room link",
                RuleAction::Force(action),
                AttributeMatcher::new().with_reply_pin(key),
            ));
        }
    }
}

fn add_person_card_rules(
    table: &mut RuleTable<IntakeEvent, IntakeAction>,
    privacy: &IntakePrivacyConfig,
    index: &SnapshotIndex<'_>,
) {
    for (project_key, room_id) in &index.project_room {
        let Some(action) = index.action_for(*room_id, privacy) else {
            continue;
        };
        table.add_rule(Rule::from_attributes(
            format!("person_project:{project_key}"),
            30,
            "person card project room link",
            RuleAction::Force(action),
            AttributeMatcher::new().with_tag(format!("project:{project_key}")),
        ));
    }

    for (space_id, room_id) in &index.space_owning_room {
        let Some(action) = index.action_for(*room_id, privacy) else {
            continue;
        };
        table.add_rule(Rule::from_attributes(
            format!("person_space:{}", space_id.get()),
            32,
            "person card space owning room link",
            RuleAction::Force(action),
            AttributeMatcher::new().with_tag(format!("space:{}", space_id.get())),
        ));
    }
}

fn add_connector_routing_rules(
    table: &mut RuleTable<IntakeEvent, IntakeAction>,
    connector_routing: &[ConnectorRoutingRule],
    privacy: &IntakePrivacyConfig,
    index: &SnapshotIndex<'_>,
) {
    let mut conn_targets: BTreeMap<String, BTreeSet<RoomId>> = BTreeMap::new();
    let mut added_channel_rules: BTreeSet<(String, RoomId, String)> = BTreeSet::new();

    for rule in connector_routing {
        for (raw_project_key, raw_conn_id) in &rule.project_defaults {
            let Some(conn_id) = normalized_nonempty(raw_conn_id) else {
                continue;
            };
            let Some((room_id, maybe_space)) = index.resolve_project_key(raw_project_key) else {
                continue;
            };
            conn_targets
                .entry(conn_id.clone())
                .or_default()
                .insert(room_id);

            if let Some(space_id) = maybe_space
                && let Some(channels) = index.space_channels.get(&space_id)
            {
                for channel in channels {
                    let Some(action) = index.action_for(channel.id, privacy) else {
                        continue;
                    };
                    let Some(ch_name) = normalized_nonempty(&channel.name) else {
                        continue;
                    };
                    let bare = ch_name.trim_start_matches('#');
                    if bare.is_empty() {
                        continue;
                    }
                    for variant in [bare.to_owned(), format!("#{bare}")] {
                        if added_channel_rules.insert((
                            conn_id.clone(),
                            channel.id,
                            variant.clone(),
                        )) {
                            table.add_rule(Rule::from_attributes(
                                format!("connector_channel:{conn_id}:{}:{variant}", channel.id),
                                38,
                                "connector project default space channel",
                                RuleAction::Force(action),
                                AttributeMatcher::new()
                                    .with_account(conn_id.clone())
                                    .with_channel(variant),
                            ));
                        }
                    }
                }
            }
        }
    }

    for (conn_id, targets) in conn_targets {
        if targets.len() != 1 {
            continue;
        }
        let Some(&room_id) = targets.iter().next() else {
            continue;
        };
        if room_id == RoomId::MAIN {
            continue;
        }
        let Some(action) = index.action_for(room_id, privacy) else {
            continue;
        };
        table.add_rule(Rule::from_attributes(
            format!("connector_default:{conn_id}"),
            40,
            "connector routing rule owning room",
            RuleAction::Force(action),
            AttributeMatcher::new().with_account(conn_id),
        ));
    }
}

fn add_space_binding_rules(
    table: &mut RuleTable<IntakeEvent, IntakeAction>,
    space_bindings: &[(String, SpaceId)],
    privacy: &IntakePrivacyConfig,
    index: &SnapshotIndex<'_>,
) {
    let mut by_object: BTreeMap<&str, BTreeSet<SpaceId>> = BTreeMap::new();
    for (object, space_id) in space_bindings {
        if index.space_owning_room.contains_key(space_id) {
            by_object
                .entry(object.as_str())
                .or_default()
                .insert(*space_id);
        }
    }

    for (object, spaces) in by_object {
        if spaces.len() != 1 {
            continue;
        }
        let Some(&space_id) = spaces.iter().next() else {
            continue;
        };
        let obj_tag = format!("conn_obj:{object}");

        if let Some(channels) = index.space_channels.get(&space_id) {
            for channel in channels {
                let Some(action) = index.action_for(channel.id, privacy) else {
                    continue;
                };
                let Some(ch_name) = normalized_nonempty(&channel.name) else {
                    continue;
                };
                let bare = ch_name.trim_start_matches('#');
                if bare.is_empty() {
                    continue;
                }
                for variant in [bare.to_owned(), format!("#{bare}")] {
                    table.add_rule(Rule::from_attributes(
                        format!("space_channel:{object}:{}:{variant}", channel.id),
                        45,
                        "space binding channel match",
                        RuleAction::Force(action),
                        AttributeMatcher::new()
                            .with_tag(obj_tag.clone())
                            .with_channel(variant),
                    ));
                }
            }
        }

        if let Some(&owning_room) = index.space_owning_room.get(&space_id)
            && let Some(action) = index.action_for(owning_room, privacy)
        {
            table.add_rule(Rule::from_attributes(
                format!("space_binding:{object}"),
                50,
                "space binding owning room",
                RuleAction::Force(action),
                AttributeMatcher::new().with_tag(obj_tag),
            ));
        }
    }
}

/// Maximum plain connection id length before hashing (mirrors `connections::catalog::KEY_MAX`).
const KEY_MAX: usize = 100;

/// Produces the `opensecond-rebac` object identifier for a connection id, matching
/// `connections::catalog::Source::object()` byte-for-byte.
fn connection_object(id: &str) -> String {
    let plain = !id.is_empty()
        && id.len() <= KEY_MAX
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'));
    let key = if plain {
        id.replace(':', "/")
    } else {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let digest = Sha256::digest(id.as_bytes());
        let mut hex = String::with_capacity(40);
        for byte in &digest[..20] {
            hex.push(char::from(HEX[usize::from(byte >> 4)]));
            hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        format!("sha256-{hex}")
    };
    format!("connection:{key}")
}

fn classify_origin(
    trimmed_chat: &str,
    chat_id_key: &str,
    source_lower: &str,
) -> (String, Option<String>, Vec<String>, Option<String>) {
    if let Some((workspace, who)) = slack::parse_chat(trimmed_chat) {
        let ws = workspace.trim();
        let ws_lower = ws.to_lowercase();
        let mut objects = vec![connection_object(&format!("slack:{ws}"))];
        if ws_lower != ws {
            objects.push(connection_object(&format!("slack:{ws_lower}")));
        }
        return (
            "slack".to_owned(),
            Some(format!("slack:{ws_lower}")),
            objects,
            normalized_nonempty(&who),
        );
    }

    if let Some((account, address)) = mail::parse_chat(trimmed_chat) {
        let acct = account.trim();
        let acct_lower = acct.to_lowercase();
        let mut objects = vec![connection_object(&format!("gmail:{acct}"))];
        if acct_lower != acct {
            objects.push(connection_object(&format!("gmail:{acct_lower}")));
        }
        return (
            "email".to_owned(),
            Some(format!("gmail:{acct_lower}")),
            objects,
            normalized_nonempty(&address),
        );
    }

    let transport = if source_lower.contains("whatsapp") || chat_id_key.starts_with("wa:") {
        "whatsapp".to_owned()
    } else if source_lower.contains("imessage")
        || chat_id_key.starts_with("imessage:")
        || chat_id_key.starts_with("im:")
    {
        "imessage".to_owned()
    } else if source_lower.contains("sms") || chat_id_key.starts_with("sms:") {
        "sms".to_owned()
    } else if !source_lower.is_empty() {
        source_lower.to_owned()
    } else {
        "unknown".to_owned()
    };

    let (account, objects) = if transport == "whatsapp" {
        (
            Some("whatsapp:owner".to_owned()),
            vec![connection_object("whatsapp:owner")],
        )
    } else {
        (None, Vec::new())
    };

    let channel = (!chat_id_key.is_empty()).then(|| chat_id_key.to_owned());
    (transport, account, objects, channel)
}

fn event_source_keys(event: &IntakeEvent) -> Vec<String> {
    let mut keys = Vec::with_capacity(5);
    keys.push(event.transport.clone());
    if event.transport == "email" {
        keys.push("gmail".to_owned());
        keys.push("mail".to_owned());
    }
    if let Some(raw) = normalized_nonempty(&event.raw_source) {
        keys.push(raw);
    }
    if let Some(account) = &event.account {
        keys.push(account.clone());
        if let Some(rest) = account.strip_prefix("gmail:") {
            keys.push(format!("email:{rest}"));
        }
    }
    keys
}

fn default_conformal_gate() -> SplitConformalGate {
    #[expect(
        clippy::expect_used,
        reason = "constant conformal parameters (0.05, 0.35) are strictly in-range and covered by unit tests"
    )]
    SplitConformalGate::with_quantile(0.05, 0.35)
        .expect("constant SplitConformalGate parameters are valid")
}

fn normalized_nonempty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_lowercase())
}

/// Words too common in chat ids, addresses and room names to say anything about a topic.
const STOPWORDS: &[&str] = &[
    "and", "are", "but", "chat", "com", "dm", "email", "for", "from", "gmail", "group", "has",
    "her", "his", "http", "https", "imessage", "mail", "net", "not", "org", "our", "re", "sms",
    "slack", "team", "the", "this", "wa", "was", "whatsapp", "with", "www", "you", "your",
];

/// A similarity below this counts as no match at all.
const MIN_SIMILARITY: f64 = 0.15;
/// The weight the fail-safe destination (Main, or `SilentIndex` when Main isn't admitted) keeps
/// against matched rooms, so a weak match can't clear the conformal gate.
const FALLBACK_WEIGHT: f64 = 0.05;

/// Lowercase alphanumeric tokens of `text`, without stopwords, very short tokens, or a plural
/// `s` (so `invoices` matches `invoice`).
fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
        .map(str::to_lowercase)
        .filter(|word| !STOPWORDS.contains(&word.as_str()))
        .map(|word| {
            if word.len() > 4 && word.ends_with('s') && !word.ends_with("ss") {
                word[..word.len() - 1].to_owned()
            } else {
                word
            }
        })
}

fn term_counts<'a>(texts: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, f64> {
    let mut counts = BTreeMap::new();
    for text in texts {
        for token in tokens(text) {
            *counts.entry(token).or_insert(0.0) += 1.0;
        }
    }
    counts
}

fn l2_normalized(mut vector: BTreeMap<String, f64>) -> BTreeMap<String, f64> {
    let norm = vector.values().map(|w| w * w).sum::<f64>().sqrt();
    if norm > 0.0 && norm.is_finite() {
        for weight in vector.values_mut() {
            *weight /= norm;
        }
    } else {
        vector.clear();
    }
    vector
}

/// Stage 2 local semantic scorer: TF-IDF cosine similarity between an inbound chat's own
/// metadata and each room's profile. Deterministic, zero I/O and zero cloud: it reads only the
/// [`IntakeRoutingSnapshot`] it was built from and the [`IntakeEvent`] in front of it.
///
/// It scores only what Stage 0 admitted, so it can never resurrect a cloud destination for a
/// local-only chat. A room that clearly wins gets most of the probability mass and clears the
/// [`SplitConformalGate`]; weak or tied matches leave the fail-safe destination enough weight
/// that the gate abstains; a chat matching nothing gets a uniform distribution (abstain).
#[derive(Clone, Debug, Default)]
pub struct RoomProfileScorer {
    idf: BTreeMap<String, f64>,
    /// The weight of a word no room profile has: the rarest there is, so words the chat has
    /// and no room shares pull its similarity down instead of being ignored.
    unseen_idf: f64,
    profiles: BTreeMap<RoomId, BTreeMap<String, f64>>,
}

impl RoomProfileScorer {
    /// Builds room profiles from `snapshot`: each active room's name, its Space's name, slug,
    /// description and agent cues, and its project's name.
    #[must_use]
    pub fn from_snapshot(snapshot: &IntakeRoutingSnapshot) -> Self {
        let index = SnapshotIndex::build(snapshot);
        let space_of: BTreeMap<RoomId, SpaceId> = snapshot
            .scopes
            .iter()
            .map(|meta| (meta.room, meta.space))
            .collect();
        let spaces: BTreeMap<SpaceId, &Space> = index
            .non_personal_spaces
            .iter()
            .map(|space| (space.id, *space))
            .collect();
        let projects: BTreeMap<_, &Project> = snapshot
            .projects
            .iter()
            .map(|project| (project.id, project))
            .collect();

        let mut texts: Vec<(RoomId, Vec<String>)> = Vec::with_capacity(index.active_rooms.len());
        for room in &index.active_rooms {
            let mut profile = vec![room.name.clone()];
            if let Some(space) = space_of.get(&room.id).and_then(|id| spaces.get(id)) {
                profile.push(space.name.clone());
                profile.extend(space.slug.clone());
                profile.extend(space.description.clone());
                if let Some(cues) = snapshot.space_cues.get(&space.id) {
                    profile.extend(cues.iter().cloned());
                }
            }
            if let Some(project) = room.project.and_then(|id| projects.get(&id)) {
                profile.push(project.name.clone());
            }
            texts.push((room.id, profile));
        }
        Self::from_profiles(texts)
    }

    /// Builds the scorer from free-text profiles per room.
    #[must_use]
    pub fn from_profiles<I, T>(profiles: I) -> Self
    where
        I: IntoIterator<Item = (RoomId, T)>,
        T: IntoIterator,
        T::Item: AsRef<str>,
    {
        let counted: Vec<(RoomId, BTreeMap<String, f64>)> = profiles
            .into_iter()
            .map(|(room, texts)| {
                let owned: Vec<T::Item> = texts.into_iter().collect();
                (room, term_counts(owned.iter().map(AsRef::as_ref)))
            })
            .collect();
        let mut df: BTreeMap<&str, u32> = BTreeMap::new();
        for (_, counts) in &counted {
            for term in counts.keys() {
                *df.entry(term.as_str()).or_insert(0) += 1;
            }
        }
        let n = f64::from(u32::try_from(counted.len()).unwrap_or(u32::MAX));
        let unseen_idf = (1.0 + n).ln() + 1.0;
        let idf: BTreeMap<String, f64> = df
            .into_iter()
            .map(|(term, df)| {
                (
                    term.to_owned(),
                    ((1.0 + n) / (1.0 + f64::from(df))).ln() + 1.0,
                )
            })
            .collect();
        let profiles = counted
            .into_iter()
            .map(|(room, counts)| {
                let weighted = counts
                    .into_iter()
                    .map(|(term, tf)| {
                        let w = tf * idf.get(&term).copied().unwrap_or(0.0);
                        (term, w)
                    })
                    .collect();
                (room, l2_normalized(weighted))
            })
            .collect();
        Self {
            idf,
            unseen_idf,
            profiles,
        }
    }

    /// The chat's own cues: its name, channel or correspondent, person-card project, and
    /// topic hints.
    fn query(&self, event: &IntakeEvent) -> BTreeMap<String, f64> {
        let mut texts: Vec<&str> = vec![event.name.as_str()];
        texts.extend(event.channel.as_deref());
        texts.extend(event.person_project.as_deref());
        texts.extend(event.topic_hints.iter().map(String::as_str));
        let weighted = term_counts(texts)
            .into_iter()
            .map(|(term, tf)| {
                let idf = self.idf.get(&term).copied().unwrap_or(self.unseen_idf);
                (term, tf * idf)
            })
            .collect();
        l2_normalized(weighted)
    }

    /// Cosine similarity of `event` to `room`'s profile, in `[0, 1]`.
    #[must_use]
    pub fn similarity(&self, event: &IntakeEvent, room: RoomId) -> f64 {
        let query = self.query(event);
        self.profiles
            .get(&room)
            .map_or(0.0, |profile| cosine(&query, profile))
    }
}

fn cosine(query: &BTreeMap<String, f64>, profile: &BTreeMap<String, f64>) -> f64 {
    query
        .iter()
        .filter_map(|(term, w)| profile.get(term).map(|p| w * p))
        .sum::<f64>()
        .clamp(0.0, 1.0)
}

impl SemanticScorer<IntakeEvent, IntakeAction> for RoomProfileScorer {
    fn score(
        &self,
        ctx: &IntakeEvent,
        admissible: &Admissible<IntakeAction>,
    ) -> ScoreDistribution<IntakeAction> {
        let query = self.query(ctx);
        let mut weights: Vec<(IntakeAction, f64)> = Vec::new();
        if !query.is_empty() {
            for action in admissible {
                if let IntakeAction::RouteRoom { room_id, .. } = action
                    && let Some(profile) = self.profiles.get(room_id)
                {
                    let similarity = cosine(&query, profile);
                    if similarity >= MIN_SIMILARITY {
                        weights.push((*action, similarity * similarity));
                    }
                }
            }
        }
        if !weights.is_empty() {
            let fallback = if admissible.contains(&IntakeAction::RouteMain) {
                Some(IntakeAction::RouteMain)
            } else if admissible.contains(&IntakeAction::SilentIndex) {
                Some(IntakeAction::SilentIndex)
            } else {
                None
            };
            if let Some(fallback) = fallback {
                weights.push((fallback, FALLBACK_WEIGHT));
            }
        }
        ScoreDistribution::from_probabilities(admissible, &weights, "room-profile", 0.0, false)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use jiff::Timestamp;
    use opensecond_core::scope::{ScopeLifetime, Visibility};
    use opensecond_core::space::SpaceKind;
    use opensecond_core::task::ProjectId;
    use opensecond_core::task::board::{ProjectKind, ProjectStatus};
    use opensecond_route::{Admissible, DecisionPath, PruneReason, ScoreDistribution};

    use super::*;

    struct AdversarialMainScorer {
        saw_cloud_room: Arc<AtomicBool>,
        saw_main: Arc<AtomicBool>,
    }

    impl SemanticScorer<IntakeEvent, IntakeAction> for AdversarialMainScorer {
        fn score(
            &self,
            _ctx: &IntakeEvent,
            admissible: &Admissible<IntakeAction>,
        ) -> ScoreDistribution<IntakeAction> {
            if admissible.contains(&IntakeAction::RouteMain) {
                self.saw_main.store(true, Ordering::SeqCst);
            }
            if admissible.actions().iter().any(|action| {
                matches!(
                    action,
                    IntakeAction::RouteRoom {
                        cloud_allowed: true,
                        ..
                    }
                )
            }) {
                self.saw_cloud_room.store(true, Ordering::SeqCst);
            }
            ScoreDistribution::from_probabilities(
                admissible,
                &[(IntakeAction::RouteMain, 0.99)],
                "adversarial-main",
                0.0,
                true,
            )
        }
    }

    fn room(id: i64, name: &str, project: Option<i64>, archived: bool) -> Room {
        Room {
            id: RoomId::new(id),
            name: name.to_owned(),
            created_at: Timestamp::UNIX_EPOCH,
            seen_at: None,
            seen_through: None,
            project: project.map(ProjectId::new),
            parent: (id != 1).then_some(RoomId::MAIN),
            task: None,
            anchor: None,
            archived_at: archived.then_some(Timestamp::UNIX_EPOCH),
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        }
    }

    fn scope(room_id: i64, space_id: i64) -> ScopeMeta {
        ScopeMeta {
            room: RoomId::new(room_id),
            space: SpaceId::new(space_id),
            visibility: Visibility::Public,
            lifetime: ScopeLifetime::Ongoing,
            parent: Some(RoomId::MAIN),
            task: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        }
    }

    fn space(id: i64, name: &str, slug: Option<&str>, home: Option<i64>) -> Space {
        Space {
            id: SpaceId::new(id),
            name: name.to_owned(),
            kind: if id == 1 {
                SpaceKind::Personal
            } else {
                SpaceKind::Shared
            },
            home: home.map(RoomId::new),
            created_at: Timestamp::UNIX_EPOCH,
            slug: slug.map(str::to_owned),
            description: None,
            accent: None,
            default_model: None,
        }
    }

    fn project(id: i64, name: &str) -> Project {
        Project {
            id: ProjectId::new(id),
            name: name.to_owned(),
            goal: None,
            priority: 0,
            kind: ProjectKind::Deliverable,
            deadline: None,
            hard: false,
            status: ProjectStatus::Active,
            paused_until: None,
            created: Timestamp::UNIX_EPOCH,
            updated: Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn local_only_chat_blocks_cloud_even_with_forced_rule_and_adversarial_scorer() {
        let mut privacy = IntakePrivacyConfig::default();
        privacy.local_only_chats.insert("wa:private".to_owned());
        privacy
            .chat_room_overrides
            .insert("wa:private".to_owned(), RoomId::MAIN.get());
        privacy
            .source_room_overrides
            .insert("whatsapp".to_owned(), 2);

        let snapshot = IntakeRoutingSnapshot {
            privacy,
            rooms: vec![room(1, "Main", None, false), room(2, "Work", None, false)],
            ..IntakeRoutingSnapshot::default()
        };

        let saw_cloud_room = Arc::new(AtomicBool::new(false));
        let saw_main = Arc::new(AtomicBool::new(false));
        let engine = IntakeRouteEngine::from_snapshot_with_scorer(
            &snapshot,
            AdversarialMainScorer {
                saw_cloud_room: Arc::clone(&saw_cloud_room),
                saw_main: Arc::clone(&saw_main),
            },
        );

        let event = IntakeEvent::from_chat("wa:private", "Home", "WhatsApp", false, None, None);
        let trace = engine.decide(&event, 1_000);

        assert!(!saw_main.load(Ordering::SeqCst));
        assert!(!saw_cloud_room.load(Ordering::SeqCst));
        assert_eq!(resolved_action(&trace.outcome), IntakeAction::SilentIndex);
        assert!(trace.pruned_by_privacy.iter().any(|p| {
            p.action == IntakeAction::RouteMain && p.reason == PruneReason::CloudEgressForbidden
        }));
        assert!(trace.pruned_by_privacy.iter().any(|p| {
            p.action
                == IntakeAction::RouteRoom {
                    room_id: RoomId::new(2),
                    cloud_allowed: true,
                }
                && p.reason == PruneReason::CloudEgressForbidden
        }));
        assert!(
            trace
                .blocked_rules
                .iter()
                .any(|id| id == "chat_override:wa:private")
        );
        assert!(
            trace
                .blocked_rules
                .iter()
                .any(|id| id == "source_override:whatsapp")
        );
    }

    #[test]
    fn local_only_source_blocks_imessage_and_slack_account_case_insensitively() {
        let mut privacy = IntakePrivacyConfig::default();
        privacy.local_only_sources.insert("WhatsApp".to_owned());
        privacy.local_only_sources.insert("iMessage".to_owned());
        privacy
            .local_only_sources
            .insert("Gmail:Personal".to_owned());
        privacy.local_only_sources.insert("Slack:Family".to_owned());

        let snapshot = IntakeRoutingSnapshot {
            privacy,
            rooms: vec![
                room(1, "Main", None, false),
                room(2, "Allotment", None, false),
            ],
            ..IntakeRoutingSnapshot::default()
        };
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);

        for (chat_id, name, source) in [
            ("wa:1", "Home", "whatsapp"),
            ("imessage:+15550100", "Sibling", "iMessage"),
            (
                "email:personal:bank@example.com",
                "Bank",
                "Gmail, personal@example.com",
            ),
            ("slack:family:#weekend", "Weekend", "Slack family"),
        ] {
            let event = IntakeEvent::from_chat(chat_id, name, source, false, None, None);
            let trace = engine.decide(&event, 1_000);
            assert_eq!(
                resolved_action(&trace.outcome),
                IntakeAction::SilentIndex,
                "{chat_id} must stay local-only"
            );
            assert!(
                trace
                    .pruned_by_privacy
                    .iter()
                    .any(|p| p.action == IntakeAction::RouteMain)
            );
        }

        let work_mail = IntakeEvent::from_chat(
            "email:work:ops@example.com",
            "Ops",
            "Gmail, work@example.com",
            false,
            None,
            None,
        );
        assert_eq!(
            resolved_action(&engine.decide(&work_mail, 1_000).outcome),
            IntakeAction::RouteMain
        );
    }

    #[test]
    fn local_only_chat_can_route_to_explicitly_local_only_room() {
        let mut privacy = IntakePrivacyConfig::default();
        privacy.local_only_chats.insert("wa:vault".to_owned());
        privacy.local_only_rooms.insert(5);
        privacy.chat_room_overrides.insert("wa:vault".to_owned(), 5);

        let snapshot = IntakeRoutingSnapshot {
            privacy,
            rooms: vec![
                room(1, "Main", None, false),
                room(2, "Work", None, false),
                room(5, "Local Vault", None, false),
            ],
            ..IntakeRoutingSnapshot::default()
        };
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);
        let event = IntakeEvent::from_chat("wa:vault", "Vault", "WhatsApp", false, None, None);
        let trace = engine.decide(&event, 1_000);

        assert_eq!(
            trace.outcome,
            RouteOutcome::Routed {
                action: IntakeAction::RouteRoom {
                    room_id: RoomId::new(5),
                    cloud_allowed: false,
                },
                path: DecisionPath::DeterministicRule,
            }
        );
        assert!(trace.pruned_by_privacy.iter().any(|p| {
            p.action == IntakeAction::RouteMain && p.reason == PruneReason::CloudEgressForbidden
        }));
        assert!(trace.pruned_by_privacy.iter().any(|p| {
            p.action
                == IntakeAction::RouteRoom {
                    room_id: RoomId::new(2),
                    cloud_allowed: true,
                }
                && p.reason == PruneReason::CloudEgressForbidden
        }));
    }

    #[test]
    fn space_binding_and_connector_routing_route_directly_to_space_or_project_room() {
        let mut project_defaults = BTreeMap::new();
        project_defaults.insert("q1-ops".to_owned(), "gmail:work".to_owned());

        let snapshot = IntakeRoutingSnapshot {
            rooms: vec![
                room(1, "Main", None, false),
                room(10, "Acme Home", None, false),
                room(11, "eng", None, false),
                room(20, "Q1 Ops", Some(7), false),
            ],
            scopes: vec![scope(1, 1), scope(10, 2), scope(11, 2), scope(20, 1)],
            spaces: vec![
                space(1, "Personal", None, Some(1)),
                space(2, "Acme", Some("acme"), Some(10)),
            ],
            projects: vec![project(7, "q1-ops")],
            space_bindings: vec![(connection_object("slack:acme"), SpaceId::new(2))],
            connector_routing: vec![ConnectorRoutingRule {
                connector: "gmail".to_owned(),
                project_defaults,
                ..ConnectorRoutingRule::default()
            }],
            ..IntakeRoutingSnapshot::default()
        };

        let engine = IntakeRouteEngine::from_snapshot(&snapshot);

        // Slack channel in Space "Acme" routes directly to #eng channel room.
        let slack_eng =
            IntakeEvent::from_chat("slack:acme:#eng", "#eng", "Slack acme", true, None, None);
        let trace_eng = engine.decide(&slack_eng, 1_000);
        assert_eq!(
            trace_eng.outcome,
            RouteOutcome::Routed {
                action: IntakeAction::RouteRoom {
                    room_id: RoomId::new(11),
                    cloud_allowed: true,
                },
                path: DecisionPath::DeterministicRule,
            }
        );

        // Slack DM in Space "Acme" routes to Space home room, not Main.
        let slack_dm =
            IntakeEvent::from_chat("slack:acme:cto", "CTO", "Slack acme", false, None, None);
        let trace_dm = engine.decide(&slack_dm, 1_000);
        assert_eq!(
            trace_dm.outcome,
            RouteOutcome::Routed {
                action: IntakeAction::RouteRoom {
                    room_id: RoomId::new(10),
                    cloud_allowed: true,
                },
                path: DecisionPath::DeterministicRule,
            }
        );

        // Gmail account mapped via connector_routing project_defaults routes to Q1 Ops room.
        let gmail_work = IntakeEvent::from_chat(
            "email:work:cto@example.com",
            "CTO",
            "Gmail, work@example.com",
            false,
            None,
            None,
        );
        let trace_mail = engine.decide(&gmail_work, 1_000);
        assert_eq!(
            trace_mail.outcome,
            RouteOutcome::Routed {
                action: IntakeAction::RouteRoom {
                    room_id: RoomId::new(20),
                    cloud_allowed: true,
                },
                path: DecisionPath::DeterministicRule,
            }
        );
    }

    #[test]
    fn unassigned_cloud_allowed_chat_falls_back_to_main_via_conformal_abstain() {
        let snapshot = IntakeRoutingSnapshot {
            rooms: vec![room(1, "Main", None, false), room(2, "Ops", None, false)],
            ..IntakeRoutingSnapshot::default()
        };
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);
        let event = IntakeEvent::from_chat("imessage:sam", "Sam", "iMessage", false, None, None);
        let trace = engine.decide(&event, 1_000);

        assert!(matches!(
            trace.outcome,
            RouteOutcome::Abstain {
                safe_fallback: Some(IntakeAction::RouteMain),
                ..
            }
        ));
        assert_eq!(resolved_action(&trace.outcome), IntakeAction::RouteMain);
    }

    #[test]
    fn configured_agent_rooms_and_archived_rooms_are_excluded_from_candidates() {
        let mut privacy = IntakePrivacyConfig::default();
        privacy
            .chat_room_overrides
            .insert("slack:acme:archived".to_owned(), 30);
        privacy
            .chat_room_overrides
            .insert("slack:acme:agent".to_owned(), 40);

        let mut agent_rooms = BTreeSet::new();
        agent_rooms.insert(RoomId::new(40));

        let snapshot = IntakeRoutingSnapshot {
            privacy,
            rooms: vec![
                room(1, "Main", None, false),
                room(30, "Archived", None, true),
                room(40, "Specialist Agent", None, false),
            ],
            agent_rooms,
            ..IntakeRoutingSnapshot::default()
        };

        let engine = IntakeRouteEngine::from_snapshot(&snapshot);
        assert_eq!(
            engine.candidates.len(),
            2,
            "only SilentIndex and RouteMain should remain"
        );

        for chat_id in ["slack:acme:archived", "slack:acme:agent"] {
            let event = IntakeEvent::from_chat(chat_id, "Test", "Slack acme", false, None, None);
            let trace = engine.decide(&event, 1_000);
            assert_eq!(resolved_action(&trace.outcome), IntakeAction::RouteMain);
        }
    }

    fn finance_snapshot(privacy: IntakePrivacyConfig) -> IntakeRoutingSnapshot {
        let mut finance = space(2, "Finance", Some("finance"), Some(10));
        finance.description = Some("Invoices, billing disputes and refunds".to_owned());
        let mut garden = space(3, "Garden club", Some("garden"), Some(20));
        garden.description = Some("Seed swaps and the allotment rota".to_owned());
        IntakeRoutingSnapshot {
            privacy,
            rooms: vec![
                room(1, "Main", None, false),
                room(10, "Billing", None, false),
                room(20, "Allotment", None, false),
            ],
            scopes: vec![scope(10, 2), scope(20, 3)],
            spaces: vec![space(1, "Personal", None, Some(1)), finance, garden],
            ..IntakeRoutingSnapshot::default()
        }
    }

    #[test]
    fn room_profile_scorer_commits_a_clear_room_match() {
        let snapshot = finance_snapshot(IntakePrivacyConfig::default());
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);
        let event = IntakeEvent::from_chat(
            "imessage:+15550100",
            "Billing dispute",
            "iMessage",
            false,
            None,
            None,
        )
        .with_topic_hint("Refund for the duplicate invoice");
        let trace = engine.decide(&event, 1_000);

        assert_eq!(
            trace.outcome,
            RouteOutcome::Routed {
                action: IntakeAction::RouteRoom {
                    room_id: RoomId::new(10),
                    cloud_allowed: true,
                },
                path: DecisionPath::ConformalCommit,
            }
        );
        assert_eq!(
            trace.scores.as_ref().map(|s| s.stage_tag.as_str()),
            Some("room-profile")
        );
        // Deterministic: the same chat routes the same way every time.
        assert_eq!(engine.decide(&event, 2_000).outcome, trace.outcome);
    }

    #[test]
    fn space_agent_cues_pull_matching_chats_into_that_space() {
        let mut snapshot = finance_snapshot(IntakePrivacyConfig::default());
        snapshot
            .space_cues
            .insert(SpaceId::new(3), vec!["Seedling Swap Scout".to_owned()]);
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);
        let event = IntakeEvent::from_chat(
            "wa:garden-swap",
            "Seedling swap Saturday",
            "WhatsApp",
            true,
            None,
            None,
        );
        assert_eq!(
            resolved_action(&engine.decide(&event, 1_000).outcome),
            IntakeAction::RouteRoom {
                room_id: RoomId::new(20),
                cloud_allowed: true,
            }
        );
    }

    #[test]
    fn room_profile_scorer_abstains_to_main_on_ambiguous_or_weak_matches() {
        let snapshot = IntakeRoutingSnapshot {
            rooms: vec![
                room(1, "Main", None, false),
                room(10, "Billing Europe", None, false),
                room(11, "Billing Americas", None, false),
                room(12, "Quarterly planning offsite agenda", None, false),
            ],
            ..IntakeRoutingSnapshot::default()
        };
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);

        // Two rooms match "billing" equally well: no single winner, so fail safe to Main.
        let tied = IntakeEvent::from_chat(
            "imessage:+15550101",
            "Billing question",
            "iMessage",
            false,
            None,
            None,
        );
        let trace = engine.decide(&tied, 1_000);
        assert!(matches!(
            trace.outcome,
            RouteOutcome::Abstain {
                safe_fallback: Some(IntakeAction::RouteMain),
                ..
            }
        ));
        assert_eq!(resolved_action(&trace.outcome), IntakeAction::RouteMain);

        // One shared word with a long, unrelated profile is too weak to commit.
        let weak = IntakeEvent::from_chat(
            "imessage:+15550102",
            "Agenda for the dentist and the plumber",
            "iMessage",
            false,
            None,
            None,
        );
        let scorer = RoomProfileScorer::from_snapshot(&snapshot);
        let similarity = scorer.similarity(&weak, RoomId::new(12));
        assert!(similarity > 0.0 && similarity < 0.6, "{similarity}");
        assert_eq!(
            resolved_action(&engine.decide(&weak, 1_000).outcome),
            IntakeAction::RouteMain
        );
    }

    #[test]
    fn local_only_chat_never_reaches_a_cloud_room_the_scorer_would_pick() {
        let mut privacy = IntakePrivacyConfig::default();
        privacy
            .local_only_chats
            .insert("imessage:+15550103".to_owned());
        let snapshot = finance_snapshot(privacy);
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);
        let event = IntakeEvent::from_chat(
            "imessage:+15550103",
            "Billing dispute",
            "iMessage",
            false,
            None,
            None,
        )
        .with_topic_hint("Refund for the duplicate invoice");
        let trace = engine.decide(&event, 1_000);

        assert_eq!(resolved_action(&trace.outcome), IntakeAction::SilentIndex);
        let billing = IntakeAction::RouteRoom {
            room_id: RoomId::new(10),
            cloud_allowed: true,
        };
        assert!(
            trace
                .pruned_by_privacy
                .iter()
                .any(|p| { p.action == billing && p.reason == PruneReason::CloudEgressForbidden })
        );
        assert!(
            trace
                .scores
                .iter()
                .flat_map(|dist| dist.scores.iter())
                .all(|entry| !entry.action.allows_cloud()),
            "the scorer must only ever see local destinations"
        );
    }

    #[test]
    fn local_only_chat_may_be_scored_into_a_local_only_room() {
        let mut privacy = IntakePrivacyConfig::default();
        privacy.local_only_sources.insert("imessage".to_owned());
        privacy.local_only_rooms.insert(10);
        let snapshot = finance_snapshot(privacy);
        let engine = IntakeRouteEngine::from_snapshot(&snapshot);
        let event = IntakeEvent::from_chat(
            "imessage:+15550104",
            "Billing dispute",
            "iMessage",
            false,
            None,
            None,
        )
        .with_topic_hint("Refund for the duplicate invoice");
        assert_eq!(
            resolved_action(&engine.decide(&event, 1_000).outcome),
            IntakeAction::RouteRoom {
                room_id: RoomId::new(10),
                cloud_allowed: false,
            }
        );
    }

    #[test]
    fn tokens_drop_noise_and_fold_plurals() {
        let got: Vec<String> = tokens("Re: The INVOICES for wa:+1555 via Gmail").collect();
        assert_eq!(got, vec!["invoice", "1555", "via"]);
    }
}
