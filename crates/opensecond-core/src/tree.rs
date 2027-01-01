//! One conversation tree across Main, top-level rooms, and task threads (ADR 0038), kept as a
//! thin adapter over [`opensecond_scope`] (ADR 0045).
//!
//! The tree itself lives in `opensecond_scope::ScopeTree`, which is rooted at Spaces. This module maps
//! OpenSecond's rooms onto it with no change in behavior:
//! - every room belongs to the Personal Space ([`SpaceId::PERSONAL`]), whose home Channel is
//!   [`RoomId::MAIN`], so Main is still above every room and receives every roll-up;
//! - top-level rooms (`task` is `None`) are ongoing Scopes (Channels) directly under the Space;
//! - task threads (`task` is `Some`) are bounded Task Scopes under a room or a parent thread,
//!   never from a thread of another room's tree and never forming a cycle.
//!
//! The ids, error texts, and context wording below are OpenSecond's own; the walks, link rules,
//! read rules, roll-up plan, and context packing are the crate's.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use opensecond_scope::{
    BoundedKind, ContextLabels, Lifetime, LinkEdge, Parent, ScopeNode, ScopeRefusal, ScopeTree,
};

use crate::ids::{MessageId, RoomId, SpaceId};
use crate::room::Room;
use crate::task::TaskId;

pub use opensecond_scope::{
    Budget, CARD_MAX_CHARS, CardRefusal, ContextMessage, DEFAULT_BUDGET_CHARS, LINK_NOTE_MAX_CHARS,
    LinkKind, MAX_ANCHOR_REPLY_CHAIN, MAX_LINKED_CARDS, MAX_RECENT_MESSAGES, MAX_TREE_DEPTH,
    validate_card,
};

/// A validated link ready to persist, with canonicalized endpoints for symmetric links.
pub type NormalizedLink = opensecond_scope::ScopeLink<RoomId>;

/// Recipients that should receive a notification when a source node emits a roll-up.
pub type RollupTargets = opensecond_scope::RollupTargets<RoomId>;

/// Deterministic context block assembled within [`Budget`], together with selection metadata.
pub type AssembledContext = opensecond_scope::AssembledContext<RoomId>;

/// The section headings OpenSecond's prompts have always used, so assembled text stays the same.
const LABELS: ContextLabels = ContextLabels {
    own: "This node's card",
    parent: "Parent node's card",
    home: "Main card",
    anchor_chain: "Anchor message chain",
    linked: "Linked nodes",
    other_linked: "Other linked nodes",
    recents: "Recent conversation",
};

/// A persisted sideways link edge used for permission, cycle, roll-up, and budget checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeLink {
    /// Source node id.
    pub from: RoomId,
    /// Target node id.
    pub to: RoomId,
    /// Link semantics.
    pub kind: LinkKind,
    /// Optional short context note explaining the link.
    pub note: Option<String>,
    /// Last modification timestamp.
    pub updated_at: Timestamp,
}

impl LinkEdge<RoomId> for NodeLink {
    fn source(&self) -> &RoomId {
        &self.from
    }

    fn target(&self) -> &RoomId {
        &self.to
    }

    fn kind(&self) -> LinkKind {
        self.kind
    }
}

/// Why a proposed sideways link was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LinkRefusal {
    /// A node cannot link to itself.
    #[error("room {0} cannot link to itself")]
    SelfLink(RoomId),
    /// One of the link endpoints does not exist in the tree.
    #[error("room {0} does not exist")]
    MissingRoom(RoomId),
    /// Note exceeds [`LINK_NOTE_MAX_CHARS`].
    #[error("link note has {len} characters, maximum is {max}")]
    NoteTooLong {
        /// Actual character count.
        len: usize,
        /// Maximum allowed character count.
        max: usize,
    },
    /// Adding `from depends_on to` would create a dependency cycle.
    #[error("link {from} depends_on {to} would create a dependency cycle")]
    DependencyCycle {
        /// Dependent node.
        from: RoomId,
        /// Dependency target.
        to: RoomId,
    },
    /// Any other link rule of the Scope tree.
    #[error("{0}")]
    ScopeRule(String),
}

impl From<opensecond_scope::LinkRefusal<RoomId>> for LinkRefusal {
    fn from(value: opensecond_scope::LinkRefusal<RoomId>) -> Self {
        use opensecond_scope::LinkRefusal as Scope;
        match value {
            Scope::SelfLink(room) => Self::SelfLink(room),
            Scope::MissingScope(room) => Self::MissingRoom(room),
            Scope::NoteTooLong { len, max } => Self::NoteTooLong { len, max },
            Scope::DependencyCycle { from, to } => Self::DependencyCycle { from, to },
            other => Self::ScopeRule(other.to_string()),
        }
    }
}

/// Why reading another node via `node_read` was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReadRefusal {
    /// Target or reader node does not exist.
    #[error("room {0} does not exist")]
    UnknownNode(RoomId),
    /// Reader has neither tree-line nor sideways-link permission to read target.
    #[error(
        "room {reader} may not read room {target} (not an ancestor, descendant, or linked node)"
    )]
    NotAllowed {
        /// Requesting node.
        reader: RoomId,
        /// Target node.
        target: RoomId,
    },
    /// Any other read rule of the Scope tree.
    #[error("{0}")]
    ScopeRule(String),
}

