//! The rooms as the assistant sees them across its sessions: finding one by what it is
//! called, creating/updating/archiving rooms (`room_create`, `room_update`, `room_archive`) with
//! live SSE room-list broadcasts, handing something to another room (`room_send`), and what was
//! said in each since a time (`rooms`, and the morning brief).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use jiff::Timestamp;
use opensecond_api::ids::MachineId;
use opensecond_api::room_target::{PinnedTarget, RoomTarget, RoomTargetChange};
use opensecond_api::rooms::{RoomsChangeKind, RoomsEvent};
use opensecond_core::agents::turn_taking::speaker_label;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::event::NewEvent;
use opensecond_core::group_info::validate_group_brief;
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::message::preview;
use opensecond_core::rebac::SpaceAccess;
use opensecond_core::room::Room;
use opensecond_core::scope::{
    ScopeLifetime, ScopeMeta, ScopeRole, Visibility, check_agent_roster_membership,
};
use opensecond_core::task::ProjectId;
use opensecond_core::tree::validate_card;
use opensecond_core::{Clock, RoomId, SpaceId};
use opensecond_db::{
    AgentStore, DbError, DeletedRoom, EventStore, FamilyStore, MessageStore, ProjectStore,
    RoomCardStore, RoomOwnerUpdate, RoomStore, RoomStoreError, ScopeStore, SpaceStore,
};
use tokio::sync::broadcast;

use crate::convert::{project_to_api, room_to_api, timestamp_to_api};
use crate::services::chat::one_line;
use crate::services::room_target::{RoomTargetError, RoomTargetService};

/// Lines of each room in [`RoomsService::said_since`].
const LINES_PER_ROOM: u64 = 12;
/// Characters of each of those lines.
const LINE_LENGTH: usize = 400;
/// Maximum Unicode scalar values in a room's display name.
const MAX_NAME_CHARS: usize = 120;
/// Capacity of the broadcast channel for `rooms` SSE events.
const EVENTS_CAPACITY: usize = 64;

/// Why permanently deleting a channel was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RoomDeleteError {
    /// No room exists with that id.
    #[error("no such room")]
    NotFound,
    /// `Main` cannot be deleted.
    #[error("Main cannot be deleted.")]
    MainProtected,
    /// A configured agent's primary room cannot be deleted.
    #[error("Configured agent rooms cannot be deleted; manage them via agents instead.")]
    AgentRoomProtected,
    /// A family member's room cannot be deleted.
    #[error("Family rooms cannot be deleted.")]
    FamilyRoomProtected,
    /// A bounded task thread cannot be deleted as a channel.
    #[error("Task threads cannot be deleted directly.")]
    TaskThreadNotChannel,
    /// Optimistic concurrency conflict updating `group_brief` (`409 Conflict`).
    #[error("Group brief was updated elsewhere. Showing the latest version.")]
    BriefVersionConflict {
        /// Current persisted brief text.
        current_brief: Option<String>,
        /// Current monotonic brief version.
        current_version: i32,
        /// Author of the current persisted brief.
        updated_by: Option<String>,
    },
    /// Storage failed.
    #[error("database error")]
    Database(#[from] DbError),
}

impl From<RoomStoreError> for RoomDeleteError {
    fn from(error: RoomStoreError) -> Self {
        match error {
            RoomStoreError::NotFound(_) => Self::NotFound,
            RoomStoreError::MainProtected => Self::MainProtected,
            RoomStoreError::AgentRoomProtected => Self::AgentRoomProtected,
            RoomStoreError::FamilyRoomProtected => Self::FamilyRoomProtected,
            RoomStoreError::TaskThreadNotChannel => Self::TaskThreadNotChannel,
            RoomStoreError::Db(err) => Self::Database(err),
            other => {
                tracing::error!(error = %other, "unexpected room store error during delete");
                Self::Database(DbError::CorruptValue {
                    column: "rooms.id",
                    value: other.to_string(),
                })
            }
        }
    }
}

/// Broadcast hub for `rooms` SSE events (room create, update, archive, restore, delete).
#[derive(Clone, Debug)]
pub struct RoomsEvents {
    sender: broadcast::Sender<RoomsEvent>,
    versioner: Arc<OnceLock<crate::services::state_version::StateVersioner>>,
}

impl Default for RoomsEvents {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(EVENTS_CAPACITY);
        Self {
            sender,
            versioner: Arc::default(),
        }
    }
}

impl RoomsEvents {
    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// room-list changes.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.versioner.set(versioner));
    }

    /// Emits a room-list change event to all connected SSE subscribers.
    pub fn send(&self, event: RoomsEvent) {
        if let Some(versioner) = self.versioner.get() {
            versioner.bump_room_and_global(RoomId::new(event.room.get()));
        }
        drop(self.sender.send(event));
    }

    /// Subscribes to subsequent room-list change events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<RoomsEvent> {
        self.sender.subscribe()
    }
}

/// Why something could not be handed to another room.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RoomSendError {
    /// No room is called that.
    #[error("no room \"{0}\"")]
    NoRoom(String),
    /// The room named is the one sending.
    #[error("that's this room")]
    SameRoom,
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Why creating, updating, or archiving a room was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RoomManageError {
    /// The room name is blank, too long, or contains control characters.
    #[error("{0}")]
    InvalidName(String),
    /// Another top-level room already has that name (case-insensitive).
    #[error("{}", duplicate_message(.name, *.existing_id, *.archived))]
    DuplicateName {
        /// Existing room's name.
        name: String,
        /// Existing room's id.
        existing_id: RoomId,
        /// Whether the existing room is archived.
        archived: bool,
    },
    /// No room matched the requested id or name.
    #[error("no room \"{0}\"")]
    NoRoom(String),
    /// No project matched the requested id or name.
    #[error("no project \"{0}\"")]
    NoProject(String),
    /// No Space matched the requested id.
    #[error("no Space {0}")]
    NoSpace(i64),
    /// The room is protected (`Main`, family, or configured agent DM room).
    #[error("{message}")]
    Protected {
        /// Human-readable reason.
        message: String,
        /// Stable machine-readable code (`ErrorBody.code`).
        code: &'static str,
    },
    /// Moving the room violates Space or principal isolation invariants.
    #[error("{message}")]
    Forbidden {
        /// Human-readable reason.
        message: String,
        /// Stable machine-readable code (`ErrorBody.code`).
        code: &'static str,
    },
    /// A bounded thread cannot be modified through channel management routes or tools.
    #[error("Task threads cannot be modified with room management tools.")]
    TaskThreadNotChannel,
    /// The operation is disallowed (for example, invalid target or empty patch).
    #[error("{0}")]
    Refused(String),
    /// Optimistic concurrency conflict updating `group_brief` (`409 Conflict`).
    #[error("Group brief was updated elsewhere. Showing the latest version.")]
    BriefVersionConflict {
        /// Current persisted brief text.
        current_brief: Option<String>,
        /// Current monotonic brief version.
        current_version: i32,
        /// Author of the current persisted brief.
        updated_by: Option<String>,
    },
    /// Storage failed.
    #[error("database error")]
    Database(#[from] DbError),
}

fn duplicate_message(name: &str, existing_id: RoomId, archived: bool) -> String {
    if archived {
        format!(
            "An archived room named \"{name}\" (#{existing_id}) already exists. Restore it with \
             room_update (archived: false) or choose a different name."
        )
    } else if existing_id == RoomId::MAIN {
        format!("A room named \"{name}\" (#{existing_id}) already exists. Choose a different name.")
    } else {
        format!(
            "A room named \"{name}\" (#{existing_id}) already exists. Choose a different name or \
             update room #{existing_id} with room_update."
        )
    }
}

impl From<RoomStoreError> for RoomManageError {
    fn from(error: RoomStoreError) -> Self {
        match error {
            RoomStoreError::DuplicateName {
                name,
                existing_id,
                archived,
            } => Self::DuplicateName {
                name,
                existing_id,
                archived,
            },
            RoomStoreError::NotFound(id) => Self::NoRoom(id.to_string()),
            RoomStoreError::BriefVersionConflict {
                current_brief,
                current_version,
                updated_by,
            } => Self::BriefVersionConflict {
                current_brief,
                current_version,
                updated_by,
            },
            RoomStoreError::Tree(err) => Self::Refused(err.to_string()),
            RoomStoreError::Db(err) => Self::Database(err),
            other => Self::Refused(other.to_string()),
        }
    }
}

impl From<RoomTargetError> for RoomManageError {
    fn from(error: RoomTargetError) -> Self {
        match error {
            RoomTargetError::Refused(why) => Self::Refused(why),
            RoomTargetError::NotFound => Self::Refused("no such room".to_owned()),
            RoomTargetError::Database(err) => Self::Database(err),
        }
    }
}

/// Optional execution target configuration when creating a room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomTargetInput {
    /// Runner machine name; if omitted when `cwd` is given, the sole configured runner hut is used.
    pub machine: Option<String>,
    /// Working folder on the runner hut.
    pub cwd: Option<String>,
    /// Whether the room runs in an isolated git worktree created from `cwd`.
    pub worktree: Option<bool>,
}

