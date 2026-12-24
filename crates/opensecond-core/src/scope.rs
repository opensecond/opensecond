//! Scopes (ADR 0045): one conversation each, stored as a room.
//!
//! A Scope is **ongoing** (a Channel, `#` public or `🔒` private, directly under its Space) or
//! **bounded** (a Thread or a Task, under a parent Scope in the same Space). This module holds
//! the Scope's own vocabulary (visibility, lifetime, the Agents' participation modes and lane
//! policies, roster roles), the `scope` type of the access schema
//! ([`crate::rebac::opensecond_schema`]) and [`Audience`], which answers who can view a Scope
//! and whether one Scope's content may go into another Scope's session (audience containment).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use jiff::Timestamp;
use opensecond_rebac::{
    IdError, NamespaceSchema, ObjectRef, RebacError, RelationName, RewriteExpr, SubjectRef,
    TupleKey, TypeName,
};

use crate::agents::{Agent, AgentId, PrincipalKind};
use crate::ids::{MessageId, RoomId, SpaceId};
use crate::rebac::{
    AccessError, REL_ADMIN, REL_BANNED, REL_MEMBER, REL_OWNER, REL_PARENT, SpaceAccess, TYPE_AGENT,
    TYPE_SPACE, TYPE_USER, parse_agent_ref,
};
use crate::space::SpaceKind;
use crate::task::TaskId;
use crate::wire::wire_enum;

wire_enum! {
    /// Who can see that a Channel exists.
    pub enum Visibility {
        /// A `#` Channel: every member of its Space can see and join it.
        Public = "public",
        /// A `🔒` Channel: only its members see that it exists.
        Private = "private",
    }
}

wire_enum! {
    /// A Scope's lifetime.
    pub enum ScopeLifetime {
        /// A Channel: it has no end and sits directly under its Space.
        Ongoing = "ongoing",
        /// A 1:1 private DM container bound to one Agent: top-level and always private.
        Direct = "direct",
        /// A Thread or a Task: it exists to finish something, under a parent Scope.
        Bounded = "bounded",
    }
}

impl ScopeLifetime {
    /// Whether this Scope is a top-level container (`Ongoing` Channel or `Direct` 1:1 DM).
    #[must_use]
    pub const fn is_top_level(self) -> bool {
        matches!(self, Self::Ongoing | Self::Direct)
    }
}

wire_enum! {
    /// When an Agent in a Scope's roster takes a turn.
    pub enum AgentMode {
        /// On every new message from a person or an event.
        Active = "active",
        /// When the relevance verdict for it and the message says to respond, or it is
        /// mentioned.
        Listen = "listen",
        /// Only when it is `@mention`ed, or it owns the Task the message is in.
        Mention = "mention",
    }
}

wire_enum! {
    /// Canonical per-member participation mode for group channels.
    pub enum ParticipationMode {
        /// Takes a lead role and answers every new message from a person or event.
        Lead = "lead",
        /// Listens quietly and jumps in when relevant or `@mention`ed.
        Smart = "smart",
        /// Answers only when explicitly `@mention`ed (or owning the task).
        MentionOnly = "mention_only",
    }
}

impl ParticipationMode {
    /// Maps a storage [`AgentMode`] onto its canonical [`ParticipationMode`].
    #[must_use]
    pub const fn from_agent_mode(mode: AgentMode) -> Self {
        match mode {
            AgentMode::Active => Self::Lead,
            AgentMode::Listen => Self::Smart,
            AgentMode::Mention => Self::MentionOnly,
        }
    }

    /// Maps this canonical [`ParticipationMode`] onto its storage [`AgentMode`].
    #[must_use]
    pub const fn to_agent_mode(self) -> AgentMode {
        match self {
            Self::Lead => AgentMode::Active,
            Self::Smart => AgentMode::Listen,
            Self::MentionOnly => AgentMode::Mention,
        }
    }

    /// Short display label used in centered system event pills and UI badges.
    #[must_use]
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Lead => "Lead",
            Self::Smart => "Smart",
            Self::MentionOnly => "@only",
        }
    }
}

wire_enum! {
    /// Which Session an Agent's turns in a Channel run under.
    pub enum LanePolicy {
        /// One Session per Channel (the default).
        PerChannel = "per_channel",
        /// One Session across the Space's public Channels. Never for a private Channel, a
        /// Thread, a Task or a Scope with guests.
        PerAgent = "per_agent",
    }
}

wire_enum! {
    /// How a participant is in a Scope.
    pub enum ScopeRole {
        /// A member: reads and posts, and (for a Channel) its Threads and Tasks too.
        Member = "member",
        /// A guest in one bounded Scope only: nothing above it is shared.
        ThreadGuest = "thread_guest",
        /// A cross-Space guest in one ongoing Channel only: isolated from host-Space memory,
        /// facts, and all other host-Space channels.
        ChannelGuest = "channel_guest",
    }
}

impl ScopeRole {
    /// Whether this role represents an isolated guest (`thread_guest` or `channel_guest`).
    #[must_use]
    pub const fn is_guest(self) -> bool {
        matches!(self, Self::ThreadGuest | Self::ChannelGuest)
    }
}

/// The user id the server's owner has in the access schema (`user:owner`).
pub const OWNER_USER: &str = "owner";

/// The prefix of an external person's user id (`user:ext-<id>`).
pub const EXTERNAL_USER_PREFIX: &str = "ext-";

/// Namespace type name for Scopes (`scope:<room id>`).
pub const TYPE_SCOPE: &str = "scope";

/// Written only for a `#` Channel, pointing at its Space.
pub const REL_PUBLIC_IN: &str = "public_in";

/// Written only for a bounded Scope, pointing at its parent Scope.
pub const REL_BOUNDED_IN: &str = "bounded_in";

/// A guest in this one bounded Scope.
pub const REL_THREAD_GUEST: &str = "thread_guest";

/// A cross-Space guest in this one ongoing Channel only.
pub const REL_CHANNEL_GUEST: &str = "channel_guest";

/// `(member ∪ thread_guest ∪ channel_guest) − banned`.
pub const REL_SCOPE_CAN_VIEW: &str = "can_view";

/// `(member ∪ thread_guest ∪ channel_guest) − banned`.
pub const REL_SCOPE_CAN_POST: &str = "can_post";

/// `admin − banned`.
pub const REL_SCOPE_CAN_MANAGE: &str = "can_manage";

/// `member − banned`: guests are left out.
pub const REL_SCOPE_CAN_READ_ANCESTORS: &str = "can_read_ancestors";

/// What may be asked of a Scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopePermission {
    /// See that it exists and read it.
    CanView,
    /// Post in it.
    CanPost,
    /// Rename, archive and change its roster (not read).
    CanManage,
    /// Read its ancestors' Cards (members only, never guests).
    CanReadAncestors,
}

impl ScopePermission {
    /// The relation that decides it.
    #[must_use]
    pub const fn relation(self) -> &'static str {
        match self {
            Self::CanView => REL_SCOPE_CAN_VIEW,
            Self::CanPost => REL_SCOPE_CAN_POST,
            Self::CanManage => REL_SCOPE_CAN_MANAGE,
            Self::CanReadAncestors => REL_SCOPE_CAN_READ_ANCESTORS,
        }
    }
}