impl From<opensecond_scope::ReadRefusal<RoomId>> for ReadRefusal {
    fn from(value: opensecond_scope::ReadRefusal<RoomId>) -> Self {
        use opensecond_scope::ReadRefusal as Scope;
        match value {
            Scope::UnknownScope(room) => Self::UnknownNode(room),
            Scope::NotAllowed { reader, target } => Self::NotAllowed { reader, target },
            other => Self::ScopeRule(other.to_string()),
        }
    }
}

/// Minimal projection of a room needed for conversation-tree reasoning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    /// The room or task thread id.
    pub id: RoomId,
    /// Its parent node (`None` for Main, defaulting to Main for non-Main rooms).
    pub parent: Option<RoomId>,
    /// The task this thread belongs to (`None` for top-level rooms).
    pub task: Option<TaskId>,
    /// The message in `parent` this thread branched from.
    pub anchor: Option<MessageId>,
}

impl TreeNode {
    /// Constructs a task-free tree node for a room or bounded thread.
    #[must_use]
    pub const fn new(id: RoomId, parent: Option<RoomId>, anchor: Option<MessageId>) -> Self {
        Self {
            id,
            parent,
            task: None,
            anchor,
        }
    }

    /// Whether this node is Main ([`RoomId::MAIN`]).
    #[must_use]
    pub const fn is_main(&self) -> bool {
        self.id.get() == RoomId::MAIN.get()
    }

    /// Whether this node is a task thread.
    #[must_use]
    pub const fn is_thread(&self) -> bool {
        self.task.is_some()
    }

    /// This node as a Scope of the Personal Space: Main, ongoing Channels, and direct 1:1 DMs
    /// map to `opensecond_scope::Lifetime::Ongoing` at the external crate boundary, while task
    /// threads map to `Lifetime::Bounded(BoundedKind::Task)` under their parent.
    fn to_scope(&self) -> ScopeNode<SpaceId, RoomId, MessageId> {
        let top_level = self.is_main() || !self.is_thread();
        let parent = match self.parent {
            _ if self.is_main() => Parent::Space,
            None | Some(RoomId::MAIN) if top_level => Parent::Space,
            None => Parent::Scope(RoomId::MAIN),
            Some(parent) => Parent::Scope(parent),
        };
        ScopeNode {
            id: self.id,
            space: SpaceId::PERSONAL,
            parent,
            lifetime: if top_level {
                Lifetime::Ongoing
            } else {
                Lifetime::Bounded(BoundedKind::Task)
            },
            anchor: self.anchor,
        }
    }
}

impl From<&Room> for TreeNode {
    fn from(room: &Room) -> Self {
        Self {
            id: room.id,
            parent: room.parent,
            task: room.task,
            anchor: room.anchor,
        }
    }
}

/// Why a proposed tree change or new task thread is invalid.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TreeRefusal {
    /// A room cannot be its own parent.
    #[error("room {0} cannot be its own parent")]
    SelfParent(RoomId),
    /// Setting this parent would create a cycle in the conversation tree.
    #[error("room {room} cannot have {ancestor} as parent because {room} is already its ancestor")]
    Cycle {
        /// The room being updated.
        room: RoomId,
        /// The proposed parent that descends from `room`.
        ancestor: RoomId,
    },
    /// The named parent room does not exist.
    #[error("parent room {0} does not exist")]
    MissingParent(RoomId),
    /// Main is the root and cannot have a parent.
    #[error("Main cannot have a parent room")]
    MainCannotHaveParent,
    /// Main cannot become a task thread.
    #[error("Main cannot be a task thread")]
    MainCannotBeThread,
    /// A thread's parent cannot belong to a different room's tree.
    #[error(
        "parent {parent} belongs to room {actual_root}'s tree, expected room {expected_root}'s tree"
    )]
    CrossTreeParent {
        /// The proposed parent node.
        parent: RoomId,
        /// The top-level room tree expected.
        expected_root: RoomId,
        /// The top-level room tree `parent` actually belongs to.
        actual_root: RoomId,
    },
    /// A task already has its own thread room.
    #[error("{} already has thread room {room}", task.key())]
    TaskAlreadyHasThread {
        /// The task that already owns a thread.
        task: TaskId,
        /// Its existing thread room.
        room: RoomId,
    },
    /// A subtask's thread must have its parent task's thread as its parent.
    #[error("subtask thread parent must be {expected} (parent task's thread), got {actual}")]
    ParentTaskMismatch {
        /// The parent task's thread room.
        expected: RoomId,
        /// The proposed parent room.
        actual: RoomId,
    },
    /// The anchor message does not exist.
    #[error("anchor message {0} does not exist")]
    MissingAnchor(MessageId),
    /// An anchor message must live in the thread's parent room.
    #[error("anchor message {anchor} belongs to room {actual}, not parent room {expected}")]
    AnchorRoomMismatch {
        /// The anchor message id.
        anchor: MessageId,
        /// The expected parent room.
        expected: RoomId,
        /// The room the message actually lives in.
        actual: RoomId,
    },
    /// A family member's room cannot host a task thread.
    #[error("room {0} is a family room and cannot hold task threads")]
    FamilyRoom(RoomId),
    /// Nesting exceeds [`MAX_TREE_DEPTH`].
    #[error("conversation tree depth exceeds the limit of {0}")]
    TooDeep(usize),
    /// Any other shape rule of the Scope tree (a Space or Channel rule rooms cannot break yet).
    #[error("{0}")]
    ScopeRule(String),
}