/// Partial execution target update when updating a room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RoomTargetPatch {
    /// Leave the execution target unchanged.
    #[default]
    Keep,
    /// Clear the pinned execution target back to `auto`.
    Clear,
    /// Pin or update the execution target (preserving omitted fields when already pinned).
    Pin {
        /// New runner machine name, if changing.
        machine: Option<String>,
        /// New working folder on the runner hut, if changing.
        cwd: Option<String>,
        /// New worktree flag, if changing.
        worktree: Option<bool>,
    },
}

/// Partial project link update when updating a room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ProjectUpdate {
    /// Leave the linked project unchanged.
    #[default]
    Keep,
    /// Unlink any project from the room.
    Clear,
    /// Link the room to the project identified by `id` and/or `name`.
    Set {
        /// Numeric project id.
        id: Option<ProjectId>,
        /// Project name (or numeric id string).
        name: Option<String>,
    },
}

/// Partial description card update when updating a room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DescriptionUpdate {
    /// Leave the room's description card unchanged.
    #[default]
    Keep,
    /// Clear the room's description card.
    Clear,
    /// Set or replace the room's description card.
    Set(String),
}

/// Partial designated group Lead update when updating a room.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LeadAgentUpdate {
    /// Leave the group's designated Lead unchanged.
    #[default]
    Keep,
    /// Clear the group's designated Lead.
    Clear,
    /// Set or replace the group's designated Lead (must be an enabled member of the room roster).
    Set(AgentId),
}

/// Field-level patch applied by [`RoomsService::update_by_id`] and [`RoomsService::update`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomPatch {
    /// New display name, if renaming.
    pub name: Option<String>,
    /// Description card update.
    pub description: DescriptionUpdate,
    /// Editable group brief update (persisted on `rooms.group_brief`).
    pub group_brief: DescriptionUpdate,
    /// Optional expected `group_brief_version` for optimistic concurrency control.
    pub expected_group_brief_version: Option<i32>,
    /// Designated group Lead agent update (persisted on `rooms.lead_agent_id`).
    pub lead_agent_id: LeadAgentUpdate,
    /// Legacy linked project update.
    pub project: ProjectUpdate,
    /// New owning Space id, if moving between Spaces.
    pub space_id: Option<SpaceId>,
    /// Execution target update.
    pub target: RoomTargetPatch,
    /// Archive (`Some(true)`) or restore (`Some(false)`).
    pub archived: Option<bool>,
}

/// Input parameters for creating a room via [`RoomsService::create`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewRoom {
    /// Display name for the room.
    pub name: String,
    /// Owning Space id (`None` defaults to `SpaceId::PERSONAL` and is validated if `SpaceStore`
    /// is attached).
    pub space_id: Option<SpaceId>,
    /// Optional numeric project id to link.
    pub project_id: Option<ProjectId>,
    /// Optional project name (or numeric id text) to link.
    pub project_name: Option<String>,
    /// Optional runner hut / working folder target to pin.
    pub target: RoomTargetInput,
}

/// Input parameters for updating a room via [`RoomsService::update`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomUpdate {
    /// Target room identifier (name or numeric id text).
    pub room: String,
    /// New display name, if renaming.
    pub name: Option<String>,
    /// Description card update.
    pub description: DescriptionUpdate,
    /// Editable group brief update (persisted on `rooms.group_brief`).
    pub group_brief: DescriptionUpdate,
    /// Linked project update.
    pub project: ProjectUpdate,
    /// New owning Space id, if moving between Spaces.
    pub space_id: Option<SpaceId>,
    /// Execution target update.
    pub target: RoomTargetPatch,
    /// Archive (`Some(true)`) or restore (`Some(false)`).
    pub archived: Option<bool>,
}

/// Resulting room snapshot after a create, update, or archive operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedRoom {
    /// The persisted room row.
    pub room: Room,
    /// Owning Space id.
    pub space_id: SpaceId,
    /// `public` or `private`.
    pub visibility: String,
    /// `ongoing`, `direct`, or `bounded`.
    pub kind: String,
    /// Distilled room description card text, when set.
    pub description: Option<String>,
    /// Editable group brief text, when set.
    pub group_brief: Option<String>,
    /// Monotonic revision counter for `group_brief`.
    pub group_brief_version: i32,
    /// Author of the most recent `group_brief` update, when set.
    pub group_brief_updated_by: Option<String>,
    /// Optional designated group Lead agent id, when set.
    pub lead_agent_id: Option<AgentId>,
    /// Name of the linked project, when linked.
    pub project_name: Option<String>,
    /// Saved execution target, when available.
    pub target: Option<RoomTarget>,
    /// `true` when `archive` found the room already archived.
    pub already_archived: bool,
}

/// Finds, creates, updates, and archives rooms, hands things between them, and summarizes what was
/// said in them.
#[derive(Clone, Debug)]
pub struct RoomsService {
    rooms: RoomStore,
    messages: MessageStore,
    events: EventStore,
    clock: Arc<dyn Clock>,
    projects: Option<ProjectStore>,
    spaces: Option<SpaceStore>,
    scopes: Option<ScopeStore>,
    cards: Option<RoomCardStore>,
    agents: Option<AgentStore>,
    family: Option<FamilyStore>,
    targets: Arc<OnceLock<RoomTargetService>>,
    agent_turns: Arc<OnceLock<crate::services::agent_turns::AgentTurns>>,
    sync: Arc<OnceLock<crate::services::sync::SyncService>>,
    post_rate: Arc<std::sync::Mutex<std::collections::HashMap<AgentId, Vec<Timestamp>>>>,
    max_agent_posts_per_hour: u32,
    live_events: RoomsEvents,
}