/// The `scope` namespace (ADR 0045 Section 3).
///
/// # Errors
///
/// [`RebacError`] when a name is invalid (never, for these constants).
pub(crate) fn scope_namespace() -> Result<NamespaceSchema, RebacError> {
    let rel = RelationName::new;
    let (parent, public_in, bounded_in) =
        (rel(REL_PARENT)?, rel(REL_PUBLIC_IN)?, rel(REL_BOUNDED_IN)?);
    let (owner, admin, member) = (rel(REL_OWNER)?, rel(REL_ADMIN)?, rel(REL_MEMBER)?);
    let (guest, channel_guest, banned) = (
        rel(REL_THREAD_GUEST)?,
        rel(REL_CHANNEL_GUEST)?,
        rel(REL_BANNED)?,
    );
    let not_banned =
        |base: RewriteExpr| RewriteExpr::exclusion(base, RewriteExpr::computed(banned.clone()));
    let viewers = || {
        not_banned(RewriteExpr::union([
            RewriteExpr::computed(member.clone()),
            RewriteExpr::computed(guest.clone()),
            RewriteExpr::computed(channel_guest.clone()),
        ]))
    };
    Ok(NamespaceSchema::new(TypeName::new(TYPE_SCOPE)?)
        .with_relation(parent.clone(), RewriteExpr::this())?
        .with_relation(public_in.clone(), RewriteExpr::this())?
        .with_relation(bounded_in.clone(), RewriteExpr::this())?
        .with_relation(
            owner.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::tuple_to_userset(parent.clone(), owner.clone()),
            ]),
        )?
        .with_relation(
            admin.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::computed(owner.clone()),
                RewriteExpr::tuple_to_userset(parent.clone(), admin.clone()),
            ]),
        )?
        .with_relation(
            member.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::computed(owner),
                RewriteExpr::tuple_to_userset(public_in, member.clone()),
                RewriteExpr::tuple_to_userset(bounded_in, member.clone()),
            ]),
        )?
        .with_relation(guest.clone(), RewriteExpr::this())?
        .with_relation(channel_guest.clone(), RewriteExpr::this())?
        .with_relation(
            banned.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::tuple_to_userset(parent, banned.clone()),
            ]),
        )?
        .with_relation(rel(REL_SCOPE_CAN_VIEW)?, viewers())?
        .with_relation(rel(REL_SCOPE_CAN_POST)?, viewers())?
        .with_relation(
            rel(REL_SCOPE_CAN_MANAGE)?,
            not_banned(RewriteExpr::computed(admin)),
        )?
        .with_relation(
            rel(REL_SCOPE_CAN_READ_ANCESTORS)?,
            not_banned(RewriteExpr::computed(member)),
        )?)
}

/// `scope:<room id>`.
///
/// # Errors
///
/// [`IdError`] never in practice (a number is a valid id).
pub fn scope_ref(scope: RoomId) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_SCOPE, scope.get().to_string())
}

/// `space:<id>`, as a Scope's parent.
///
/// # Errors
///
/// [`IdError`] never in practice.
pub fn space_object(space: SpaceId) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_SPACE, space.get().to_string())
}

/// The owner, as a subject (`user:owner`).
///
/// # Errors
///
/// [`IdError`] never in practice.
pub fn owner_subject() -> Result<SubjectRef, IdError> {
    SubjectRef::direct(TYPE_USER, OWNER_USER)
}

/// An external person, as a subject (`user:ext-<id>`).
///
/// # Errors
///
/// [`IdError`] never in practice.
pub fn external_subject(connection: i64) -> Result<SubjectRef, IdError> {
    SubjectRef::direct(TYPE_USER, format!("{EXTERNAL_USER_PREFIX}{connection}"))
}

/// An Agent, as a subject (`agent:<id>`).
///
/// # Errors
///
/// [`IdError`] never in practice (agent ids are slugs).
pub fn agent_scope_subject(agent: &AgentId) -> Result<SubjectRef, IdError> {
    SubjectRef::direct(TYPE_AGENT, agent.as_str())
}

/// Where a Scope sits and who can see it, as the server keeps it (`rooms` with its Space,
/// visibility and kind).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeMeta {
    /// The room.
    pub room: RoomId,
    /// Its Space.
    pub space: SpaceId,
    /// `#` or `🔒` (a bounded Scope follows its parent's audience whatever it says).
    pub visibility: Visibility,
    /// Ongoing (a Channel) or bounded (a Thread or a Task).
    pub lifetime: ScopeLifetime,
    /// Its parent room: Main for top-level rooms in storage, the parent Scope for a bounded one.
    pub parent: Option<RoomId>,
    /// The task whose Scope it is.
    pub task: Option<TaskId>,
    /// Editable group brief injected into every member's shared context.
    pub group_brief: Option<String>,
}

impl ScopeMeta {
    /// Whether this is an ongoing Channel.
    #[must_use]
    pub fn is_ongoing(&self) -> bool {
        self.lifetime == ScopeLifetime::Ongoing
    }

    /// Whether this is a top-level container (an ongoing Channel or a `direct` 1:1 Agent DM).
    #[must_use]
    pub const fn is_top_level(&self) -> bool {
        self.lifetime.is_top_level()
    }
}

/// One Agent in a Scope's roster (`scope_agents`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RosterEntry {
    /// The Agent.
    pub agent: AgentId,
    /// When it takes a turn.
    pub mode: AgentMode,
    /// Its lane policy in this Scope.
    pub lane_policy: LanePolicy,
    /// Member, or guest in this one bounded Scope.
    pub role: ScopeRole,
    /// Who added it.
    pub added_by: Option<String>,
    /// When.
    pub added_at: Timestamp,
    /// Whether this member may read messages sent before joining (`true` by default for same-Space
    /// members, `false` for cross-Space Guests).
    pub share_past_messages: bool,
    /// Last message id present in the Scope when this member joined; enforced when
    /// `share_past_messages` is `false`.
    pub history_cutoff_message_id: Option<MessageId>,
}

/// A person from outside a Space, let into one of its Scopes (`external_connections`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalConnection {
    /// Its id (the person's user id is `ext-<id>`).
    pub id: i64,
    /// The Space they are outside of.
    pub space: SpaceId,
    /// The Scope they are in.
    pub scope: RoomId,
    /// How to reach them (an address or a handle).
    pub address: String,
    /// Their name, when known.
    pub name: Option<String>,
    /// Member of a shared Channel, or guest in one Thread or Task.
    pub role: ScopeRole,
    /// Who invited them.
    pub invited_by: Option<String>,
    /// When.
    pub created_at: Timestamp,
    /// When the invitation was taken back; none while it stands.
    pub revoked_at: Option<Timestamp>,
}

impl ExternalConnection {
    /// Whether the connection still stands.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.revoked_at.is_none()
    }
}

/// Why a participant can't be let into a Scope.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScopeRefusal {
    /// A guest only goes into a Thread or a Task: sharing a whole Channel means making someone
    /// a member.
    #[error("a guest can only join a Thread or a Task; add them to the Channel as a member")]
    GuestInChannel,
    /// A `channel_guest` grant is valid only on an ongoing Channel.
    #[error("a channel guest can only join an ongoing Channel")]
    ChannelGuestOutsideChannel,
    /// An Agent from another Space cannot join this Scope as a member.
    #[error(
        "agent '{agent}' belongs to space {agent_space} and cannot join scope {scope} in space {scope_space} as a member"
    )]
    CrossSpaceAgent {
        /// The rejected Agent.
        agent: AgentId,
        /// The Agent's owning Space.
        agent_space: SpaceId,
        /// The target Scope id.
        scope: RoomId,
        /// The target Scope's Space.
        scope_space: SpaceId,
    },
    /// An external-principal Agent cannot join a Personal Scope or an ongoing Channel outside its Space.
    #[error(
        "agent '{agent}' is an external_principal for space {agent_space} and cannot join scope {scope} in space {scope_space}"
    )]
    ExternalPrincipalChannel {
        /// The rejected Agent.
        agent: AgentId,
        /// The Agent's owning Space.
        agent_space: SpaceId,
        /// The target Scope id.
        scope: RoomId,
        /// The target Scope's Space.
        scope_space: SpaceId,
    },
}

