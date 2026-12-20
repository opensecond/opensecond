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
//! - **Stage 2–3 (`UniformScorer` + `SplitConformalGate`):** unassigned cloud-allowed chats fail
//!   safe to [`IntakeAction::RouteMain`]; local-only chats, abstentions without an admitted
//!   fallback, and denials fail closed to [`IntakeAction::SilentIndex`].

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::messaging::whatsapp::WaChat;
use opensecond_core::messaging::{mail, slack};
use opensecond_core::room::Room;
use opensecond_core::scope::{OWNER_USER, ScopeMeta};
use opensecond_core::space::Space;
use opensecond_core::task::board::Project;
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{
    AgentStore, ConnectionStore, Database, DbError, ProjectStore, RoomStore, ScopeStore,
    SettingKey, SettingStore, SpaceStore, StoredConnectorRouting, WhatsAppStore,
};
use opensecond_route::{
    AttributeMatcher, BanditCalibrator, Candidate, DecisionEngine, DecisionTrace, Integrity,
    RouteOutcome, RouteRequest, RoutingAttributes, Rule, RuleAction, RuleTable, Secrecy,
    SemanticScorer, SinkClearance, SplitConformalGate, TrustLabel, TrustLattice, UniformScorer,
};
use serde::{Deserialize, Serialize};

use crate::services::connections::catalog::Source;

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
        }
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
    pub connector_routing: Vec<StoredConnectorRouting>,
    /// Linked WhatsApp chats carrying optional destination room IDs.
    pub wa_chats: Vec<WaChat>,
    /// Rooms belonging to configured non-main agents (excluded as intake destinations).
    pub agent_rooms: BTreeSet<RoomId>,
}

/// Pre-compiled, zero-I/O intake routing engine wrapping `opensecond_route::DecisionEngine`.
#[derive(Debug)]
pub struct IntakeRouteEngine<S = UniformScorer>
where
    S: SemanticScorer<IntakeEvent, IntakeAction>,
{
    privacy: IntakePrivacyConfig,
    candidates: Vec<Candidate<IntakeAction, String>>,
    engine: DecisionEngine<IntakeEvent, IntakeAction, S, String>,
}

impl IntakeRouteEngine<UniformScorer> {
    /// Compiles an engine using the default [`UniformScorer`] baseline.
    #[must_use]
    pub fn from_snapshot(snapshot: &IntakeRoutingSnapshot) -> Self {
        Self::from_snapshot_with_scorer(snapshot, UniformScorer)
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

/// Loads [`IntakeRoutingSnapshot`] from the server database and builds [`IntakeRouteEngine`]s.
#[derive(Clone, Debug)]
pub struct IntakeRouter {
    settings: SettingStore,
    rooms: RoomStore,
    scopes: ScopeStore,
    spaces: SpaceStore,
    projects: ProjectStore,
    connections: ConnectionStore,
    agents: AgentStore,
    whatsapp: WhatsAppStore,
}

impl IntakeRouter {
    /// Constructs a router backed by `db`.
    #[must_use]
    pub fn new(db: &Database) -> Self {
        Self {
            settings: db.settings(),
            rooms: db.rooms(),
            scopes: db.scopes(),
            spaces: db.spaces(),
            projects: db.projects(),
            connections: db.connections(),
            agents: db.agents(),
            whatsapp: db.whatsapp(),
        }
    }

    /// Reads the current privacy policy and routing state.
    ///
    /// Propagates database errors instead of defaulting so privacy checks never fail open.
    ///
    /// # Errors
    ///
    /// [`DbError`] if any backing store query fails.
    pub async fn load_snapshot(&self) -> Result<IntakeRoutingSnapshot, DbError> {
        let privacy = self
            .settings
            .get(&INTAKE_PRIVACY)
            .await?
            .unwrap_or_default();
        let rooms = self.rooms.owners().await?;
        let scopes = self.scopes.all_meta().await?;
        let spaces = self.spaces.list().await?;
        let projects = self.projects.list().await?;
        let space_bindings = self.connections.bindings().await?;
        let connector_routing = self.connections.list_connector_routing().await?;
        let wa_chats = self.whatsapp.chats().await?;
        let agent_rooms = self
            .agents
            .list()
            .await?
            .into_iter()
            .filter(|agent| !agent.id.is_main())
            .map(|agent| agent.room)
            .collect();

        Ok(IntakeRoutingSnapshot {
            privacy,
            rooms,
            scopes,
            spaces,
            projects,
            space_bindings,
            connector_routing,
            wa_chats,
            agent_rooms,
        })
    }

    /// Loads a fresh snapshot and compiles an [`IntakeRouteEngine`].
    ///
    /// # Errors
    ///
    /// [`DbError`] if reading routing policy or database metadata fails.
    pub async fn load_engine(&self) -> Result<IntakeRouteEngine<UniformScorer>, DbError> {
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
    connector_routing: &[StoredConnectorRouting],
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

fn classify_origin(
    trimmed_chat: &str,
    chat_id_key: &str,
    source_lower: &str,
) -> (String, Option<String>, Vec<String>, Option<String>) {
    if let Some((workspace, who)) = slack::parse_chat(trimmed_chat) {
        let ws = workspace.trim();
        let ws_lower = ws.to_lowercase();
        let mut objects = vec![Source::Slack(ws.to_owned()).object()];
        if ws_lower != ws {
            objects.push(Source::Slack(ws_lower.clone()).object());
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
        let mut objects = vec![Source::Gmail(acct.to_owned()).object()];
        if acct_lower != acct {
            objects.push(Source::Gmail(acct_lower.clone()).object());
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
            vec![Source::WhatsAppOwner.object()],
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
            rooms: vec![room(1, "Main", None, false), room(2, "Ops", None, false)],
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
            space_bindings: vec![(Source::Slack("acme".to_owned()).object(), SpaceId::new(2))],
            connector_routing: vec![StoredConnectorRouting {
                connector: "gmail".to_owned(),
                project_defaults,
                ..StoredConnectorRouting::default()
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
}