impl From<ScopeRefusal<SpaceId, RoomId>> for TreeRefusal {
    fn from(value: ScopeRefusal<SpaceId, RoomId>) -> Self {
        match value {
            ScopeRefusal::SelfParent(room) => Self::SelfParent(room),
            ScopeRefusal::Cycle { scope, ancestor } => Self::Cycle {
                room: scope,
                ancestor,
            },
            ScopeRefusal::MissingParent(room) => Self::MissingParent(room),
            ScopeRefusal::HomeCannotHaveParent(_) => Self::MainCannotHaveParent,
            ScopeRefusal::HomeCannotBeBounded(_) => Self::MainCannotBeThread,
            ScopeRefusal::CrossChannelParent {
                parent,
                expected,
                actual,
            } => Self::CrossTreeParent {
                parent,
                expected_root: expected,
                actual_root: actual.unwrap_or(RoomId::MAIN),
            },
            ScopeRefusal::TooDeep(limit) => Self::TooDeep(limit),
            other => Self::ScopeRule(other.to_string()),
        }
    }
}

/// In-memory view of the conversation tree for invariant checks, ancestor walks, and
/// inheritance chains.
#[derive(Clone, Debug, Default)]
pub struct RoomTree {
    nodes: BTreeMap<RoomId, TreeNode>,
    by_task: BTreeMap<TaskId, RoomId>,
    scopes: ScopeTree<SpaceId, RoomId, MessageId>,
}

impl RoomTree {
    /// Builds a tree from `nodes`.
    #[must_use]
    pub fn new(nodes: impl IntoIterator<Item = TreeNode>) -> Self {
        let mut tree = Self::default();
        for node in nodes {
            if let Some(task) = node.task {
                tree.by_task.entry(task).or_insert(node.id);
            }
            tree.nodes.insert(node.id, node);
        }
        let main = TreeNode {
            id: RoomId::MAIN,
            parent: None,
            task: None,
            anchor: None,
        };
        // Main is always present as the Personal Space's home, loaded or not.
        let main = tree.nodes.get(&RoomId::MAIN).unwrap_or(&main).to_scope();
        let rest = tree
            .nodes
            .values()
            .filter(|node| !node.is_main())
            .map(TreeNode::to_scope);
        tree.scopes = ScopeTree::with_homes(
            std::iter::once(main).chain(rest),
            [(SpaceId::PERSONAL, RoomId::MAIN)],
        );
        tree
    }

    /// Builds a tree from existing [`Room`] records.
    #[must_use]
    pub fn from_rooms(rooms: &[Room]) -> Self {
        Self::new(rooms.iter().map(TreeNode::from))
    }

    /// The Space-rooted Scope tree this view adapts.
    #[must_use]
    pub const fn scopes(&self) -> &ScopeTree<SpaceId, RoomId, MessageId> {
        &self.scopes
    }

    /// Looks up a node in the tree.
    #[must_use]
    pub fn get(&self, id: RoomId) -> Option<&TreeNode> {
        self.nodes.get(&id)
    }

    /// Direct parent of `id`: `None` for Main or if `id` is unknown/self-parented.
    #[must_use]
    pub fn parent_of(&self, id: RoomId) -> Option<RoomId> {
        self.scopes.parent_of(&id)
    }

    /// Ancestors of `id`, closest parent first, stopping safely if data contains a cycle.
    #[must_use]
    pub fn ancestors(&self, id: RoomId) -> Vec<RoomId> {
        self.scopes.ancestors(&id)
    }

    /// Whether `candidate` is an ancestor of `of` (strictly above it, not `of` itself).
    #[must_use]
    pub fn is_ancestor(&self, candidate: RoomId, of: RoomId) -> bool {
        self.scopes.is_ancestor(&candidate, &of)
    }

    /// The top-level container owning `id`'s subtree (an ongoing Channel or a `direct` 1:1 DM):
    /// `id` itself if `id` is Main or a top-level room, or the nearest non-thread ancestor for a
    /// bounded Thread (falling back to [`RoomId::MAIN`] if an ancestor is missing).
    #[must_use]
    pub fn top_container(&self, id: RoomId) -> RoomId {
        self.scopes.top_channel(&id).unwrap_or(RoomId::MAIN)
    }

    /// Alias for [`Self::top_container`].
    #[must_use]
    pub fn root_room(&self, id: RoomId) -> RoomId {
        self.top_container(id)
    }

    /// Direct child rooms/threads of `id`, sorted by id.
    #[must_use]
    pub fn children(&self, id: RoomId) -> &[RoomId] {
        self.scopes.children(&id)
    }

    /// All descendant rooms/threads under `id` in breadth-first order.
    #[must_use]
    pub fn descendants(&self, id: RoomId) -> Vec<RoomId> {
        self.scopes.descendants(&id)
    }

    /// The thread room belonging to `task`, if any.
    #[must_use]
    pub fn thread_of_task(&self, task: TaskId) -> Option<RoomId> {
        self.by_task.get(&task).copied()
    }