impl ScopeRefusal {
    /// Machine-readable error code for this refusal.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::GuestInChannel => "guest_in_channel",
            Self::ChannelGuestOutsideChannel => "channel_guest_outside_channel",
            Self::CrossSpaceAgent { .. } => "cross_space_agent_forbidden",
            Self::ExternalPrincipalChannel { .. } => "external_principal_channel_forbidden",
        }
    }

    /// Whether this refusal represents a `403 Forbidden` isolation violation.
    #[must_use]
    pub const fn is_forbidden(&self) -> bool {
        matches!(
            self,
            Self::CrossSpaceAgent { .. } | Self::ExternalPrincipalChannel { .. }
        )
    }
}

/// Checks that `role` may be held in a Scope of `lifetime`.
///
/// # Errors
///
/// [`ScopeRefusal::GuestInChannel`] for a guest in a top-level Scope (`Ongoing` or `Direct`).
pub fn check_role(lifetime: ScopeLifetime, role: ScopeRole) -> Result<(), ScopeRefusal> {
    if lifetime.is_top_level() && role == ScopeRole::ThreadGuest {
        return Err(ScopeRefusal::GuestInChannel);
    }
    if lifetime != ScopeLifetime::Ongoing && role == ScopeRole::ChannelGuest {
        return Err(ScopeRefusal::ChannelGuestOutsideChannel);
    }
    Ok(())
}

/// Validates whether `agent` may join `scope` (in a Space of `scope_space_kind`) with `role`
/// against `access` (`opensecond-rebac`).
///
/// - `ThreadGuest` is refused on ongoing Channels (`ScopeRefusal::GuestInChannel`) and allowed on
///   bounded Threads and Tasks.
/// - `Member` requires `agent#home_space@space:<scope.space>` (except the owner's Chief of Staff
///   [`AgentId::MAIN`] when it is not an `ExternalPrincipal`, which may join Scopes in any owned
///   `Personal` or `Shared` Space, but not `Agent` pseudo-spaces) AND rejects `ExternalPrincipal`
///   agents from Personal Scopes or Scopes outside their owning Space (`403`).
///
/// # Errors
///
/// [`ScopeRefusal`] explaining why the membership is refused.
pub fn check_agent_roster_membership(
    access: &SpaceAccess,
    agent: &Agent,
    scope: &ScopeMeta,
    scope_space_kind: SpaceKind,
    role: ScopeRole,
) -> Result<(), ScopeRefusal> {
    check_role(scope.lifetime, role)?;
    if role.is_guest() {
        return Ok(());
    }
    let in_scope_space = access
        .agent_belongs_to_space(&agent.id, scope.space, None)
        .unwrap_or(false);
    let is_external = access
        .agent_is_external_principal(&agent.id, agent.home_space, None)
        .unwrap_or(agent.principal_kind == PrincipalKind::ExternalPrincipal)
        || agent.principal_kind == PrincipalKind::ExternalPrincipal;
    if is_external && (scope_space_kind == SpaceKind::Personal || !in_scope_space) {
        return Err(ScopeRefusal::ExternalPrincipalChannel {
            agent: agent.id.clone(),
            agent_space: agent.home_space,
            scope: scope.room,
            scope_space: scope.space,
        });
    }
    let chief_of_staff_in_owned_space = agent.id.is_main()
        && !is_external
        && matches!(scope_space_kind, SpaceKind::Personal | SpaceKind::Shared);
    if !in_scope_space && !chief_of_staff_in_owned_space {
        return Err(ScopeRefusal::CrossSpaceAgent {
            agent: agent.id.clone(),
            agent_space: agent.home_space,
            scope: scope.room,
            scope_space: scope.space,
        });
    }
    Ok(())
}

/// Where a memory lives (ADR 0045 Section 3): an Agent's own, a Scope's, or a Space's.
///
/// OpenSecond's memory maps onto it as is: a configured Agent's facts (the `agent-<id>`
/// category) are its [`MemoryPartition::Agent`]; a Scope's Card, links and transcript (and the
/// recall over its messages) are its [`MemoryPartition::Scope`]; the owner's profile, every
/// other fact and the owner's recall are the Personal Space's [`MemoryPartition::Space`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemoryPartition {
    /// An Agent's own facts and its recall over its own sessions: never put into another
    /// Agent's session.
    Agent(AgentId),
    /// A Scope's Card, transcript and facts about it: for whoever can view it.
    Scope(RoomId),
    /// Facts for a whole Space (for the Personal Space, the owner's profile): for its members,
    /// never for a session with a guest.
    Space(SpaceId),
}

impl MemoryPartition {
    /// The partition a fact in `category` belongs to, in `space`.
    #[must_use]
    pub fn of_fact_category(category: &str, space: SpaceId) -> Self {
        match AgentId::from_facts_category(category) {
            Some(agent) => Self::Agent(agent),
            None => Self::Space(space),
        }
    }

    /// Its key: `agent:<id>`, `scope:<id>` or `space:<id>`.
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Agent(agent) => format!("agent:{agent}"),
            Self::Scope(scope) => format!("scope:{}", scope.get()),
            Self::Space(space) => format!("space:{}", space.get()),
        }
    }
}

/// A participant of one Scope, as [`Audience::build`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Participant {
    /// An Agent in the roster.
    Agent(AgentId, ScopeRole),
    /// An external person (by connection id).
    External(i64, ScopeRole),
}

/// One Scope with its participants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeNode {
    /// Where it sits.
    pub meta: ScopeMeta,
    /// Who is in it directly.
    pub participants: Vec<Participant>,
}

/// Who can view each Scope, computed with `opensecond-rebac` from the Scopes, their rosters and
/// their external connections; and audience containment over it.
///
/// A Scope's content may go into another Scope's session only when everyone who can view the
/// reading Scope can also view the source: `viewers(source) ⊇ viewers(reader)`.
#[derive(Clone, Debug)]
pub struct Audience {
    access: SpaceAccess,
    subjects: BTreeSet<SubjectRef>,
    viewers: BTreeMap<RoomId, OnceLock<BTreeSet<SubjectRef>>>,
    guests: BTreeSet<RoomId>,
    meta: BTreeMap<RoomId, ScopeMeta>,
    bound_agents: BTreeMap<AgentId, PrincipalKind>,
}

impl Audience {
    /// Builds the access tuples for `nodes` and computes every Scope's viewers.
    ///
    /// The owner owns every Space a Scope is in, and `space_members` are members of theirs
    /// (an Agent is not a Space member unless it is listed: it sees the Scopes whose roster it
    /// is in). An ongoing Scope's parent is its Space, and a
    /// `#` one is also `public_in` it. A bounded Scope's parent is its parent room, and it is
    /// `bounded_in` it. A guest role on an ongoing Scope is ignored ([`check_role`] refuses it
    /// when it is written).
    ///
    /// # Errors
    ///
    /// [`AccessError`] when a tuple can't be written.
    pub fn build(
        nodes: impl IntoIterator<Item = ScopeNode>,
        space_members: impl IntoIterator<Item = (SpaceId, SubjectRef)>,
    ) -> Result<Self, AccessError> {
        Self::build_with_agents(nodes, space_members, std::iter::empty::<&Agent>())
    }