impl RoomsService {
    /// A service over the rooms, their messages and the events.
    #[must_use]
    pub fn new(
        rooms: RoomStore,
        messages: MessageStore,
        events: EventStore,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            rooms,
            messages,
            events,
            clock,
            projects: None,
            spaces: None,
            scopes: None,
            cards: None,
            agents: None,
            family: None,
            targets: Arc::new(OnceLock::new()),
            agent_turns: Arc::new(OnceLock::new()),
            sync: Arc::new(OnceLock::new()),
            post_rate: Arc::default(),
            max_agent_posts_per_hour: opensecond_core::room_post::MAX_UNPROMPTED_POSTS_PER_HOUR,
            live_events: RoomsEvents::default(),
        }
    }

    /// Attaches the [`ProjectStore`] so rooms can be validated against and linked to projects.
    #[must_use]
    pub fn with_projects(mut self, projects: ProjectStore) -> Self {
        self.projects = Some(projects);
        self
    }

    /// Attaches the [`SpaceStore`] so rooms can be validated and moved across Spaces.
    #[must_use]
    pub fn with_spaces(mut self, spaces: SpaceStore) -> Self {
        self.spaces = Some(spaces);
        self
    }

    /// Attaches the [`ScopeStore`] so room updates respect Scope metadata, rosters, and emit
    /// accurate `spaceId` values on live events.
    #[must_use]
    pub fn with_scopes(mut self, scopes: ScopeStore) -> Self {
        self.scopes = Some(scopes);
        self
    }

    /// Attaches the [`RoomCardStore`] so room descriptions can be read, updated, and cleared.
    #[must_use]
    pub fn with_cards(mut self, cards: RoomCardStore) -> Self {
        self.cards = Some(cards);
        self
    }

    /// Attaches the [`AgentStore`] so configured agent rooms are protected from room management.
    #[must_use]
    pub fn with_agents(mut self, agents: AgentStore) -> Self {
        self.agents = Some(agents);
        self
    }

    /// Attaches the [`FamilyStore`] so family rooms are protected from room management.
    #[must_use]
    pub fn with_family(mut self, family: FamilyStore) -> Self {
        self.family = Some(family);
        self
    }

    /// Configures the per-agent hourly cap on unprompted posts via `agent_send` / `room_send`.
    #[must_use]
    pub fn with_max_agent_posts_per_hour(mut self, cap: u32) -> Self {
        self.max_agent_posts_per_hour = cap;
        self
    }

    /// Configured per-agent hourly cap on unprompted posts.
    #[must_use]
    pub fn max_agent_posts_per_hour(&self) -> u32 {
        self.max_agent_posts_per_hour
    }

    /// Binds [`RoomTargetService`] after construction so room create/update can configure hut
    /// folders and emit live room updates.
    pub fn use_targets(&self, targets: RoomTargetService) {
        drop(self.targets.set(targets));
    }

    /// Binds [`crate::services::agent_turns::AgentTurns`] so lead updates invalidate cached
    /// router state.
    pub fn use_agent_turns(&self, turns: crate::services::agent_turns::AgentTurns) {
        drop(self.agent_turns.set(turns));
    }

    /// Binds [`crate::services::sync::SyncService`] so room lifecycle changes broadcast SSE `v=5`
    /// `room_updated` events.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.sync.set(sync));
    }

    /// Broadcast hub for live `rooms` SSE events.
    #[must_use]
    pub fn events(&self) -> &RoomsEvents {
        &self.live_events
    }

    /// Underlying [`RoomStore`] for reading rooms and task threads.
    #[must_use]
    pub fn store(&self) -> &RoomStore {
        &self.rooms
    }

    /// The room `name` means: its id (digits), `main`, or a room's name in any case (`'s room`
    /// after it ignored), whole or its start, preferring active rooms over archived ones.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn find(&self, name: &str) -> Result<Option<Room>, DbError> {
        let name = name.trim();
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
            return match name.parse::<i64>() {
                Ok(id) => self.rooms.get(RoomId::new(id)).await,
                Err(_) => Ok(None),
            };
        }
        let raw_key = name.to_lowercase();
        let mut key = raw_key.clone();
        for ending in ["'s room", " room"] {
            if let Some(cut) = key.strip_suffix(ending) {
                key = cut.trim_end().to_owned();
            }
        }
        if key.is_empty() && raw_key.is_empty() {
            return Ok(None);
        }
        // The owner's rooms: a family member's room is never handed work by name.
        let rooms = self.rooms.owners().await?;
        if key == "main" || raw_key == "main" {
            return Ok(rooms.into_iter().find(|room| room.id == RoomId::MAIN));
        }
        Ok(pick_room(&rooms, &raw_key, &key).cloned())
    }

    /// Finds a room by id or name for a configured agent across rooms it can see (same home Space
    /// or rooms where it holds membership or a guest grant).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn find_for_agent(&self, agent: &Agent, name: &str) -> Result<Option<Room>, DbError> {
        let trimmed = name.trim();
        let trimmed_id = trimmed
            .strip_prefix("thread-")
            .or_else(|| trimmed.strip_prefix("THREAD-"))
            .unwrap_or(trimmed);
        if !trimmed_id.is_empty() && trimmed_id.chars().all(|c| c.is_ascii_digit()) {
            return match trimmed_id.parse::<i64>() {
                Ok(id) => self.rooms.get(RoomId::new(id)).await,
                Err(_) => Ok(None),
            };
        }
        let no_hash = trimmed.strip_prefix('#').unwrap_or(trimmed).trim();
        let raw_key = no_hash.to_lowercase();
        let mut key = raw_key.clone();
        for ending in ["'s room", " room"] {
            if let Some(cut) = key.strip_suffix(ending) {
                key = cut.trim_end().to_owned();
            }
        }
        if key.is_empty() && raw_key.is_empty() {
            return Ok(None);
        }
        if key == "main" || raw_key == "main" {
            return self.rooms.get(RoomId::MAIN).await;
        }
        let all = self.rooms.list().await?;
        let (metas, rosters) = match &self.scopes {
            Some(scopes) => {
                let ids: Vec<RoomId> = all.iter().map(|room| room.id).collect();
                let metas = scopes.metas_of(&ids).await?;
                let rosters = scopes.rosters_of(&ids).await?;
                (metas, rosters)
            }
            None => (BTreeMap::new(), BTreeMap::new()),
        };
        let visible: Vec<Room> = all
            .into_iter()
            .filter(|room| {
                let same_space = metas
                    .get(&room.id)
                    .is_some_and(|meta| meta.space == agent.home_space);
                let on_roster = rosters
                    .get(&room.id)
                    .is_some_and(|entries| entries.iter().any(|entry| entry.agent == agent.id));
                same_space || on_roster || agent.dm_room_id == Some(room.id)
            })
            .collect();
        if let Some(found) = pick_room_normalized(&visible, &raw_key, &key) {
            return Ok(Some(found.clone()));
        }
        if let Some(agents) = &self.agents
            && let Some(target_agent) = agents
                .list()
                .await?
                .into_iter()
                .find(|candidate| candidate.id.as_str().eq_ignore_ascii_case(&key))
            && let Some(dm_id) = target_agent.dm_room_id
            && let Some(dm_room) = visible.into_iter().find(|room| room.id == dm_id)
        {
            return Ok(Some(dm_room));
        }
        Ok(None)
    }

    /// Checks and records an unprompted post for `agent` against the rolling hourly cap.
    ///
    /// # Errors
    ///
    /// Returns a human-readable rate-limit message if the cap is exceeded.
    pub fn check_and_record_agent_post(&self, agent: &AgentId) -> Result<(), String> {
        use opensecond_core::room_post::{
            RateLimitDecision, UNPROMPTED_POST_WINDOW, check_unprompted_post_rate,
        };
        let now = self.clock.now();
        let cap = self.max_agent_posts_per_hour;
        let mut map = self
            .post_rate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let history = map.entry(agent.clone()).or_default();
        history.retain(|&at| at <= now && now.duration_since(at) < UNPROMPTED_POST_WINDOW);
        match check_unprompted_post_rate(history, now, UNPROMPTED_POST_WINDOW, cap) {
            RateLimitDecision::Allowed { .. } => {
                history.push(now);
                Ok(())
            }
            RateLimitDecision::Exceeded {
                count,
                cap,
                retry_after_secs,
            } => Err(format!(
                "rate_limited: Agent '{agent}' hit the unprompted post limit ({count}/{cap} per hour). Retry in {retry_after_secs}s."
            )),
        }
    }

    /// The owner's room a number names, as a program sends it for a project: the room of the
    /// project with that id, else the room with that id; none when neither is the owner's (a
    /// family member's room is never one).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn numbered(&self, id: i64) -> Result<Option<Room>, DbError> {
        let rooms = self.rooms.owners().await?;
        let of_project = rooms
            .iter()
            .find(|room| room.project.is_some_and(|project| project.get() == id));
        Ok(of_project
            .or_else(|| rooms.iter().find(|room| room.id.get() == id))
            .cloned())
    }

    /// Creates a new top-level room, optionally linked to a project and pinned to a runner hut
    /// folder, and broadcasts a [`RoomsChangeKind::Created`] SSE event.
    ///
    /// # Errors
    ///
    /// [`RoomManageError`] when the name is invalid or already taken, the project or runner hut
    /// does not exist, or storage fails.
    pub async fn create(&self, input: NewRoom) -> Result<ManagedRoom, RoomManageError> {
        let name = validate_room_name(&input.name)?;
        let project = self
            .resolve_project_ref(input.project_id, input.project_name.as_deref())
            .await?;
        let inferred_space = if input.space_id.is_none()
            && let Some((project_id, _)) = &project
        {
            self.infer_project_space(*project_id).await?
        } else {
            None
        };
        let space_id = match &self.spaces {
            Some(spaces) => {
                let valid: Vec<SpaceId> = spaces.list().await?.into_iter().map(|s| s.id).collect();
                let requested = input
                    .space_id
                    .or(inferred_space)
                    .or(Some(SpaceId::PERSONAL));
                opensecond_core::space::validate_room_space(requested, &valid)
                    .map_err(|err| RoomManageError::Refused(err.to_string()))?
            }
            None => input
                .space_id
                .or(inferred_space)
                .unwrap_or(SpaceId::PERSONAL),
        };
        let target = self.resolve_create_target(&input.target).await?;
        let now = self.clock.now();
        let room = self
            .rooms
            .create_owner_in_space(&name, project.as_ref().map(|(id, _)| *id), space_id, now)
            .await?;
        let saved_target = if let Some(target) = target {
            let Some(targets) = self.targets.get() else {
                return Err(RoomManageError::Refused(
                    "Room target service is unavailable.".to_owned(),
                ));
            };
            targets
                .change(
                    room.id,
                    RoomTargetChange {
                        target: Some(target.clone()),
                        server_once: false,
                    },
                )
                .await?;
            Some(target)
        } else {
            self.saved_target(room.id).await?
        };
        self.emit_event(&room, RoomsChangeKind::Created, now).await;
        self.build_managed(room, project.map(|(_, pname)| pname), saved_target, false)
            .await
    }

    /// Updates an existing owner room by name or id (used by MCP `room_update`) and broadcasts an
    /// SSE event when state changes.
    ///
    /// # Errors
    ///
    /// [`RoomManageError`] when the room is missing or protected (`Main`, task thread, family,
    /// configured agent), inputs are invalid or collide, or storage fails.
    pub async fn update(&self, input: RoomUpdate) -> Result<ManagedRoom, RoomManageError> {
        let before = self.require_room(&input.room).await?;
        self.apply_update(
            before,
            RoomPatch {
                name: input.name,
                description: input.description,
                group_brief: input.group_brief,
                expected_group_brief_version: None,
                lead_agent_id: LeadAgentUpdate::Keep,
                project: input.project,
                space_id: input.space_id,
                target: input.target,
                archived: input.archived,
            },
        )
        .await
    }

    /// Updates an existing owner room by numeric [`RoomId`] (used by `PATCH /api/rooms/{id}`),
    /// sharing all validation, isolation, and SSE broadcast invariants with [`Self::update`].
    ///
    /// # Errors
    ///
    /// [`RoomManageError`] when the room is missing or protected (`Main`, bounded thread,
    /// family, configured agent), inputs are invalid or collide, moving Spaces violates roster
    /// isolation, or storage fails.
    pub async fn update_by_id(
        &self,
        id: RoomId,
        patch: RoomPatch,
    ) -> Result<ManagedRoom, RoomManageError> {
        let before = self
            .rooms
            .get(id)
            .await?
            .ok_or_else(|| RoomManageError::NoRoom(id.to_string()))?;
        self.apply_update(before, patch).await
    }

    /// Renames a thread room (allowing thread titles longer than top-level channel names) and
    /// broadcasts a [`RoomsChangeKind::Updated`] SSE event when the name changed.
    ///
    /// # Errors
    ///
    /// [`RoomManageError::InvalidName`], [`RoomManageError::NoRoom`], or
    /// [`RoomManageError::Database`].
    pub async fn rename_thread(
        &self,
        id: RoomId,
        raw_title: &str,
    ) -> Result<Room, RoomManageError> {
        let trimmed = raw_title.trim();
        if trimmed.is_empty() {
            return Err(RoomManageError::InvalidName(
                "thread title must not be empty".to_owned(),
            ));
        }
        if trimmed.chars().any(char::is_control) {
            return Err(RoomManageError::InvalidName(
                "thread title cannot contain control characters".to_owned(),
            ));
        }
        let before = self
            .rooms
            .get(id)
            .await?
            .ok_or_else(|| RoomManageError::NoRoom(id.to_string()))?;
        let updated = self.rooms.rename(id, trimmed).await?;
        if updated.name != before.name {
            self.emit_event(&updated, RoomsChangeKind::Updated, self.clock.now())
                .await;
        }
        Ok(updated)
    }

    /// Archives (`Some(at)`) or restores (`None`) room `id` and broadcasts
    /// [`RoomsChangeKind::Archived`] or [`RoomsChangeKind::Restored`] when the state toggled.
    ///
    /// # Errors
    ///
    /// [`RoomManageError::NoRoom`] or [`RoomManageError::Database`].
    pub async fn set_archived_state(
        &self,
        id: RoomId,
        archived_at: Option<Timestamp>,
    ) -> Result<Room, RoomManageError> {
        let before = self
            .rooms
            .get(id)
            .await?
            .ok_or_else(|| RoomManageError::NoRoom(id.to_string()))?;
        let was_archived = before.is_archived();
        let updated = self.rooms.set_archived(id, archived_at).await?;
        if !was_archived && updated.is_archived() {
            self.emit_event(
                &updated,
                RoomsChangeKind::Archived,
                archived_at.unwrap_or_else(|| self.clock.now()),
            )
            .await;
        } else if was_archived && !updated.is_archived() {
            self.emit_event(&updated, RoomsChangeKind::Restored, self.clock.now())
                .await;
        }
        Ok(updated)
    }

    /// Broadcasts a [`RoomsChangeKind::Created`] SSE event for a newly created channel `id`.
    pub async fn notify_created(&self, id: RoomId) {
        let Ok(Some(room)) = self.rooms.get(id).await else {
            return;
        };
        self.emit_event(&room, RoomsChangeKind::Created, self.clock.now())
            .await;
    }

    async fn apply_update(
        &self,
        before: Room,
        patch: RoomPatch,
    ) -> Result<ManagedRoom, RoomManageError> {
        self.guard_update(&before, &patch).await?;
        validate_nonempty_patch(&patch)?;

        let next_name = patch.name.as_deref().map(validate_room_name).transpose()?;
        let next_description = self.resolve_description_patch(&patch.description)?;
        let next_group_brief = resolve_group_brief_patch(&patch.group_brief)?;
        // Reject stale groupBriefVersion BEFORE mutating any other field on the room.
        if !matches!(next_group_brief, DescriptionPatch::Keep)
            && let Some(expected) = patch.expected_group_brief_version
            && before.group_brief_version != expected
        {
            return Err(RoomManageError::BriefVersionConflict {
                current_brief: before.group_brief.clone(),
                current_version: before.group_brief_version,
                updated_by: before.group_brief_updated_by.clone(),
            });
        }
        self.validate_lead_agent_patch(&before, &patch.lead_agent_id)
            .await?;
        let (project_patch, resolved_project) = match &patch.project {
            ProjectUpdate::Keep => (None, None),
            ProjectUpdate::Clear => (Some(None), None),
            ProjectUpdate::Set { id, name } => {
                let found = self.resolve_project_ref(*id, name.as_deref()).await?;
                (Some(found.as_ref().map(|(pid, _)| *pid)), found)
            }
        };
        let space_changed = self.validate_space_move(&before, patch.space_id).await?;
        let next_target = self.resolve_update_target(before.id, &patch.target).await?;

        let now = self.clock.now();
        let was_archived = before.is_archived();
        let archived_patch = match patch.archived {
            Some(true) if !was_archived => Some(Some(now)),
            Some(false) if was_archived => Some(None),
            Some(_) | None => None,
        };

        let updated = self
            .rooms
            .update_owner_fields(
                before.id,
                RoomOwnerUpdate {
                    name: next_name,
                    project: project_patch,
                    space: patch.space_id,
                    archived_at: archived_patch,
                },
            )
            .await?;

        let description_changed = self
            .apply_description_patch(updated.id, next_description, now)
            .await?;
        let (updated, group_meta_changed) = self
            .apply_group_brief_and_lead_patches(
                updated,
                next_group_brief,
                patch.expected_group_brief_version,
                &patch.lead_agent_id,
                now,
            )
            .await?;
        let target_applied = if let Some(target) = &next_target {
            let Some(targets) = self.targets.get() else {
                return Err(RoomManageError::Refused(
                    "Room target service is unavailable.".to_owned(),
                ));
            };
            targets
                .change(
                    updated.id,
                    RoomTargetChange {
                        target: Some(target.clone()),
                        server_once: false,
                    },
                )
                .await?;
            true
        } else {
            false
        };

        if let Some(kind) = classify_room_update_kind(
            &before,
            &updated,
            space_changed,
            description_changed || group_meta_changed,
            target_applied,
        ) {
            self.emit_event(&updated, kind, now).await;
        }

        let project_name = match resolved_project {
            Some((_, pname)) => Some(pname),
            None => self.project_name_of(updated.project).await?,
        };
        let saved_target = self.saved_target(updated.id).await?;
        self.build_managed(updated, project_name, saved_target, false)
            .await
    }

    async fn apply_group_brief_and_lead_patches(
        &self,
        updated: Room,
        next_group_brief: DescriptionPatch,
        expected_brief_version: Option<i32>,
        lead_patch: &LeadAgentUpdate,
        now: Timestamp,
    ) -> Result<(Room, bool), RoomManageError> {
        let (updated, group_brief_changed) = match next_group_brief {
            DescriptionPatch::Keep => (updated, false),
            DescriptionPatch::Clear => {
                let changed = updated.group_brief.is_some();
                let saved = if changed {
                    self.rooms
                        .set_group_brief_checked(
                            updated.id,
                            None,
                            Some(opensecond_core::scope::OWNER_USER),
                            expected_brief_version,
                            now,
                        )
                        .await?
                } else if let Some(expected) = expected_brief_version
                    && updated.group_brief_version != expected
                {
                    return Err(RoomManageError::BriefVersionConflict {
                        current_brief: updated.group_brief.clone(),
                        current_version: updated.group_brief_version,
                        updated_by: updated.group_brief_updated_by.clone(),
                    });
                } else {
                    updated
                };
                (saved, changed)
            }
            DescriptionPatch::Set(brief) => {
                let changed = updated.group_brief.as_deref() != Some(brief.as_str());
                let saved = if changed {
                    self.rooms
                        .set_group_brief_checked(
                            updated.id,
                            Some(&brief),
                            Some(opensecond_core::scope::OWNER_USER),
                            expected_brief_version,
                            now,
                        )
                        .await?
                } else if let Some(expected) = expected_brief_version
                    && updated.group_brief_version != expected
                {
                    return Err(RoomManageError::BriefVersionConflict {
                        current_brief: updated.group_brief.clone(),
                        current_version: updated.group_brief_version,
                        updated_by: updated.group_brief_updated_by.clone(),
                    });
                } else {
                    updated
                };
                (saved, changed)
            }
        };
        let (updated, lead_changed) = match lead_patch {
            LeadAgentUpdate::Keep => (updated, false),
            LeadAgentUpdate::Clear => {
                let changed = updated.lead_agent_id.is_some();
                let saved = if changed {
                    self.rooms.set_lead_agent(updated.id, None).await?
                } else {
                    updated
                };
                (saved, changed)
            }
            LeadAgentUpdate::Set(lead) => {
                let changed = updated.lead_agent_id.as_ref() != Some(lead);
                let saved = if changed {
                    self.rooms.set_lead_agent(updated.id, Some(lead)).await?
                } else {
                    updated
                };
                (saved, changed)
            }
        };
        if lead_changed && let Some(turns) = self.agent_turns.get() {
            turns.forget_room(updated.id).await;
        }
        Ok((updated, group_brief_changed || lead_changed))
    }

    fn resolve_description_patch(
        &self,
        description: &DescriptionUpdate,
    ) -> Result<DescriptionPatch, RoomManageError> {
        match description {
            DescriptionUpdate::Keep => Ok(DescriptionPatch::Keep),
            DescriptionUpdate::Clear => {
                if self.cards.is_none() {
                    return Err(RoomManageError::Refused(
                        "Room description storage is unavailable.".to_owned(),
                    ));
                }
                Ok(DescriptionPatch::Clear)
            }
            DescriptionUpdate::Set(raw) => {
                if self.cards.is_none() {
                    return Err(RoomManageError::Refused(
                        "Room description storage is unavailable.".to_owned(),
                    ));
                }
                let masked = mask_secrets(raw, &[], None);
                let validated = validate_card(&masked)
                    .map_err(|err| RoomManageError::Refused(err.to_string()))?;
                Ok(DescriptionPatch::Set(validated))
            }
        }
    }

    async fn apply_description_patch(
        &self,
        room_id: RoomId,
        next_description: DescriptionPatch,
        now: Timestamp,
    ) -> Result<bool, RoomManageError> {
        match (next_description, &self.cards) {
            (DescriptionPatch::Set(body), Some(cards)) => {
                let existing = cards.get(room_id).await?.map(|c| c.body);
                if existing.as_deref() == Some(body.as_str()) {
                    Ok(false)
                } else {
                    cards.set(room_id, &body, "person", now).await?;
                    Ok(true)
                }
            }
            (DescriptionPatch::Clear, Some(cards)) => Ok(cards.clear(room_id).await?),
            _ => Ok(false),
        }
    }

    /// Archives an owner room and broadcasts a [`RoomsChangeKind::Archived`] SSE event.
    /// Explicitly refuses to archive `Main`.
    ///
    /// # Errors
    ///
    /// [`RoomManageError`] when the room is `Main`, missing, a task thread/family/agent room, or
    /// storage fails.
    pub async fn archive(&self, room_query: &str) -> Result<ManagedRoom, RoomManageError> {
        let room = self.require_room(room_query).await?;
        if room.is_main() {
            return Err(RoomManageError::Protected {
                message: "Main cannot be archived.".to_owned(),
                code: "main_room_protected",
            });
        }
        self.guard_non_owner_room(&room).await?;
        if room.is_archived() {
            let project_name = self.project_name_of(room.project).await?;
            let target = self.saved_target(room.id).await?;
            return self.build_managed(room, project_name, target, true).await;
        }
        let now = self.clock.now();
        let archived = self.rooms.set_archived(room.id, Some(now)).await?;
        self.emit_event(&archived, RoomsChangeKind::Archived, now)
            .await;
        let project_name = self.project_name_of(archived.project).await?;
        let target = self.saved_target(archived.id).await?;
        self.build_managed(archived, project_name, target, false)
            .await
    }

    /// Checks whether `id` is a deletable channel without stopping sessions or modifying storage,
    /// returning every room id whose active sessions must be stopped (`[id, ...bounded_children]`).
    ///
    /// # Errors
    ///
    /// [`RoomDeleteError`] when the room is missing, protected, a task thread, or storage fails.
    pub async fn prepare_delete(&self, id: RoomId) -> Result<Vec<RoomId>, RoomDeleteError> {
        Ok(self.rooms.check_deletable(id).await?)
    }

    /// Permanently deletes channel `id` (re-checking all guards atomically in the write
    /// transaction) and broadcasts a [`RoomsChangeKind::Deleted`] SSE event.
    ///
    /// # Errors
    ///
    /// [`RoomDeleteError`] when the room is missing, protected, a task thread, or storage fails.
    pub async fn delete_confirmed(&self, id: RoomId) -> Result<DeletedRoom, RoomDeleteError> {
        let space_id = match &self.scopes {
            Some(scopes) => scopes.meta(id).await?.map(|meta| meta.space),
            None => None,
        };
        let deleted = self.rooms.delete_channel(id).await?;
        let now = self.clock.now();
        self.emit_event_with_space(&deleted.room, RoomsChangeKind::Deleted, space_id, now);
        Ok(deleted)
    }

    /// The room `room`, as a sentence names it: `the Main room`, `the Atlas room`.
    async fn called(&self, room: RoomId) -> Result<String, DbError> {
        let name = self
            .rooms
            .get(room)
            .await?
            .map_or_else(|| format!("Room {room}"), |room| room.name);
        Ok(format!("the {name} room"))
    }

    /// Hands `text` from room `from` to the room `to` names: it lands there as an event of
    /// kind `room` (`From the Main room: ...`), which wakes that room's session. The room it
    /// went to.
    ///
    /// # Errors
    ///
    /// [`RoomSendError::NoRoom`], [`RoomSendError::SameRoom`], [`RoomSendError::Database`].
    pub async fn send(&self, from: RoomId, to: &str, text: &str) -> Result<Room, RoomSendError> {
        let target = self
            .find(to)
            .await?
            .ok_or_else(|| RoomSendError::NoRoom(to.trim().to_owned()))?;
        if target.id == from {
            return Err(RoomSendError::SameRoom);
        }
        let who = self.called(from).await?;
        self.events
            .add(
                NewEvent::new(target.id, "room", format!("From {who}: {text}")),
                self.clock.now(),
            )
            .await?;
        Ok(target)
    }

    /// What the owner and the assistant said in each room after `since` (the last 12 lines of
    /// each, oldest first, under the room's name), or in `only`; empty when nothing was.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn said_since(
        &self,
        since: Timestamp,
        only: Option<RoomId>,
    ) -> Result<String, DbError> {
        let agent_names: BTreeMap<AgentId, String> = match &self.agents {
            Some(store) => store
                .list()
                .await?
                .into_iter()
                .map(|agent| (agent.id, agent.name))
                .collect(),
            None => BTreeMap::new(),
        };
        let mut parts = Vec::new();
        for room in self.rooms.owners().await? {
            if only.is_some_and(|only| only != room.id) {
                continue;
            }
            let said = self
                .messages
                .said_since(room.id, since, LINES_PER_ROOM)
                .await?;
            if said.is_empty() {
                continue;
            }
            let lines: Vec<String> = said
                .iter()
                .map(|message| {
                    let at = message.created_at.strftime("%Y-%m-%dT%H:%M");
                    let who = speaker_label(
                        message.author,
                        message.author_agent_id.as_ref(),
                        &agent_names,
                    );
                    let text = preview(&one_line(&message.text), LINE_LENGTH);
                    format!("[{at}] {who}: {text}")
                })
                .collect();
            parts.push(format!("## {}\n{}", room.name, lines.join("\n")));
        }
        Ok(parts.join("\n\n"))
    }

    async fn require_room(&self, query: &str) -> Result<Room, RoomManageError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(RoomManageError::NoRoom(String::new()));
        }
        self.find(trimmed)
            .await?
            .ok_or_else(|| RoomManageError::NoRoom(trimmed.to_owned()))
    }

    async fn guard_non_owner_room(&self, room: &Room) -> Result<(), RoomManageError> {
        if room.is_thread() {
            return Err(RoomManageError::TaskThreadNotChannel);
        }
        if let Some(scopes) = &self.scopes
            && scopes
                .meta(room.id)
                .await?
                .is_some_and(|meta| meta.lifetime == ScopeLifetime::Bounded)
        {
            return Err(RoomManageError::TaskThreadNotChannel);
        }
        if let Some(family) = &self.family
            && family.person_of(room.id).await?.is_some()
        {
            return Err(RoomManageError::Protected {
                message: "Family rooms cannot be modified with room management tools.".to_owned(),
                code: "family_room_protected",
            });
        }
        if let Some(agents) = &self.agents
            && agents
                .list()
                .await?
                .iter()
                .any(|agent| !agent.id.is_main() && agent.dm_room_id == Some(room.id))
        {
            return Err(RoomManageError::Protected {
                message: "Configured agent rooms cannot be modified with room management tools; \
                          manage them via agents instead."
                    .to_owned(),
                code: "agent_room_protected",
            });
        }
        Ok(())
    }

    async fn guard_update(&self, room: &Room, patch: &RoomPatch) -> Result<(), RoomManageError> {
        if room.is_main() {
            if patch.archived == Some(true) {
                return Err(RoomManageError::Protected {
                    message: "Main cannot be archived.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if patch.name.is_some() {
                return Err(RoomManageError::Protected {
                    message: "Main cannot be renamed.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if !matches!(patch.description, DescriptionUpdate::Keep) {
                return Err(RoomManageError::Protected {
                    message: "Main's description cannot be changed here.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if !matches!(patch.group_brief, DescriptionUpdate::Keep) {
                return Err(RoomManageError::Protected {
                    message: "Main's group brief cannot be changed here.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if !matches!(patch.lead_agent_id, LeadAgentUpdate::Keep) {
                return Err(RoomManageError::Protected {
                    message: "Main's group Lead cannot be changed here.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if !matches!(patch.project, ProjectUpdate::Keep) {
                return Err(RoomManageError::Protected {
                    message: "Main cannot be linked to a project.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if patch.space_id.is_some() {
                return Err(RoomManageError::Protected {
                    message: "Main cannot be moved out of the Personal Space.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if !matches!(patch.target, RoomTargetPatch::Keep) {
                return Err(RoomManageError::Protected {
                    message: "Main cannot be pinned to a hut.".to_owned(),
                    code: "main_room_protected",
                });
            }
            if patch.archived == Some(false) {
                return Err(RoomManageError::Protected {
                    message: "Main cannot be modified with room_update.".to_owned(),
                    code: "main_room_protected",
                });
            }
        }
        self.guard_non_owner_room(room).await
    }

    async fn validate_space_move(
        &self,
        before: &Room,
        space_id: Option<SpaceId>,
    ) -> Result<bool, RoomManageError> {
        let Some(next_space) = space_id else {
            return Ok(false);
        };
        if next_space.get() <= 0 {
            return Err(RoomManageError::NoSpace(next_space.get()));
        }
        let Some(spaces) = &self.spaces else {
            return Err(RoomManageError::Refused(
                "Space lookup is unavailable.".to_owned(),
            ));
        };
        let Some(target_space) = spaces.get(next_space).await? else {
            return Err(RoomManageError::NoSpace(next_space.get()));
        };
        let Some(scopes) = &self.scopes else {
            return Err(RoomManageError::Refused(
                "Scope lookup is unavailable.".to_owned(),
            ));
        };
        let Some(current_meta) = scopes.meta(before.id).await? else {
            return Err(RoomManageError::NoRoom(before.id.to_string()));
        };
        if target_space.id == current_meta.space {
            return Ok(false);
        }
        let mut agents_map: BTreeMap<AgentId, Agent> = match &self.agents {
            Some(store) => store
                .list()
                .await?
                .into_iter()
                .map(|agent| (agent.id.clone(), agent))
                .collect(),
            None => BTreeMap::new(),
        };
        agents_map.entry(AgentId::MAIN).or_insert_with(Agent::main);
        let mut access = SpaceAccess::new().map_err(|err| {
            RoomManageError::Database(DbError::CorruptValue {
                column: "configured_agents.home_space",
                value: err.to_string(),
            })
        })?;
        for agent in agents_map.values() {
            if let Err(err) =
                access.bind_agent_space(&agent.id, agent.home_space, agent.principal_kind)
            {
                tracing::warn!(agent = %agent.id, %err, "skipping corrupt agent Space binding");
            }
        }
        let next_meta = ScopeMeta {
            space: target_space.id,
            ..current_meta.clone()
        };
        let stored = scopes.roster(before.id).await?;
        if stored.is_empty() {
            if current_meta.space == SpaceId::PERSONAL
                && let Some(main_agent) = agents_map.get(&AgentId::MAIN)
            {
                check_agent_roster_membership(
                    &access,
                    main_agent,
                    &next_meta,
                    target_space.kind,
                    ScopeRole::Member,
                )
                .map_err(|refusal| RoomManageError::Forbidden {
                    message: refusal.to_string(),
                    code: refusal.code(),
                })?;
            }
        } else {
            for entry in &stored {
                let Some(agent) = agents_map.get(&entry.agent) else {
                    continue;
                };
                if !agent.enabled {
                    continue;
                }
                check_agent_roster_membership(
                    &access,
                    agent,
                    &next_meta,
                    target_space.kind,
                    entry.role,
                )
                .map_err(|refusal| RoomManageError::Forbidden {
                    message: refusal.to_string(),
                    code: refusal.code(),
                })?;
            }
        }
        Ok(true)
    }

    async fn build_managed(
        &self,
        room: Room,
        project_name: Option<String>,
        target: Option<RoomTarget>,
        already_archived: bool,
    ) -> Result<ManagedRoom, RoomManageError> {
        let meta = match &self.scopes {
            Some(scopes) => scopes.meta(room.id).await?,
            None => None,
        };
        let description = match &self.cards {
            Some(cards) => cards.get(room.id).await?.map(|card| card.body),
            None => None,
        };
        let (space_id, visibility, kind) = meta.map_or_else(
            || {
                (
                    SpaceId::PERSONAL,
                    Visibility::Private.as_str().to_owned(),
                    ScopeLifetime::Ongoing.as_str().to_owned(),
                )
            },
            |meta| {
                (
                    meta.space,
                    meta.visibility.as_str().to_owned(),
                    meta.lifetime.as_str().to_owned(),
                )
            },
        );
        let group_brief = room.group_brief.clone();
        let group_brief_version = room.group_brief_version;
        let group_brief_updated_by = room.group_brief_updated_by.clone();
        let lead_agent_id = room.lead_agent_id.clone();
        Ok(ManagedRoom {
            room,
            space_id,
            visibility,
            kind,
            description,
            group_brief,
            group_brief_version,
            group_brief_updated_by,
            lead_agent_id,
            project_name,
            target,
            already_archived,
        })
    }

    async fn validate_lead_agent_patch(
        &self,
        room: &Room,
        lead_patch: &LeadAgentUpdate,
    ) -> Result<(), RoomManageError> {
        let LeadAgentUpdate::Set(agent_id) = lead_patch else {
            return Ok(());
        };
        let Some(agents_store) = &self.agents else {
            return Err(RoomManageError::Refused(
                "Agent lookup is unavailable.".to_owned(),
            ));
        };
        let enabled = if agent_id.is_main() {
            true
        } else {
            match agents_store.get(agent_id).await? {
                Some(agent) => agent.enabled,
                None => {
                    return Err(RoomManageError::Refused(format!(
                        "There is no agent '{agent_id}'."
                    )));
                }
            }
        };
        let Some(scopes_store) = &self.scopes else {
            return Err(RoomManageError::Refused(
                "Scope roster lookup is unavailable.".to_owned(),
            ));
        };
        let roster_entry = scopes_store
            .roster(room.id)
            .await?
            .into_iter()
            .find(|entry| entry.agent == *agent_id);
        let in_roster = roster_entry.is_some();
        let is_guest = roster_entry.is_some_and(|entry| entry.role.is_guest());
        opensecond_core::group_info::validate_lead_agent_eligibility(
            true, enabled, in_roster, is_guest,
        )
        .map_err(|msg| RoomManageError::Refused(msg.to_owned()))?;
        Ok(())
    }

    async fn infer_project_space(&self, project_id: ProjectId) -> Result<Option<SpaceId>, DbError> {
        let room_ids: Vec<RoomId> = self
            .rooms
            .owners()
            .await?
            .into_iter()
            .filter(|room| !room.is_archived() && room.project == Some(project_id))
            .map(|room| room.id)
            .collect();
        if room_ids.is_empty() {
            return Ok(None);
        }
        let mut spaces = BTreeSet::new();
        if let Some(scopes) = &self.scopes {
            let metas = scopes.metas_of(&room_ids).await?;
            for id in room_ids {
                if let Some(meta) = metas.get(&id) {
                    spaces.insert(meta.space);
                }
            }
        } else {
            for id in room_ids {
                if let Some(space) = self.rooms.space_of(id).await? {
                    spaces.insert(space);
                }
            }
        }
        Ok((spaces.len() == 1)
            .then(|| spaces.into_iter().next())
            .flatten())
    }

    async fn resolve_project_ref(
        &self,
        id: Option<ProjectId>,
        name: Option<&str>,
    ) -> Result<Option<(ProjectId, String)>, RoomManageError> {
        if id.is_none() && name.is_none() {
            return Ok(None);
        }
        let Some(store) = &self.projects else {
            return Err(RoomManageError::Refused(
                "Project lookup is unavailable.".to_owned(),
            ));
        };
        if let Some(pid) = id {
            if pid.get() <= 0 {
                return Err(RoomManageError::NoProject(pid.get().to_string()));
            }
            let found = store
                .get(pid)
                .await?
                .ok_or_else(|| RoomManageError::NoProject(format!("#{pid}")))?;
            if let Some(raw_name) = name {
                let trimmed = raw_name.trim();
                if trimmed.is_empty() {
                    return Err(RoomManageError::NoProject(String::new()));
                }
                let matches_id = trimmed.parse::<i64>().is_ok_and(|n| n == pid.get());
                let matches_name = found.name.trim().to_lowercase() == trimmed.to_lowercase();
                if !matches_id && !matches_name {
                    return Err(RoomManageError::Refused(format!(
                        "project_id ({pid}) and project ({trimmed:?}) refer to different projects."
                    )));
                }
            }
            return Ok(Some((found.id, found.name)));
        }
        let raw_name = name.unwrap_or_default();
        let trimmed = raw_name.trim();
        if trimmed.is_empty() {
            return Err(RoomManageError::NoProject(String::new()));
        }
        if trimmed.chars().all(|c| c.is_ascii_digit())
            && let Ok(num) = trimmed.parse::<i64>()
            && num > 0
            && let Some(found) = store.get(ProjectId::new(num)).await?
        {
            return Ok(Some((found.id, found.name)));
        }
        let key = trimmed.to_lowercase();
        let found = store
            .list()
            .await?
            .into_iter()
            .find(|project| project.name.trim().to_lowercase() == key)
            .ok_or_else(|| RoomManageError::NoProject(trimmed.to_owned()))?;
        Ok(Some((found.id, found.name)))
    }

    async fn project_name_of(
        &self,
        project: Option<ProjectId>,
    ) -> Result<Option<String>, RoomManageError> {
        let Some(pid) = project else {
            return Ok(None);
        };
        let Some(store) = &self.projects else {
            return Ok(None);
        };
        Ok(store.get(pid).await?.map(|p| p.name))
    }

    async fn saved_target(&self, room: RoomId) -> Result<Option<RoomTarget>, RoomManageError> {
        let Some(targets) = self.targets.get() else {
            return Ok(None);
        };
        Ok(Some(targets.saved_target(room).await?))
    }

    async fn resolve_create_target(
        &self,
        input: &RoomTargetInput,
    ) -> Result<Option<RoomTarget>, RoomManageError> {
        if input.machine.is_none() && input.cwd.is_none() && input.worktree.is_none() {
            return Ok(None);
        }
        let Some(targets) = self.targets.get() else {
            return Err(RoomManageError::Refused(
                "Room target service is unavailable.".to_owned(),
            ));
        };
        let cwd = match input.cwd.as_deref() {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(RoomManageError::Refused(
                        "Choose a folder on the hut.".to_owned(),
                    ));
                }
                trimmed.to_owned()
            }
            None => {
                return Err(RoomManageError::Refused(
                    "Specify cwd (a folder on the hut) along with machine.".to_owned(),
                ));
            }
        };
        let machine = resolve_runner_machine(targets, input.machine.as_deref(), None).await?;
        Ok(Some(RoomTarget::Pinned(PinnedTarget {
            machine: MachineId::from(machine),
            cwd,
            worktree: input.worktree.unwrap_or(false),
        })))
    }

    async fn resolve_update_target(
        &self,
        room: RoomId,
        patch: &RoomTargetPatch,
    ) -> Result<Option<RoomTarget>, RoomManageError> {
        match patch {
            RoomTargetPatch::Keep => Ok(None),
            RoomTargetPatch::Clear => {
                if self.targets.get().is_none() {
                    return Err(RoomManageError::Refused(
                        "Room target service is unavailable.".to_owned(),
                    ));
                }
                Ok(Some(RoomTarget::Auto))
            }
            RoomTargetPatch::Pin {
                machine,
                cwd,
                worktree,
            } => {
                let Some(targets) = self.targets.get() else {
                    return Err(RoomManageError::Refused(
                        "Room target service is unavailable.".to_owned(),
                    ));
                };
                if cwd.as_deref().is_some_and(|raw| raw.trim().is_empty()) {
                    return Err(RoomManageError::Refused(
                        "Choose a folder on the hut.".to_owned(),
                    ));
                }
                let current = targets.saved_target(room).await?;
                let existing = current.pinned();
                let resolved_cwd = cwd
                    .as_deref()
                    .map(|raw| raw.trim().to_owned())
                    .or_else(|| existing.map(|pin| pin.cwd.clone()))
                    .ok_or_else(|| {
                        RoomManageError::Refused(
                            "Specify cwd (a folder on the hut) to pin this room.".to_owned(),
                        )
                    })?;
                let resolved_machine = resolve_runner_machine(
                    targets,
                    machine.as_deref(),
                    existing.map(|pin| pin.machine.as_str()),
                )
                .await?;
                let resolved_worktree =
                    worktree.unwrap_or_else(|| existing.is_some_and(|pin| pin.worktree));
                Ok(Some(RoomTarget::Pinned(PinnedTarget {
                    machine: MachineId::from(resolved_machine),
                    cwd: resolved_cwd,
                    worktree: resolved_worktree,
                })))
            }
        }
    }

    async fn emit_event(&self, room: &Room, kind: RoomsChangeKind, at: Timestamp) {
        let space_id = match &self.scopes {
            Some(scopes) => scopes.meta(room.id).await.ok().flatten().map(|m| m.space),
            None => None,
        };
        self.emit_event_with_space(room, kind, space_id, at);
    }

    fn emit_event_with_space(
        &self,
        room: &Room,
        kind: RoomsChangeKind,
        space_id: Option<SpaceId>,
        at: Timestamp,
    ) {
        let deleted = matches!(kind, RoomsChangeKind::Deleted);
        self.live_events.send(RoomsEvent {
            room: room_to_api(room.id),
            kind,
            name: room.name.clone(),
            project: room.project.map(project_to_api),
            space_id: space_id.map(SpaceId::get),
            archived: room.is_archived(),
            at: timestamp_to_api(at),
        });
        if let Some(sync) = self.sync.get().cloned() {
            let rid = room.id;
            tokio::spawn(async move {
                sync.publish_room(rid, space_id, deleted).await;
            });
        }
    }
}

/// Validates and trims a top-level room or channel display name (1..=120 chars, no control chars).
///
/// # Errors
///
/// [`RoomManageError::InvalidName`] when empty, too long, or containing control characters.
pub(crate) fn validate_room_name(raw: &str) -> Result<String, RoomManageError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RoomManageError::InvalidName(
            "Room name cannot be empty.".to_owned(),
        ));
    }
    if trimmed.chars().count() > MAX_NAME_CHARS {
        return Err(RoomManageError::InvalidName(format!(
            "Room name cannot exceed {MAX_NAME_CHARS} characters."
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(RoomManageError::InvalidName(
            "Room name cannot contain control characters.".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

async fn resolve_runner_machine(
    targets: &RoomTargetService,
    explicit: Option<&str>,
    fallback: Option<&str>,
) -> Result<String, RoomManageError> {
    if let Some(raw) = explicit {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(RoomManageError::Refused(
                "Runner machine cannot be blank.".to_owned(),
            ));
        }
        if !targets.has_runner(trimmed) {
            return Err(RoomManageError::Refused(format!(
                "No runner called {trimmed}."
            )));
        }
        return Ok(trimmed.to_owned());
    }
    if let Some(existing) = fallback {
        return Ok(existing.to_owned());
    }
    let huts = targets.hut_statuses().await?;
    match huts.as_slice() {
        [] => Err(RoomManageError::Refused(
            "Cannot pin folder without a runner hut: no runner huts are configured.".to_owned(),
        )),
        [sole] => Ok(sole.machine.clone()),
        many => {
            let names: Vec<&str> = many.iter().map(|hut| hut.machine.as_str()).collect();
            Err(RoomManageError::Refused(format!(
                "Multiple runner huts are available ({}). Pass machine along with cwd to choose \
                 one.",
                names.join(", ")
            )))
        }
    }
}

fn pick_room_normalized<'a>(rooms: &'a [Room], raw_key: &str, key: &str) -> Option<&'a Room> {
    let matches_exact = |name: &str, target: &str| {
        let lower = name.to_lowercase();
        let stripped = lower.strip_prefix('#').unwrap_or(&lower);
        lower == target || stripped == target
    };
    let matches_prefix = |name: &str, target: &str| {
        let lower = name.to_lowercase();
        let stripped = lower.strip_prefix('#').unwrap_or(&lower);
        lower.starts_with(target) || stripped.starts_with(target)
    };
    for want_archived in [false, true] {
        if let Some(found) = rooms
            .iter()
            .find(|room| room.is_archived() == want_archived && matches_exact(&room.name, raw_key))
        {
            return Some(found);
        }
        if !key.is_empty()
            && let Some(found) = rooms
                .iter()
                .find(|room| room.is_archived() == want_archived && matches_exact(&room.name, key))
        {
            return Some(found);
        }
        if !key.is_empty()
            && let Some(found) = rooms
                .iter()
                .find(|room| room.is_archived() == want_archived && matches_prefix(&room.name, key))
        {
            return Some(found);
        }
    }
    None
}

fn pick_room<'a>(rooms: &'a [Room], raw_key: &str, key: &str) -> Option<&'a Room> {
    for want_archived in [false, true] {
        if let Some(found) = rooms
            .iter()
            .find(|room| room.is_archived() == want_archived && room.name.to_lowercase() == raw_key)
        {
            return Some(found);
        }
        if !key.is_empty()
            && let Some(found) = rooms
                .iter()
                .find(|room| room.is_archived() == want_archived && room.name.to_lowercase() == key)
        {
            return Some(found);
        }
        if !key.is_empty()
            && let Some(found) = rooms.iter().find(|room| {
                room.is_archived() == want_archived && room.name.to_lowercase().starts_with(key)
            })
        {
            return Some(found);
        }
    }
    None
}

enum DescriptionPatch {
    Keep,
    Clear,
    Set(String),
}

fn resolve_group_brief_patch(
    brief: &DescriptionUpdate,
) -> Result<DescriptionPatch, RoomManageError> {
    match brief {
        DescriptionUpdate::Keep => Ok(DescriptionPatch::Keep),
        DescriptionUpdate::Clear => Ok(DescriptionPatch::Clear),
        DescriptionUpdate::Set(raw) => {
            let masked = mask_secrets(raw, &[], None);
            match validate_group_brief(&masked) {
                Ok(Some(valid)) => Ok(DescriptionPatch::Set(valid)),
                Ok(None) => Ok(DescriptionPatch::Clear),
                Err(msg) => Err(RoomManageError::Refused(msg.to_owned())),
            }
        }
    }
}

fn validate_nonempty_patch(patch: &RoomPatch) -> Result<(), RoomManageError> {
    if patch.name.is_none()
        && matches!(patch.description, DescriptionUpdate::Keep)
        && matches!(patch.group_brief, DescriptionUpdate::Keep)
        && matches!(patch.lead_agent_id, LeadAgentUpdate::Keep)
        && matches!(patch.project, ProjectUpdate::Keep)
        && patch.space_id.is_none()
        && matches!(patch.target, RoomTargetPatch::Keep)
        && patch.archived.is_none()
    {
        return Err(RoomManageError::Refused(
            "Specify at least one field to update (name, description, groupBrief, spaceId, \
             project_id, project, machine, cwd, worktree, or archived)."
                .to_owned(),
        ));
    }
    Ok(())
}

fn classify_room_update_kind(
    before: &Room,
    updated: &Room,
    space_changed: bool,
    description_changed: bool,
    target_applied: bool,
) -> Option<RoomsChangeKind> {
    let was_archived = before.is_archived();
    if !was_archived && updated.is_archived() {
        Some(RoomsChangeKind::Archived)
    } else if was_archived && !updated.is_archived() {
        Some(RoomsChangeKind::Restored)
    } else if updated.name != before.name
        || updated.project != before.project
        || space_changed
        || description_changed
        || target_applied
    {
        Some(RoomsChangeKind::Updated)
    } else {
        None
    }
}