    /// Inheritance chain starting at `room` followed by its ancestors.
    ///
    /// When `include_main` is `false`, [`RoomId::MAIN`] is omitted unless `room` itself is Main
    /// (useful for model and execution-target inheritance so Main's pin restriction or room-only
    /// settings don't masquerade as a child thread's own setting).
    #[must_use]
    pub fn inheritance_chain(&self, room: RoomId, include_main: bool) -> Vec<RoomId> {
        self.scopes.inheritance_chain(&room, include_main)
    }

    /// Validates changing `room`'s parent to `new_parent`.
    ///
    /// If `expected_root` is provided for a thread, verifies `new_parent` sits within that root
    /// room's tree rather than another room's thread tree.
    ///
    /// # Errors
    ///
    /// Returns [`TreeRefusal`] if setting `new_parent` violates any tree invariant.
    pub fn validate_parent(
        &self,
        room: RoomId,
        new_parent: Option<RoomId>,
        is_thread: bool,
        expected_root: Option<RoomId>,
    ) -> Result<(), TreeRefusal> {
        let is_main = room == RoomId::MAIN;
        let parent = match new_parent {
            None if is_main || !is_thread => Parent::Space,
            Some(RoomId::MAIN) if !is_main && !is_thread => Parent::Space,
            None => Parent::Scope(RoomId::MAIN),
            Some(parent) => Parent::Scope(parent),
        };
        let lifetime = match (&parent, is_thread) {
            (_, true) => Lifetime::Bounded(BoundedKind::Task),
            // Stored rooms may sit under another room. New rooms are always made under Main, so
            // that older shape is checked with the structural rules a nested Scope follows.
            (Parent::Scope(_), false) if !is_main => Lifetime::Bounded(BoundedKind::Thread),
            (_, false) => Lifetime::Ongoing,
        };
        let expected = expected_root.filter(|_| is_thread);
        match self
            .scopes
            .validate_parent(&room, &parent, lifetime, expected.as_ref())
        {
            // A parent whose chain dangles counts as Main's tree, as `root_room` says.
            Err(ScopeRefusal::CrossChannelParent {
                expected: RoomId::MAIN,
                actual: None,
                ..
            }) => self.scopes.validate_parent(&room, &parent, lifetime, None),
            other => other,
        }
        .map_err(TreeRefusal::from)
    }

    /// Validates creating a new task-free bounded thread under `parent`.
    ///
    /// # Errors
    ///
    /// Returns [`TreeRefusal`] if `parent` does not exist or nesting exceeds [`MAX_TREE_DEPTH`].
    pub fn validate_new_bounded_thread(&self, parent: RoomId) -> Result<(), TreeRefusal> {
        let Some(space) = self.scopes.space_of(&parent) else {
            return Err(TreeRefusal::MissingParent(parent));
        };
        self.scopes
            .validate_new_scope(
                space,
                &Parent::Scope(parent),
                Lifetime::Bounded(BoundedKind::Thread),
            )
            .map_err(TreeRefusal::from)
    }

    /// Validates creating a new task thread under `parent` for `task`.
    ///
    /// When the task has a parent task whose thread room is `parent_task_thread`, `parent` must
    /// equal that thread so the task tree and room tree stay aligned.
    ///
    /// # Errors
    ///
    /// Returns [`TreeRefusal`] if the thread violates uniqueness, parent existence, parent-task
    /// alignment, or depth invariants.
    pub fn validate_new_thread(
        &self,
        parent: RoomId,
        task: TaskId,
        parent_task_thread: Option<RoomId>,
    ) -> Result<(), TreeRefusal> {
        if let Some(room) = self.thread_of_task(task) {
            return Err(TreeRefusal::TaskAlreadyHasThread { task, room });
        }
        let Some(space) = self.scopes.space_of(&parent) else {
            return Err(TreeRefusal::MissingParent(parent));
        };
        if let Some(expected) = parent_task_thread
            && parent != expected
        {
            return Err(TreeRefusal::ParentTaskMismatch {
                expected,
                actual: parent,
            });
        }
        self.scopes
            .validate_new_scope(
                space,
                &Parent::Scope(parent),
                Lifetime::Bounded(BoundedKind::Task),
            )
            .map_err(TreeRefusal::from)
    }

    /// Whether `node` exists in the tree (`RoomId::MAIN` is always treated as present).
    #[must_use]
    pub fn has_node(&self, node: RoomId) -> bool {
        self.scopes.contains(&node)
    }

    /// Validates a sideways link between `from` and `to`, checking existence, non-self-link,
    /// note length, `depends_on` acyclicity, and canonical endpoints for `relates_to`.
    ///
    /// # Errors
    ///
    /// Returns [`LinkRefusal`] if any link invariant fails.
    pub fn validate_link(
        &self,
        from: RoomId,
        to: RoomId,
        kind: LinkKind,
        note: Option<&str>,
        existing: &[NodeLink],
    ) -> Result<NormalizedLink, LinkRefusal> {
        self.scopes
            .validate_link(&from, &to, kind, note, existing)
            .map_err(LinkRefusal::from)
    }

    /// Whether `reader` is allowed to read `target`: self, any ancestor, any descendant, or any
    /// directly linked node (in either direction).
    #[must_use]
    pub fn may_read(&self, reader: RoomId, target: RoomId, links: &[NodeLink]) -> bool {
        self.scopes.may_read(&reader, &target, links)
    }