    /// Builds the access tuples for `nodes` together with every configured `agent`'s Space
    /// binding (`home_space` and optional `external_principal`), and computes every Scope's
    /// viewers.
    ///
    /// # Errors
    ///
    /// [`AccessError`] when a tuple can't be written or an agent binding violates isolation.
    pub fn build_with_agents<'a>(
        nodes: impl IntoIterator<Item = ScopeNode>,
        space_members: impl IntoIterator<Item = (SpaceId, SubjectRef)>,
        agents: impl IntoIterator<Item = &'a Agent>,
    ) -> Result<Self, AccessError> {
        let nodes: Vec<ScopeNode> = nodes.into_iter().collect();
        let mut access = SpaceAccess::new()?;
        let bound_agents = bind_agents_in_access(&mut access, agents)?;
        let rels = ScopeRelations::new()?;
        let owner = owner_subject().map_err(RebacError::from)?;
        let mut adds = Vec::new();
        let spaces: BTreeSet<SpaceId> = nodes.iter().map(|n| n.meta.space).collect();
        for space in &spaces {
            adds.push(TupleKey::new(
                space_object(*space).map_err(RebacError::from)?,
                rels.owner.clone(),
                owner.clone(),
            ));
        }
        let mut subjects = BTreeSet::from([owner]);
        for (space, member) in space_members {
            adds.push(TupleKey::new(
                space_object(space).map_err(RebacError::from)?,
                rels.member.clone(),
                member.clone(),
            ));
            subjects.insert(member);
        }
        let ids: BTreeSet<RoomId> = nodes.iter().map(|n| n.meta.room).collect();
        let mut guests = BTreeSet::new();
        for node in &nodes {
            collect_node_tuples(node, &ids, &rels, &mut adds, &mut subjects, &mut guests)?;
        }
        access.write_tuples(adds, [])?;
        let viewers = nodes
            .iter()
            .map(|n| (n.meta.room, OnceLock::new()))
            .collect();
        let meta = nodes.into_iter().map(|n| (n.meta.room, n.meta)).collect();
        Ok(Self {
            access,
            subjects,
            viewers,
            guests,
            meta,
            bound_agents,
        })
    }

    /// Underlying `ReBAC` engine with Scope and Agent Space-binding tuples.
    #[must_use]
    pub const fn access(&self) -> &SpaceAccess {
        &self.access
    }

    fn compute_viewers(&self, scope: RoomId) -> BTreeSet<SubjectRef> {
        let mut seen = BTreeSet::new();
        let (Ok(can_view), Ok(object), Ok(eval)) = (
            RelationName::new(REL_SCOPE_CAN_VIEW),
            scope_ref(scope),
            self.access.evaluator(),
        ) else {
            return seen;
        };
        for subject in &self.subjects {
            if eval
                .check(self.access.store(), subject, &can_view, &object, None)
                .is_ok_and(|outcome| outcome.allowed)
            {
                seen.insert(subject.clone());
            }
        }
        seen
    }

    /// Everyone who can view `scope`; none for a Scope it doesn't know.
    #[must_use]
    pub fn viewers(&self, scope: RoomId) -> Option<&BTreeSet<SubjectRef>> {
        self.viewers
            .get(&scope)
            .map(|cell| cell.get_or_init(|| self.compute_viewers(scope)))
    }

    /// What it knows of `scope`.
    #[must_use]
    pub fn meta(&self, scope: RoomId) -> Option<&ScopeMeta> {
        self.meta.get(&scope)
    }

    /// Whether `scope` has a guest.
    #[must_use]
    pub fn has_guests(&self, scope: RoomId) -> bool {
        self.guests.contains(&scope)
    }

    /// Whether `subject` holds `permission` on `scope` (false on any evaluation error).
    #[must_use]
    pub fn check(&self, subject: &SubjectRef, permission: ScopePermission, scope: RoomId) -> bool {
        let (Ok(relation), Ok(object)) =
            (RelationName::new(permission.relation()), scope_ref(scope))
        else {
            return false;
        };
        self.access
            .check_relation(subject, &relation, &object, None)
            .is_ok_and(|outcome| outcome.allowed)
    }

    /// Audience containment: whether `source`'s content may go into a session in `reader`.
    /// A Scope always reads itself. An unknown Scope is never contained.
    #[must_use]
    pub fn contains(&self, reader: RoomId, source: RoomId) -> bool {
        if reader == source {
            return true;
        }
        match (self.viewers(reader), self.viewers(source)) {
            (Some(readers), Some(sources)) => readers.is_subset(sources),
            _ => false,
        }
    }

    /// Whether the Space-wide memory (the owner's profile, the Space's facts) may go into a
    /// session in `scope`: never when it has a guest or anyone outside the Space can view it.
    #[must_use]
    pub fn space_memory_allowed(&self, scope: RoomId) -> bool {
        if self.has_guests(scope) {
            return false;
        }
        let Some(scope_meta) = self.meta.get(&scope) else {
            return false;
        };
        self.viewers(scope).is_some_and(|viewers| {
            viewers.iter().all(|subject| match subject {
                SubjectRef::Direct(object) => {
                    if object.ty.as_str() == TYPE_USER
                        && object.id.as_str().starts_with(EXTERNAL_USER_PREFIX)
                    {
                        return false;
                    }
                    if object.ty.as_str() == TYPE_AGENT
                        && let Some(agent_id) = parse_agent_ref(object)
                        && let Some(&principal_kind) = self.bound_agents.get(&agent_id)
                    {
                        if agent_id.is_main() && principal_kind != PrincipalKind::ExternalPrincipal
                        {
                            return true;
                        }
                        return self
                            .access
                            .agent_belongs_to_space(&agent_id, scope_meta.space, None)
                            .unwrap_or(false);
                    }
                    true
                }
                _ => true,
            })
        })
    }

    /// The memory a session of `agent` in `scope` may recall from: the Agent's own, the
    /// Scope's, each ancestor's that passes containment, and the Space's when nobody outside
    /// the Space (no guest) can view the Scope.
    #[must_use]
    pub fn memory_partitions(&self, scope: RoomId, agent: &AgentId) -> Vec<MemoryPartition> {
        let mut partitions = vec![
            MemoryPartition::Agent(agent.clone()),
            MemoryPartition::Scope(scope),
        ];
        let mut current = self.meta.get(&scope);
        let mut hops = 0;
        while let Some(meta) = current
            && let Some(parent) = meta.parent
            && hops < crate::tree::MAX_TREE_DEPTH
        {
            if parent == meta.room {
                break;
            }
            if self.contains(scope, parent) {
                partitions.push(MemoryPartition::Scope(parent));
            }
            current = self.meta.get(&parent);
            hops += 1;
        }
        if let Some(meta) = self.meta.get(&scope)
            && self.space_memory_allowed(scope)
        {
            partitions.push(MemoryPartition::Space(meta.space));
        }
        partitions
    }

    /// Whether `agent` is an isolated guest in `scope` (via an explicit `channel_guest` or
    /// `thread_guest` relation, or a cross-Space agent binding).
    #[must_use]
    pub fn is_guest_in(&self, scope: RoomId, agent: &AgentId) -> bool {
        if let (Ok(subject), Ok(object)) = (agent_scope_subject(agent), scope_ref(scope)) {
            for rel_name in [REL_CHANNEL_GUEST, REL_THREAD_GUEST] {
                if let Ok(relation) = RelationName::new(rel_name)
                    && self
                        .access
                        .check_relation(&subject, &relation, &object, None)
                        .is_ok_and(|outcome| outcome.allowed)
                {
                    return true;
                }
            }
        }
        let Some(scope_meta) = self.meta.get(&scope) else {
            return false;
        };
        let Some(&principal_kind) = self.bound_agents.get(agent) else {
            return false;
        };
        let is_external = principal_kind == PrincipalKind::ExternalPrincipal;
        if agent.is_main() && !is_external {
            return false;
        }
        !self
            .access
            .agent_belongs_to_space(agent, scope_meta.space, None)
            .unwrap_or(false)
    }

    /// Whether `agent` may read host-Space memory (owner profile, Space facts, Space recall) while
    /// executing inside `scope`: `false` for any guest or any Scope with a guest.
    #[must_use]
    pub fn agent_can_access_space_memory(&self, scope: RoomId, agent: &AgentId) -> bool {
        if self.is_guest_in(scope, agent) {
            return false;
        }
        self.space_memory_allowed(scope)
    }

    /// Memory partitions `agent` may access while executing inside `scope`. A cross-Space or
    /// bounded-thread guest is strictly confined to its own Agent partition and `scope` itself —
    /// never the host Space's memory or any ancestor/sibling Scope.
    #[must_use]
    pub fn agent_memory_partitions(&self, scope: RoomId, agent: &AgentId) -> Vec<MemoryPartition> {
        if self.is_guest_in(scope, agent) {
            return vec![
                MemoryPartition::Agent(agent.clone()),
                MemoryPartition::Scope(scope),
            ];
        }
        self.memory_partitions(scope, agent)
    }

    /// Scopes visible to `agent` when running a turn inside `scope`: a guest sees strictly
    /// `[scope]` and never other host-Space channels or threads.
    #[must_use]
    pub fn agent_visible_scopes_in_host_space(
        &self,
        scope: RoomId,
        agent: &AgentId,
    ) -> Vec<RoomId> {
        if self.is_guest_in(scope, agent) {
            return vec![scope];
        }
        agent_scope_subject(agent).map_or_default(|subject| self.visible_to(&subject))
    }

    /// The Scopes `subject` can view, in id order: a private Channel it isn't in is left out.
    #[must_use]
    pub fn visible_to(&self, subject: &SubjectRef) -> Vec<RoomId> {
        if !self.subjects.contains(subject) {
            return Vec::new();
        }
        let (Ok(can_view), Ok(eval)) = (
            RelationName::new(REL_SCOPE_CAN_VIEW),
            self.access.evaluator(),
        ) else {
            return Vec::new();
        };
        self.viewers
            .iter()
            .filter(|(scope, cell)| match cell.get() {
                Some(viewers) => viewers.contains(subject),
                None => scope_ref(**scope).is_ok_and(|object| {
                    eval.check(self.access.store(), subject, &can_view, &object, None)
                        .is_ok_and(|outcome| outcome.allowed)
                }),
            })
            .map(|(scope, _)| *scope)
            .collect()
    }
}

struct ScopeRelations {
    owner: RelationName,
    member: RelationName,
    parent: RelationName,
    bounded_in: RelationName,
    public_in: RelationName,
    thread_guest: RelationName,
    channel_guest: RelationName,
}

impl ScopeRelations {
    fn new() -> Result<Self, AccessError> {
        let rel = |name: &str| RelationName::new(name).map_err(RebacError::from);
        Ok(Self {
            owner: rel(REL_OWNER)?,
            member: rel(REL_MEMBER)?,
            parent: rel(REL_PARENT)?,
            bounded_in: rel(REL_BOUNDED_IN)?,
            public_in: rel(REL_PUBLIC_IN)?,
            thread_guest: rel(REL_THREAD_GUEST)?,
            channel_guest: rel(REL_CHANNEL_GUEST)?,
        })
    }
}

fn bind_agents_in_access<'a>(
    access: &mut SpaceAccess,
    agents: impl IntoIterator<Item = &'a Agent>,
) -> Result<BTreeMap<AgentId, PrincipalKind>, AccessError> {
    let mut bound = BTreeMap::new();
    for agent in agents {
        access.bind_agent_space(&agent.id, agent.home_space, agent.principal_kind)?;
        bound.insert(agent.id.clone(), agent.principal_kind);
    }
    Ok(bound)
}