    /// Checks whether `reader` exists and may read `target`, returning a descriptive refusal if not.
    ///
    /// # Errors
    ///
    /// Returns [`ReadRefusal`] if either node is unknown or `reader` lacks tree/link permission.
    pub fn check_read(
        &self,
        reader: RoomId,
        target: RoomId,
        links: &[NodeLink],
    ) -> Result<(), ReadRefusal> {
        self.scopes
            .check_read(&reader, &target, links)
            .map_err(ReadRefusal::from)
    }

    /// Every node id in the tree readable from `reader`.
    #[must_use]
    pub fn readable_nodes(&self, reader: RoomId, links: &[NodeLink]) -> BTreeSet<RoomId> {
        self.scopes.readable_nodes(&reader, links)
    }

    /// Computes roll-up destinations when `source` completes, blocks, asks, or advances a plan step.
    ///
    /// - `parent`: direct parent in the tree (receives a visible roll-up message + `"rollup"` event).
    /// - `informs_recipients`: linked nodes where `source informs other`, excluding `source` and
    ///   `parent`, deduplicated (receive a visible roll-up event + `thread` chip as well as `"link"`).
    /// - `link_recipients`: linked nodes where `other depends_on source` or `source informs other`,
    ///   excluding `source` and `parent` so a parent isn't notified twice. `relates_to` is silent.
    #[must_use]
    pub fn rollup_targets(&self, source: RoomId, links: &[NodeLink]) -> RollupTargets {
        self.scopes.rollup_targets(&source, links)
    }
}

/// One node's card snapshot passed into [`assemble_context`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardEntry {
    /// Node room id.
    pub room: RoomId,
    /// Display name of the room or task thread.
    pub name: String,
    /// Card summary text.
    pub summary: String,
    /// When the card (or link) was last updated.
    pub updated_at: Timestamp,
}

impl CardEntry {
    fn to_scope(&self) -> opensecond_scope::CardEntry<RoomId, Timestamp> {
        opensecond_scope::CardEntry {
            scope: self.room,
            name: self.name.clone(),
            summary: self.summary.clone(),
            updated_at: self.updated_at,
        }
    }
}

/// A linked node's card with its relationship kind and optional note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedCardEntry {
    /// Linked node's card snapshot.
    pub card: CardEntry,
    /// Link kind connecting the current node to this peer.
    pub kind: LinkKind,
    /// Optional short context note on the link.
    pub note: Option<String>,
}

/// All candidate inputs gathered by the server for [`assemble_context`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextInput {
    /// The current node's own card.
    pub own_card: Option<CardEntry>,
    /// Direct parent node's card (skipped if same room as `own_card`).
    pub parent_card: Option<CardEntry>,
    /// Main room's card (skipped if same room as `own_card` or `parent_card`).
    pub main_card: Option<CardEntry>,
    /// Anchor message and the parent messages it replies to, oldest first.
    pub anchor_chain: Vec<ContextMessage>,
    /// Directly linked nodes' cards.
    pub linked_cards: Vec<LinkedCardEntry>,
    /// Recent messages from the current node, oldest first.
    pub recent_messages: Vec<ContextMessage>,
}

impl ContextInput {
    fn to_scope(&self) -> opensecond_scope::ContextInput<RoomId, Timestamp> {
        opensecond_scope::ContextInput {
            own_card: self.own_card.as_ref().map(CardEntry::to_scope),
            parent_card: self.parent_card.as_ref().map(CardEntry::to_scope),
            home_card: self.main_card.as_ref().map(CardEntry::to_scope),
            anchor_chain: self.anchor_chain.clone(),
            linked_cards: self
                .linked_cards
                .iter()
                .map(|linked| opensecond_scope::LinkedCardEntry {
                    card: linked.card.to_scope(),
                    kind: linked.kind,
                    note: linked.note.clone(),
                })
                .collect(),
            recent_messages: self.recent_messages.clone(),
        }
    }
}

/// Assembles deterministic session context strictly bounded by [`Budget`].
///
/// Order: own card -> parent card -> Main card (deduplicated) -> anchor reply chain -> linked
/// cards (`depends_on` first, then `informs`, then `relates_to`, newest updated first; up to
/// `max_linked_cards`, overflow listed by name) -> bounded recent messages (newest selected,
/// rendered oldest-first).
#[must_use]
pub fn assemble_context(input: &ContextInput, budget: &Budget) -> AssembledContext {
    opensecond_scope::assemble_context_with(&input.to_scope(), budget, &LABELS)
}

/// Whether `room` belongs in the top-level room switcher (`task` is empty).
#[must_use]
pub const fn in_switcher(room: &Room) -> bool {
    room.task.is_none()
}