fn collect_node_tuples(
    node: &ScopeNode,
    ids: &BTreeSet<RoomId>,
    rels: &ScopeRelations,
    adds: &mut Vec<TupleKey>,
    subjects: &mut BTreeSet<SubjectRef>,
    guests: &mut BTreeSet<RoomId>,
) -> Result<(), AccessError> {
    let scope = scope_ref(node.meta.room).map_err(RebacError::from)?;
    let space = SubjectRef::Direct(space_object(node.meta.space).map_err(RebacError::from)?);
    match (node.meta.lifetime, node.meta.parent) {
        (ScopeLifetime::Bounded, Some(parent)) if ids.contains(&parent) => {
            let parent = SubjectRef::Direct(scope_ref(parent).map_err(RebacError::from)?);
            adds.push(TupleKey::new(
                scope.clone(),
                rels.parent.clone(),
                parent.clone(),
            ));
            adds.push(TupleKey::new(
                scope.clone(),
                rels.bounded_in.clone(),
                parent,
            ));
        }
        _ => {
            adds.push(TupleKey::new(
                scope.clone(),
                rels.parent.clone(),
                space.clone(),
            ));
            if node.meta.lifetime == ScopeLifetime::Ongoing
                && node.meta.visibility == Visibility::Public
            {
                adds.push(TupleKey::new(scope.clone(), rels.public_in.clone(), space));
            }
        }
    }
    for participant in &node.participants {
        let (subject, role) = match participant {
            Participant::Agent(agent, role) => {
                (agent_scope_subject(agent).map_err(RebacError::from)?, *role)
            }
            Participant::External(id, role) => {
                (external_subject(*id).map_err(RebacError::from)?, *role)
            }
        };
        if check_role(node.meta.lifetime, role).is_err() {
            continue;
        }
        let relation = match role {
            ScopeRole::Member => &rels.member,
            ScopeRole::ThreadGuest => {
                guests.insert(node.meta.room);
                &rels.thread_guest
            }
            ScopeRole::ChannelGuest => {
                guests.insert(node.meta.room);
                &rels.channel_guest
            }
        };
        adds.push(TupleKey::new(
            scope.clone(),
            relation.clone(),
            subject.clone(),
        ));
        subjects.insert(subject);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str) -> AgentId {
        AgentId::parse(id).unwrap()
    }

    fn channel(id: i64, visibility: Visibility, agents: &[&str]) -> ScopeNode {
        ScopeNode {
            meta: ScopeMeta {
                room: RoomId::new(id),
                space: SpaceId::PERSONAL,
                visibility,
                lifetime: ScopeLifetime::Ongoing,
                parent: (id != 1).then_some(RoomId::MAIN),
                task: None,
                group_brief: None,
            },
            participants: agents
                .iter()
                .map(|a| Participant::Agent(agent(a), ScopeRole::Member))
                .collect(),
        }
    }

    fn thread(id: i64, parent: i64, participants: Vec<Participant>) -> ScopeNode {
        ScopeNode {
            meta: ScopeMeta {
                room: RoomId::new(id),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                lifetime: ScopeLifetime::Bounded,
                parent: Some(RoomId::new(parent)),
                task: Some(TaskId::new(id)),
                group_brief: None,
            },
            participants,
        }
    }

    fn world() -> Audience {
        Audience::build(
            [
                channel(1, Visibility::Private, &["main"]),
                channel(2, Visibility::Public, &["main"]),
                channel(3, Visibility::Private, &["main", "scribe"]),
                thread(4, 2, vec![]),
                thread(5, 2, vec![Participant::External(7, ScopeRole::ThreadGuest)]),
                thread(
                    6,
                    3,
                    vec![Participant::Agent(agent("critic"), ScopeRole::ThreadGuest)],
                ),
            ],
            [],
        )
        .unwrap()
    }

    fn in_space(mut node: ScopeNode, space: i64) -> ScopeNode {
        node.meta.space = SpaceId::new(space);
        node
    }

    #[test]
    fn the_schema_has_the_scope_type() {
        let registry = crate::rebac::opensecond_schema().unwrap();
        let ty = TypeName::new(TYPE_SCOPE).unwrap();
        for relation in [
            REL_PUBLIC_IN,
            REL_BOUNDED_IN,
            REL_THREAD_GUEST,
            REL_CHANNEL_GUEST,
            REL_SCOPE_CAN_VIEW,
            REL_SCOPE_CAN_POST,
            REL_SCOPE_CAN_MANAGE,
            REL_SCOPE_CAN_READ_ANCESTORS,
        ] {
            assert!(
                registry
                    .relation(&ty, &RelationName::new(relation).unwrap())
                    .is_some(),
                "{relation}"
            );
        }
    }

    #[test]
    fn a_private_channel_is_seen_only_by_its_members() {
        let audience = world();
        let scribe = agent_scope_subject(&agent("scribe")).unwrap();
        let owner = owner_subject().unwrap();
        assert!(audience.check(&scribe, ScopePermission::CanView, RoomId::new(3)));
        assert!(!audience.check(&scribe, ScopePermission::CanView, RoomId::new(1)));
        assert!(!audience.check(&scribe, ScopePermission::CanView, RoomId::new(2)));
        assert!(audience.check(&owner, ScopePermission::CanView, RoomId::new(3)));
        assert!(audience.check(&owner, ScopePermission::CanManage, RoomId::new(3)));
        assert_eq!(
            audience.visible_to(&scribe),
            [RoomId::new(3), RoomId::new(6)]
        );
    }

    #[test]
    fn a_thread_guest_sees_the_thread_and_nothing_above_it() {
        let audience = world();
        let guest = external_subject(7).unwrap();
        assert!(audience.check(&guest, ScopePermission::CanView, RoomId::new(5)));
        assert!(audience.check(&guest, ScopePermission::CanPost, RoomId::new(5)));
        assert!(!audience.check(&guest, ScopePermission::CanReadAncestors, RoomId::new(5)));
        assert!(!audience.check(&guest, ScopePermission::CanView, RoomId::new(2)));
        assert!(!audience.check(&guest, ScopePermission::CanView, RoomId::new(4)));
        let critic = agent_scope_subject(&agent("critic")).unwrap();
        assert!(audience.check(&critic, ScopePermission::CanView, RoomId::new(6)));
        assert!(!audience.check(&critic, ScopePermission::CanView, RoomId::new(3)));
    }

    #[test]
    fn containment_lets_private_read_public_but_never_the_other_way() {
        // A shared Space with a second person in it.
        let dana = SubjectRef::direct(TYPE_USER, "dana").unwrap();
        let audience = Audience::build(
            [
                in_space(channel(10, Visibility::Public, &["main"]), 2),
                in_space(channel(11, Visibility::Private, &["main"]), 2),
            ],
            [(SpaceId::new(2), dana.clone())],
        )
        .unwrap();
        let (public, private) = (RoomId::new(10), RoomId::new(11));
        assert!(audience.contains(private, public));
        assert!(!audience.contains(public, private));
        assert!(audience.check(&dana, ScopePermission::CanView, public));
        assert!(!audience.check(&dana, ScopePermission::CanView, private));
        assert!(!audience.visible_to(&dana).contains(&private));
    }

    #[test]
    fn main_stays_out_of_a_channel_with_another_agent_in_it() {
        let audience = world();
        let (main, public, private) = (RoomId::new(1), RoomId::new(2), RoomId::new(3));
        // Main is private to the owner and the default agent.
        assert!(!audience.contains(private, main));
        assert!(audience.contains(public, main));
        // The scribe can't view the public Channel, so the private one can't read it either.
        assert!(!audience.contains(private, public));
    }

    #[test]
    fn a_thread_reads_its_parent_until_it_has_a_guest() {
        let audience = world();
        assert!(audience.contains(RoomId::new(4), RoomId::new(2)));
        assert!(!audience.contains(RoomId::new(5), RoomId::new(2)));
        assert!(!audience.contains(RoomId::new(6), RoomId::new(3)));
        // Roll-ups still go up: the parent's members can see the Thread.
        assert!(audience.contains(RoomId::new(2), RoomId::new(5)));
        assert!(audience.has_guests(RoomId::new(5)));
        assert!(!audience.space_memory_allowed(RoomId::new(5)));
        assert!(audience.space_memory_allowed(RoomId::new(4)));
    }

    #[test]
    fn memory_stays_in_its_partition() {
        let audience = world();
        let main = AgentId::MAIN;
        let plain = audience.memory_partitions(RoomId::new(4), &main);
        assert!(plain.contains(&MemoryPartition::Agent(main.clone())));
        assert!(plain.contains(&MemoryPartition::Scope(RoomId::new(4))));
        assert!(
            plain.contains(&MemoryPartition::Scope(RoomId::new(2))),
            "its parent"
        );
        assert!(plain.contains(&MemoryPartition::Space(SpaceId::PERSONAL)));
        // A Thread with a guest: no parent, no Space memory.
        let guested = audience.memory_partitions(RoomId::new(5), &main);
        assert_eq!(
            guested,
            [
                MemoryPartition::Agent(main),
                MemoryPartition::Scope(RoomId::new(5))
            ]
        );
        assert_eq!(
            MemoryPartition::of_fact_category("agent-scribe", SpaceId::PERSONAL),
            MemoryPartition::Agent(agent("scribe"))
        );
        assert_eq!(
            MemoryPartition::of_fact_category("people", SpaceId::PERSONAL).key(),
            "space:1"
        );
    }

    #[test]
    fn a_guest_is_refused_in_a_channel() {
        assert_eq!(
            check_role(ScopeLifetime::Ongoing, ScopeRole::ThreadGuest),
            Err(ScopeRefusal::GuestInChannel)
        );
        assert!(check_role(ScopeLifetime::Bounded, ScopeRole::ThreadGuest).is_ok());
        let audience =
            Audience::build([channel(2, Visibility::Public, &[]).tap_guest()], []).unwrap();
        assert!(!audience.has_guests(RoomId::new(2)));
    }

    trait TapGuest {
        fn tap_guest(self) -> Self;
    }

    impl TapGuest for ScopeNode {
        fn tap_guest(mut self) -> Self {
            self.participants
                .push(Participant::External(9, ScopeRole::ThreadGuest));
            self
        }
    }

    #[test]
    fn words_round_trip() {
        for mode in AgentMode::ALL {
            assert_eq!(AgentMode::parse(mode.as_str()), Some(*mode));
        }
        assert_eq!(LanePolicy::parse("per_agent"), Some(LanePolicy::PerAgent));
        assert_eq!(
            ScopeRole::parse("thread_guest"),
            Some(ScopeRole::ThreadGuest)
        );
        assert_eq!(
            ScopeRole::parse("channel_guest"),
            Some(ScopeRole::ChannelGuest)
        );
        for mode in ParticipationMode::ALL {
            assert_eq!(ParticipationMode::parse(mode.as_str()), Some(*mode));
            assert_eq!(
                ParticipationMode::from_agent_mode(mode.to_agent_mode()),
                *mode
            );
        }
        assert_eq!(ParticipationMode::MentionOnly.display_label(), "@only");
        assert_eq!(Visibility::Private.as_str(), "private");
        assert_eq!(
            ScopeLifetime::parse("bounded"),
            Some(ScopeLifetime::Bounded)
        );
    }

    fn test_agent(id: &str, home_space: i64, principal_kind: PrincipalKind) -> Agent {
        Agent {
            id: agent(id),
            name: id.to_owned(),
            role: None,
            persona: None,
            principal: "team".to_owned(),
            dm_room_id: Some(RoomId::new(100 + home_space)),
            project: None,
            spend_cap: None,
            enabled: true,
            worker_shell: false,
            home_space: SpaceId::new(home_space),
            principal_kind,
            reports_to: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            visibility_mode: crate::agents::VisibilityMode::Auto,
            escalation_policy: crate::agents::EscalationPolicy::OneHop,
            escalation_note: None,
            max_concurrent_threads: crate::agents::DEFAULT_MAX_CONCURRENT_THREADS,
            notification_mode: crate::room_notifications::NotificationMode::All,
        }
    }

    #[test]
    fn roster_membership_enforces_space_and_principal_isolation() {
        let main = Agent::main();
        let eng_lead = test_agent("eng-lead", 2, PrincipalKind::InternalSpecialist);
        let liaison = test_agent("northwind-liaison", 3, PrincipalKind::ExternalPrincipal);

        let mut access = SpaceAccess::new().unwrap();
        for a in [&main, &eng_lead, &liaison] {
            access
                .bind_agent_space(&a.id, a.home_space, a.principal_kind)
                .unwrap();
        }

        let personal_channel = channel(10, Visibility::Private, &[]).meta;
        let eng_channel = in_space(channel(20, Visibility::Public, &[]), 2).meta;
        let client_channel = in_space(channel(30, Visibility::Public, &[]), 3).meta;
        let personal_thread = thread(11, 10, vec![]).meta;
        let client_thread = in_space(thread(31, 30, vec![]), 3).meta;

        for (who, scope, kind, role) in [
            (
                &main,
                &personal_channel,
                SpaceKind::Personal,
                ScopeRole::Member,
            ),
            (
                &eng_lead,
                &eng_channel,
                SpaceKind::Shared,
                ScopeRole::Member,
            ),
            (
                &liaison,
                &client_channel,
                SpaceKind::Shared,
                ScopeRole::Member,
            ),
            (
                &eng_lead,
                &client_thread,
                SpaceKind::Shared,
                ScopeRole::ThreadGuest,
            ),
            (
                &liaison,
                &personal_thread,
                SpaceKind::Personal,
                ScopeRole::ThreadGuest,
            ),
        ] {
            assert_eq!(
                check_agent_roster_membership(&access, who, scope, kind, role),
                Ok(())
            );
        }

        for (who, scope, kind, role, expected_code, forbidden) in [
            (
                &liaison,
                &personal_channel,
                SpaceKind::Personal,
                ScopeRole::Member,
                "external_principal_channel_forbidden",
                true,
            ),
            (
                &liaison,
                &eng_channel,
                SpaceKind::Shared,
                ScopeRole::Member,
                "external_principal_channel_forbidden",
                true,
            ),
            (
                &eng_lead,
                &personal_channel,
                SpaceKind::Personal,
                ScopeRole::Member,
                "cross_space_agent_forbidden",
                true,
            ),
            (
                &eng_lead,
                &client_channel,
                SpaceKind::Shared,
                ScopeRole::ThreadGuest,
                "guest_in_channel",
                false,
            ),
        ] {
            let err = check_agent_roster_membership(&access, who, scope, kind, role).unwrap_err();
            assert_eq!(err.code(), expected_code);
            assert_eq!(err.is_forbidden(), forbidden);
        }
    }

    #[test]
    fn audience_with_agents_blocks_cross_space_space_memory_and_parent_cards() {
        let main = Agent::main();
        let eng_lead = test_agent("eng-lead", 2, PrincipalKind::InternalSpecialist);
        let liaison = test_agent("northwind-liaison", 3, PrincipalKind::ExternalPrincipal);

        let personal_channel = channel(1, Visibility::Private, &["main"]);
        let client_channel = in_space(channel(30, Visibility::Public, &["northwind-liaison"]), 3);
        let guest_thread = in_space(
            thread(
                31,
                30,
                vec![Participant::Agent(
                    agent("eng-lead"),
                    ScopeRole::ThreadGuest,
                )],
            ),
            3,
        );
        let audience = Audience::build_with_agents(
            [personal_channel, client_channel, guest_thread],
            [],
            [&main, &eng_lead, &liaison],
        )
        .unwrap();

        assert!(
            audience
                .access()
                .agent_belongs_to_space(&eng_lead.id, SpaceId::new(2), None)
                .unwrap()
        );
        assert!(!audience.contains(RoomId::new(31), RoomId::new(30)));
        assert!(!audience.space_memory_allowed(RoomId::new(31)));
        assert_eq!(
            audience.memory_partitions(RoomId::new(31), &eng_lead.id),
            [
                MemoryPartition::Agent(eng_lead.id),
                MemoryPartition::Scope(RoomId::new(31)),
            ]
        );
    }

    #[test]
    fn audience_scales_to_thousands_of_scopes() {
        let mut nodes = Vec::with_capacity(6_232);
        nodes.push(channel(1, Visibility::Private, &["main"]));
        for i in 2..=16_i64 {
            let vis = if i % 2 == 0 {
                Visibility::Public
            } else {
                Visibility::Private
            };
            let agents: &[&str] = if i == 3 {
                &["main", "scribe"]
            } else {
                &["main"]
            };
            nodes.push(channel(i, vis, agents));
        }
        for i in 17..=6_232_i64 {
            let parent = 1 + (i % 16);
            let participants = if i == 17 {
                vec![Participant::External(7, ScopeRole::ThreadGuest)]
            } else {
                vec![]
            };
            nodes.push(thread(i, parent, participants));
        }
        let main = Agent::main();
        let scribe = test_agent("scribe", 1, PrincipalKind::InternalSpecialist);
        let owner = owner_subject().unwrap();
        let audience =
            Audience::build_with_agents(nodes, [(SpaceId::PERSONAL, owner)], [&main, &scribe])
                .unwrap();

        assert!(audience.space_memory_allowed(RoomId::new(14)));
        assert!(!audience.space_memory_allowed(RoomId::new(17)));
        assert!(audience.contains(RoomId::new(14), RoomId::new(1)));
        assert!(!audience.contains(RoomId::new(3), RoomId::new(1)));
        assert_eq!(
            audience.memory_partitions(RoomId::new(17), &main.id),
            [
                MemoryPartition::Agent(main.id.clone()),
                MemoryPartition::Scope(RoomId::new(17)),
            ]
        );
        let scribe_subj = agent_scope_subject(&scribe.id).unwrap();
        assert!(audience.check(&scribe_subj, ScopePermission::CanView, RoomId::new(3)));
        assert!(!audience.check(&scribe_subj, ScopePermission::CanView, RoomId::new(1)));
        let scribe_visible = audience.visible_to(&scribe_subj);
        assert!(scribe_visible.contains(&RoomId::new(3)));
        assert!(!scribe_visible.contains(&RoomId::new(1)));
        let stranger = SubjectRef::direct(TYPE_USER, "nobody").unwrap();
        assert_eq!(audience.visible_to(&stranger), Vec::new());
    }

    #[test]
    fn direct_dm_rejects_thread_guest_and_never_emits_public_in() {
        assert!(ScopeLifetime::Ongoing.is_top_level());
        assert!(ScopeLifetime::Direct.is_top_level());
        assert!(!ScopeLifetime::Bounded.is_top_level());

        assert_eq!(
            check_role(ScopeLifetime::Direct, ScopeRole::ThreadGuest),
            Err(ScopeRefusal::GuestInChannel)
        );
        assert_eq!(check_role(ScopeLifetime::Direct, ScopeRole::Member), Ok(()));

        let direct_misconfigured = ScopeNode {
            meta: ScopeMeta {
                room: RoomId::new(9),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                lifetime: ScopeLifetime::Direct,
                parent: None,
                task: None,
                group_brief: None,
            },
            participants: vec![
                Participant::Agent(AgentId::MAIN, ScopeRole::Member),
                Participant::Agent(agent("guest-bot"), ScopeRole::ThreadGuest),
            ],
        };
        let main = Agent::main();
        let guest_bot = test_agent("guest-bot", 2, PrincipalKind::ExternalPrincipal);
        let owner = owner_subject().unwrap();
        let member = SubjectRef::direct(TYPE_USER, "space-member").unwrap();
        let audience = Audience::build_with_agents(
            [direct_misconfigured],
            [
                (SpaceId::PERSONAL, owner),
                (SpaceId::PERSONAL, member.clone()),
            ],
            [&main, &guest_bot],
        )
        .unwrap();
        // Neither a space member (via public_in) nor a thread_guest may view a Direct DM.
        assert!(!audience.check(&member, ScopePermission::CanView, RoomId::new(9)));
        assert!(!audience.check(
            &agent_scope_subject(&guest_bot.id).unwrap(),
            ScopePermission::CanView,
            RoomId::new(9),
        ));
        assert!(audience.check(
            &agent_scope_subject(&main.id).unwrap(),
            ScopePermission::CanView,
            RoomId::new(9),
        ));
        assert!(!audience.has_guests(RoomId::new(9)));
    }

    #[test]
    fn chief_of_staff_joins_owned_spaces_while_other_cross_space_agents_stay_isolated() {
        let main = Agent::main();
        let helper = test_agent("personal-helper", 1, PrincipalKind::InternalSpecialist);
        let eng_lead = test_agent("eng-lead", 2, PrincipalKind::InternalSpecialist);
        let liaison = test_agent("northwind-liaison", 3, PrincipalKind::ExternalPrincipal);
        let mut external_main = Agent::main();
        external_main.principal_kind = PrincipalKind::ExternalPrincipal;

        let mut access = SpaceAccess::new().unwrap();
        for a in [&main, &helper, &eng_lead, &liaison] {
            access
                .bind_agent_space(&a.id, a.home_space, a.principal_kind)
                .unwrap();
        }

        let personal_channel = channel(10, Visibility::Private, &[]).meta;
        let eng_channel = in_space(channel(20, Visibility::Public, &[]), 2).meta;
        let eng_thread = in_space(thread(21, 20, vec![]), 2).meta;
        let agent_space_channel = in_space(channel(40, Visibility::Public, &[]), 4).meta;

        for (scope, kind) in [
            (&eng_channel, SpaceKind::Shared),
            (&eng_thread, SpaceKind::Shared),
        ] {
            assert_eq!(
                check_agent_roster_membership(&access, &main, scope, kind, ScopeRole::Member),
                Ok(())
            );
        }

        let main_in_agent_space = check_agent_roster_membership(
            &access,
            &main,
            &agent_space_channel,
            SpaceKind::Agent,
            ScopeRole::Member,
        )
        .unwrap_err();
        assert_eq!(main_in_agent_space.code(), "cross_space_agent_forbidden");
        assert!(main_in_agent_space.is_forbidden());

        for (who, scope, kind, expected_code) in [
            (
                &external_main,
                &personal_channel,
                SpaceKind::Personal,
                "external_principal_channel_forbidden",
            ),
            (
                &external_main,
                &eng_channel,
                SpaceKind::Shared,
                "external_principal_channel_forbidden",
            ),
            (
                &helper,
                &eng_channel,
                SpaceKind::Shared,
                "cross_space_agent_forbidden",
            ),
            (
                &liaison,
                &personal_channel,
                SpaceKind::Personal,
                "external_principal_channel_forbidden",
            ),
            (
                &liaison,
                &eng_channel,
                SpaceKind::Shared,
                "external_principal_channel_forbidden",
            ),
        ] {
            let err = check_agent_roster_membership(&access, who, scope, kind, ScopeRole::Member)
                .unwrap_err();
            assert_eq!(err.code(), expected_code);
            assert!(err.is_forbidden());
        }

        let shared_with_main = in_space(channel(22, Visibility::Public, &["main", "eng-lead"]), 2);
        let shared_with_helper = in_space(channel(23, Visibility::Public, &["personal-helper"]), 2);
        let audience = Audience::build_with_agents(
            [shared_with_main, shared_with_helper],
            [],
            [&main, &helper, &eng_lead],
        )
        .unwrap();
        assert!(audience.space_memory_allowed(RoomId::new(22)));
        let partitions = audience.memory_partitions(RoomId::new(22), &main.id);
        assert!(partitions.contains(&MemoryPartition::Space(SpaceId::new(2))));
        assert!(!partitions.contains(&MemoryPartition::Space(SpaceId::PERSONAL)));
        assert!(!audience.space_memory_allowed(RoomId::new(23)));
    }

    #[test]
    fn channel_guest_is_strictly_isolated_from_host_space_memory_and_channels() {
        let host_agent = test_agent("maya", 2, PrincipalKind::InternalSpecialist);
        let guest_agent = test_agent("eli", 1, PrincipalKind::InternalSpecialist);

        let host_secret = in_space(channel(20, Visibility::Private, &["maya"]), 2);
        let shared_launch = ScopeNode {
            meta: ScopeMeta {
                room: RoomId::new(21),
                space: SpaceId::new(2),
                visibility: Visibility::Private,
                lifetime: ScopeLifetime::Ongoing,
                parent: Some(RoomId::MAIN),
                task: None,
                group_brief: Some("Launch assets".to_owned()),
            },
            participants: vec![
                Participant::Agent(host_agent.id.clone(), ScopeRole::Member),
                Participant::Agent(guest_agent.id.clone(), ScopeRole::ChannelGuest),
            ],
        };
        let host_thread = in_space(thread(22, 21, vec![]), 2);
        let audience = Audience::build_with_agents(
            [host_secret, shared_launch, host_thread],
            [],
            [&host_agent, &guest_agent],
        )
        .unwrap();

        let eli_subj = agent_scope_subject(&guest_agent.id).unwrap();
        assert!(audience.check(&eli_subj, ScopePermission::CanView, RoomId::new(21)));
        assert!(audience.check(&eli_subj, ScopePermission::CanPost, RoomId::new(21)));
        assert!(!audience.check(
            &eli_subj,
            ScopePermission::CanReadAncestors,
            RoomId::new(21)
        ));
        assert!(!audience.check(&eli_subj, ScopePermission::CanView, RoomId::new(20)));
        assert!(!audience.check(&eli_subj, ScopePermission::CanView, RoomId::new(22)));

        assert!(audience.is_guest_in(RoomId::new(21), &guest_agent.id));
        assert!(!audience.is_guest_in(RoomId::new(21), &host_agent.id));
        assert!(audience.has_guests(RoomId::new(21)));
        assert!(!audience.space_memory_allowed(RoomId::new(21)));
        assert!(!audience.agent_can_access_space_memory(RoomId::new(21), &guest_agent.id));
        assert_eq!(
            audience.agent_memory_partitions(RoomId::new(21), &guest_agent.id),
            vec![
                MemoryPartition::Agent(guest_agent.id.clone()),
                MemoryPartition::Scope(RoomId::new(21)),
            ]
        );
        assert_eq!(
            audience.agent_visible_scopes_in_host_space(RoomId::new(21), &guest_agent.id),
            vec![RoomId::new(21)]
        );
        assert_eq!(
            check_role(ScopeLifetime::Bounded, ScopeRole::ChannelGuest),
            Err(ScopeRefusal::ChannelGuestOutsideChannel)
        );
        assert_eq!(
            check_role(ScopeLifetime::Direct, ScopeRole::ChannelGuest),
            Err(ScopeRefusal::ChannelGuestOutsideChannel)
        );
        assert_eq!(
            check_role(ScopeLifetime::Ongoing, ScopeRole::ChannelGuest),
            Ok(())
        );
    }
}