/// Filters `rooms` down to the top-level rooms shown in the switcher (`task` is empty), keeping
/// their input order.
#[must_use]
pub fn switcher_rooms(rooms: &[Room]) -> Vec<&Room> {
    rooms.iter().filter(|room| in_switcher(room)).collect()
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    fn room(id: i64, parent: Option<i64>, task: Option<i64>, anchor: Option<i64>) -> Room {
        Room {
            id: RoomId::new(id),
            name: format!("Room {id}"),
            created_at: Timestamp::UNIX_EPOCH,
            seen_at: None,
            seen_through: None,
            project: None,
            parent: parent.map(RoomId::new),
            task: task.map(TaskId::new),
            anchor: anchor.map(MessageId::new),
            archived_at: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        }
    }

    #[test]
    fn ancestors_and_root_room_follow_the_tree() {
        let rooms = vec![
            room(1, None, None, None),
            room(2, Some(1), None, None),
            room(3, Some(1), None, None),
            room(10, Some(2), Some(42), Some(5)),
            room(11, Some(10), Some(43), Some(9)),
            room(12, Some(1), Some(44), Some(1)),
        ];
        let tree = RoomTree::from_rooms(&rooms);

        assert_eq!(tree.ancestors(RoomId::MAIN), Vec::<RoomId>::new());
        assert_eq!(tree.ancestors(RoomId::new(2)), vec![RoomId::MAIN]);
        assert_eq!(
            tree.ancestors(RoomId::new(11)),
            vec![RoomId::new(10), RoomId::new(2), RoomId::MAIN]
        );
        assert!(tree.is_ancestor(RoomId::new(2), RoomId::new(11)));
        assert!(!tree.is_ancestor(RoomId::new(11), RoomId::new(11)));
        assert!(!tree.is_ancestor(RoomId::new(3), RoomId::new(11)));

        assert_eq!(tree.root_room(RoomId::MAIN), RoomId::MAIN);
        assert_eq!(tree.root_room(RoomId::new(2)), RoomId::new(2));
        assert_eq!(tree.root_room(RoomId::new(10)), RoomId::new(2));
        assert_eq!(tree.root_room(RoomId::new(11)), RoomId::new(2));
        assert_eq!(tree.root_room(RoomId::new(12)), RoomId::MAIN);

        assert_eq!(
            tree.inheritance_chain(RoomId::new(11), false),
            vec![RoomId::new(11), RoomId::new(10), RoomId::new(2)]
        );
        assert_eq!(
            tree.inheritance_chain(RoomId::new(11), true),
            vec![
                RoomId::new(11),
                RoomId::new(10),
                RoomId::new(2),
                RoomId::MAIN
            ]
        );
        assert_eq!(
            tree.descendants(RoomId::new(2)),
            vec![RoomId::new(10), RoomId::new(11)]
        );
        assert_eq!(tree.thread_of_task(TaskId::new(42)), Some(RoomId::new(10)));
    }

    #[test]
    fn rejects_self_parent_cycles_and_cross_tree_parents() {
        let rooms = vec![
            room(1, None, None, None),
            room(2, Some(1), None, None),
            room(3, Some(1), None, None),
            room(10, Some(2), Some(42), Some(5)),
            room(11, Some(10), Some(43), Some(9)),
            room(20, Some(3), Some(44), Some(7)),
        ];
        let tree = RoomTree::from_rooms(&rooms);

        assert_eq!(
            tree.validate_parent(RoomId::MAIN, Some(RoomId::new(2)), false, None),
            Err(TreeRefusal::MainCannotHaveParent)
        );
        assert_eq!(
            tree.validate_parent(RoomId::MAIN, None, true, None),
            Err(TreeRefusal::MainCannotBeThread)
        );
        assert_eq!(
            tree.validate_parent(RoomId::new(10), Some(RoomId::new(10)), true, None),
            Err(TreeRefusal::SelfParent(RoomId::new(10)))
        );
        assert_eq!(
            tree.validate_parent(RoomId::new(10), Some(RoomId::new(11)), true, None),
            Err(TreeRefusal::Cycle {
                room: RoomId::new(10),
                ancestor: RoomId::new(11),
            })
        );
        assert_eq!(
            tree.validate_parent(RoomId::new(2), Some(RoomId::new(999)), false, None),
            Err(TreeRefusal::MissingParent(RoomId::new(999)))
        );
        assert_eq!(
            tree.validate_parent(
                RoomId::new(10),
                Some(RoomId::new(20)),
                true,
                Some(RoomId::new(2))
            ),
            Err(TreeRefusal::CrossTreeParent {
                parent: RoomId::new(20),
                expected_root: RoomId::new(2),
                actual_root: RoomId::new(3),
            })
        );
        assert_eq!(
            tree.validate_parent(
                RoomId::new(11),
                Some(RoomId::new(10)),
                true,
                Some(RoomId::new(2))
            ),
            Ok(())
        );
    }

    #[test]
    fn validates_new_threads_and_depth_limit() {
        let mut rooms = vec![room(1, None, None, None), room(2, Some(1), None, None)];
        let mut parent = 2;
        for step in 0..MAX_TREE_DEPTH {
            let id = 100 + i64::try_from(step).unwrap();
            let task = 1000 + i64::try_from(step).unwrap();
            rooms.push(room(id, Some(parent), Some(task), Some(1)));
            parent = id;
        }
        let tree = RoomTree::from_rooms(&rooms);

        assert_eq!(
            tree.validate_new_thread(RoomId::new(2), TaskId::new(1000), None),
            Err(TreeRefusal::TaskAlreadyHasThread {
                task: TaskId::new(1000),
                room: RoomId::new(100),
            })
        );
        assert_eq!(
            tree.validate_new_thread(RoomId::new(2), TaskId::new(9999), Some(RoomId::new(100))),
            Err(TreeRefusal::ParentTaskMismatch {
                expected: RoomId::new(100),
                actual: RoomId::new(2),
            })
        );
        assert_eq!(
            tree.validate_new_thread(RoomId::new(parent), TaskId::new(9999), None),
            Err(TreeRefusal::TooDeep(MAX_TREE_DEPTH))
        );
        assert_eq!(
            tree.validate_new_thread(RoomId::new(100), TaskId::new(9999), Some(RoomId::new(100))),
            Ok(())
        );
    }

    #[test]
    fn switcher_filters_out_task_threads() {
        let rooms = vec![
            room(1, None, None, None),
            room(2, Some(1), None, None),
            room(10, Some(2), Some(42), Some(5)),
        ];
        let ids: Vec<i64> = switcher_rooms(&rooms)
            .into_iter()
            .map(|r| r.id.get())
            .collect();
        assert_eq!(ids, vec![1, 2]);
        assert!(in_switcher(&rooms[0]));
        assert!(!in_switcher(&rooms[2]));
    }

    fn ts(secs: i64) -> Timestamp {
        Timestamp::from_second(1_700_000_000 + secs).unwrap()
    }

    fn card(id: i64, name: &str, summary: &str, secs: i64) -> CardEntry {
        CardEntry {
            room: RoomId::new(id),
            name: name.to_owned(),
            summary: summary.to_owned(),
            updated_at: ts(secs),
        }
    }

    #[test]
    fn card_validation_trims_and_enforces_limit() {
        assert_eq!(validate_card("   \n\t "), Err(CardRefusal::Empty));
        assert_eq!(validate_card("  ship v1  ").unwrap(), "ship v1");
        let max = "é".repeat(CARD_MAX_CHARS);
        assert_eq!(validate_card(&max).unwrap().chars().count(), CARD_MAX_CHARS);
        let too_long = "é".repeat(CARD_MAX_CHARS + 1);
        assert_eq!(
            validate_card(&too_long),
            Err(CardRefusal::TooLong {
                len: CARD_MAX_CHARS + 1,
                max: CARD_MAX_CHARS,
            })
        );
    }

    #[test]
    fn link_validation_enforces_symmetry_cycles_and_notes() {
        let rooms = vec![
            room(1, None, None, None),
            room(2, Some(1), None, None),
            room(3, Some(1), None, None),
            room(4, Some(1), None, None),
        ];
        let tree = RoomTree::from_rooms(&rooms);
        let r2 = RoomId::new(2);
        let r3 = RoomId::new(3);
        let r4 = RoomId::new(4);

        assert_eq!(
            tree.validate_link(r2, r2, LinkKind::RelatesTo, None, &[]),
            Err(LinkRefusal::SelfLink(r2))
        );
        assert_eq!(
            tree.validate_link(r2, RoomId::new(99), LinkKind::Informs, None, &[]),
            Err(LinkRefusal::MissingRoom(RoomId::new(99)))
        );
        let long_note = "n".repeat(LINK_NOTE_MAX_CHARS + 1);
        assert_eq!(
            tree.validate_link(r2, r3, LinkKind::Informs, Some(&long_note), &[]),
            Err(LinkRefusal::NoteTooLong {
                len: LINK_NOTE_MAX_CHARS + 1,
                max: LINK_NOTE_MAX_CHARS,
            })
        );

        // RelatesTo canonicalizes endpoints to (min, max) and drops blank notes.
        let rel = tree
            .validate_link(r4, r2, LinkKind::RelatesTo, Some("   "), &[])
            .unwrap();
        assert_eq!(rel.from, r2);
        assert_eq!(rel.to, r4);
        assert_eq!(rel.note, None);

        // Direct and transitive depends_on cycles are refused; informs cycles are allowed.
        let existing = vec![
            NodeLink {
                from: r2,
                to: r3,
                kind: LinkKind::DependsOn,
                note: None,
                updated_at: ts(1),
            },
            NodeLink {
                from: r3,
                to: r4,
                kind: LinkKind::DependsOn,
                note: None,
                updated_at: ts(2),
            },
        ];
        assert_eq!(
            tree.validate_link(r4, r2, LinkKind::DependsOn, None, &existing),
            Err(LinkRefusal::DependencyCycle { from: r4, to: r2 })
        );
        assert_eq!(
            tree.validate_link(r3, r2, LinkKind::DependsOn, None, &existing),
            Err(LinkRefusal::DependencyCycle { from: r3, to: r2 })
        );
        assert!(
            tree.validate_link(r4, r2, LinkKind::Informs, Some("ready"), &existing)
                .is_ok()
        );
    }

    #[test]
    fn read_permissions_and_rollup_targets_follow_tree_and_links() {
        let rooms = vec![
            room(1, None, None, None),
            room(2, Some(1), None, None),
            room(3, Some(1), None, None),
            room(10, Some(2), Some(50), Some(1)),
            room(11, Some(10), Some(51), Some(2)),
            room(20, Some(3), Some(60), Some(3)),
        ];
        let tree = RoomTree::from_rooms(&rooms);
        let main = RoomId::MAIN;
        let r2 = RoomId::new(2);
        let r3 = RoomId::new(3);
        let t10 = RoomId::new(10);
        let t11 = RoomId::new(11);
        let t20 = RoomId::new(20);

        let links = vec![
            NodeLink {
                from: t20,
                to: t10,
                kind: LinkKind::DependsOn,
                note: None,
                updated_at: ts(1),
            },
            NodeLink {
                from: t10,
                to: r3,
                kind: LinkKind::Informs,
                note: None,
                updated_at: ts(2),
            },
            NodeLink {
                from: t10,
                to: r2,
                kind: LinkKind::Informs,
                note: Some("parent also linked".to_owned()),
                updated_at: ts(3),
            },
            NodeLink {
                from: main,
                to: t20,
                kind: LinkKind::RelatesTo,
                note: None,
                updated_at: ts(4),
            },
        ];

        // Ancestors, descendants, self, and direct link peers in either direction may read.
        assert!(tree.may_read(t10, t10, &links));
        assert!(tree.may_read(t10, main, &links));
        assert!(tree.may_read(t10, r2, &links));
        assert!(tree.may_read(t10, t11, &links));
        assert!(tree.may_read(t10, t20, &links));
        assert!(tree.may_read(t20, t10, &links));
        assert!(tree.may_read(r3, t10, &links));

        // Unrelated sibling threads cannot read each other.
        assert_eq!(
            tree.check_read(t11, t20, &links),
            Err(ReadRefusal::NotAllowed {
                reader: t11,
                target: t20,
            })
        );
        assert_eq!(
            tree.readable_nodes(t10, &links),
            BTreeSet::from([main, r2, r3, t10, t11, t20])
        );

        // Rollup from t10: parent=r2 (excluded from link_recipients), informs_recipients=[r3], link_recipients=[r3, t20].
        assert_eq!(
            tree.rollup_targets(t10, &links),
            RollupTargets {
                parent: Some(r2),
                informs_recipients: vec![r3],
                link_recipients: vec![r3, t20],
            }
        );
        // Rollup from t20: parent=r3; relates_to Main does NOT produce a link recipient.
        assert_eq!(
            tree.rollup_targets(t20, &links),
            RollupTargets {
                parent: Some(r3),
                informs_recipients: Vec::new(),
                link_recipients: Vec::new(),
            }
        );
    }

    #[test]
    fn context_budget_prioritizes_orders_and_enforces_limits() {
        let mut linked = Vec::new();
        for i in 0..10 {
            let kind = match i {
                0..=2 => LinkKind::RelatesTo,
                3..=5 => LinkKind::Informs,
                _ => LinkKind::DependsOn,
            };
            linked.push(LinkedCardEntry {
                card: card(
                    100 + i,
                    &format!("Peer {i}"),
                    &format!("Summary {i}"),
                    10 + i,
                ),
                kind,
                note: (i == 9).then(|| "blocking".to_owned()),
            });
        }
        let recents: Vec<ContextMessage> = (1..=25)
            .map(|n| ContextMessage {
                author: "Owner".to_owned(),
                text: format!("Recent line {n}"),
            })
            .collect();

        let input = ContextInput {
            own_card: Some(card(10, "Thread", "Current task goal", 50)),
            parent_card: Some(card(1, "Main", "Top supervisor card", 40)),
            // Main matches parent here -> must not be duplicated!
            main_card: Some(card(1, "Main", "Top supervisor card", 40)),
            anchor_chain: vec![
                ContextMessage {
                    author: "Owner".to_owned(),
                    text: "Original thread question".to_owned(),
                },
                ContextMessage {
                    author: "Assistant".to_owned(),
                    text: "Anchor answer".to_owned(),
                },
            ],
            linked_cards: linked,
            recent_messages: recents,
        };

        let ctx = assemble_context(&input, &Budget::default());
        assert!(ctx.text.chars().count() <= DEFAULT_BUDGET_CHARS);
        assert_eq!(ctx.text.matches("Top supervisor card").count(), 1);
        // 8 linked cards fit: 4 DependsOn (rooms 109..=106) + 3 Informs (105..=103) + newest RelatesTo (102).
        assert_eq!(
            ctx.included_linked,
            vec![
                RoomId::new(109),
                RoomId::new(108),
                RoomId::new(107),
                RoomId::new(106),
                RoomId::new(105),
                RoomId::new(104),
                RoomId::new(103),
                RoomId::new(102),
            ]
        );
        assert_eq!(
            ctx.overflow_linked,
            vec![RoomId::new(101), RoomId::new(100)]
        );
        assert!(
            ctx.text
                .contains("Other linked nodes: Peer 1 [relates_to], Peer 0 [relates_to]")
        );
        assert_eq!(ctx.included_recents, MAX_RECENT_MESSAGES);
        // Oldest of the 20 recents is line 6, newest is line 25, rendered oldest-first.
        assert!(!ctx.text.contains("Recent line 5\n"));
        let pos6 = ctx.text.find("Recent line 6").unwrap();
        let pos25 = ctx.text.find("Recent line 25").unwrap();
        assert!(pos6 < pos25);

        // Tight budget with multi-byte UTF-8 still strictly fits without panicking.
        let utf8_input = ContextInput {
            own_card: Some(card(2, "Ü", &"🚀".repeat(500), 1)),
            parent_card: Some(card(1, "Main", &"é".repeat(500), 1)),
            ..ContextInput::default()
        };
        let tight = Budget {
            max_chars: 120,
            ..Budget::default()
        };
        let narrow = assemble_context(&utf8_input, &tight);
        assert!(narrow.text.chars().count() <= 120);
        assert_eq!(
            assemble_context(
                &input,
                &Budget {
                    max_chars: 0,
                    ..Budget::default()
                }
            )
            .text,
            ""
        );
    }
}
