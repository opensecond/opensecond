//! The rooms as the assistant sees them across its sessions: finding one by what it is
//! called, creating/updating/archiving rooms (`room_create`, `room_update`, `room_archive`) with
//! live SSE room-list broadcasts, handing something to another room (`room_send`), and what was
//! said in each since a time (`rooms`, and the morning brief).

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use jiff::Timestamp;
use opensecond_api::ids::MachineId;
use opensecond_api::room_target::{PinnedTarget, RoomTarget, RoomTargetChange};
use opensecond_api::rooms::{RoomsChangeKind, RoomsEvent};
use opensecond_core::agents::AgentId;
use opensecond_core::agents::turn_taking::speaker_label;
use opensecond_core::event::NewEvent;
use opensecond_core::message::preview;
use opensecond_core::room::Room;
use opensecond_core::task::ProjectId;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    AgentStore, DbError, DeletedRoom, EventStore, FamilyStore, MessageStore, ProjectStore,
    RoomStore, RoomStoreError,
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
    /// The operation is disallowed (for example, archiving Main or a special room, or invalid target).
    #[error("{0}")]
    Refused(String),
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

/// Input parameters for creating a room via [`RoomsService::create`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewRoom {
    /// Display name for the room.
    pub name: String,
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
    /// Linked project update.
    pub project: ProjectUpdate,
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
    agents: Option<AgentStore>,
    family: Option<FamilyStore>,
    targets: Arc<OnceLock<RoomTargetService>>,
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
            agents: None,
            family: None,
            targets: Arc::new(OnceLock::new()),
            live_events: RoomsEvents::default(),
        }
    }

    /// Attaches the [`ProjectStore`] so rooms can be validated against and linked to projects.
    #[must_use]
    pub fn with_projects(mut self, projects: ProjectStore) -> Self {
        self.projects = Some(projects);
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

    /// Binds [`RoomTargetService`] after construction so room create/update can configure hut
    /// folders and emit live room updates.
    pub fn use_targets(&self, targets: RoomTargetService) {
        drop(self.targets.set(targets));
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
        let name = validate_name(&input.name)?;
        let project = self
            .resolve_project_ref(input.project_id, input.project_name.as_deref())
            .await?;
        let target = self.resolve_create_target(&input.target).await?;
        let now = self.clock.now();
        let room = self
            .rooms
            .create_owner(&name, project.as_ref().map(|(id, _)| *id), now)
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
        self.emit_event(&room, RoomsChangeKind::Created, now);
        Ok(ManagedRoom {
            room,
            project_name: project.map(|(_, pname)| pname),
            target: saved_target,
            already_archived: false,
        })
    }

    /// Updates an existing owner room (rename, link/unlink project, update execution target, or
    /// archive/restore) and broadcasts an SSE event when state changes.
    ///
    /// # Errors
    ///
    /// [`RoomManageError`] when the room is missing or protected (`Main`, task thread, family,
    /// configured agent), inputs are invalid or collide, or storage fails.
    pub async fn update(&self, input: RoomUpdate) -> Result<ManagedRoom, RoomManageError> {
        let before = self.require_room(&input.room).await?;
        self.guard_update(&before, &input).await?;

        if input.name.is_none()
            && matches!(input.project, ProjectUpdate::Keep)
            && matches!(input.target, RoomTargetPatch::Keep)
            && input.archived.is_none()
        {
            return Err(RoomManageError::Refused(
                "Specify at least one field to update (name, project_id, project, machine, cwd, \
                 worktree, or archived)."
                    .to_owned(),
            ));
        }

        let next_name = input.name.as_deref().map(validate_name).transpose()?;
        let (project_patch, resolved_project) = match &input.project {
            ProjectUpdate::Keep => (None, None),
            ProjectUpdate::Clear => (Some(None), None),
            ProjectUpdate::Set { id, name } => {
                let found = self.resolve_project_ref(*id, name.as_deref()).await?;
                (Some(found.as_ref().map(|(pid, _)| *pid)), found)
            }
        };
        let next_target = self.resolve_update_target(before.id, &input.target).await?;

        let now = self.clock.now();
        let was_archived = before.is_archived();
        let archived_patch = match input.archived {
            Some(true) if !was_archived => Some(Some(now)),
            Some(false) if was_archived => Some(None),
            Some(_) | None => None,
        };

        let updated = self
            .rooms
            .update_owner(
                before.id,
                next_name.as_deref(),
                project_patch,
                archived_patch,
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

        let kind = if !was_archived && updated.is_archived() {
            Some(RoomsChangeKind::Archived)
        } else if was_archived && !updated.is_archived() {
            Some(RoomsChangeKind::Restored)
        } else if updated.name != before.name || updated.project != before.project || target_applied
        {
            Some(RoomsChangeKind::Updated)
        } else {
            None
        };
        if let Some(kind) = kind {
            self.emit_event(&updated, kind, now);
        }

        let project_name = match resolved_project {
            Some((_, pname)) => Some(pname),
            None => self.project_name_of(updated.project).await?,
        };
        let saved_target = self.saved_target(updated.id).await?;
        Ok(ManagedRoom {
            room: updated,
            project_name,
            target: saved_target,
            already_archived: false,
        })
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
            return Err(RoomManageError::Refused(
                "Main cannot be archived.".to_owned(),
            ));
        }
        self.guard_non_owner_room(&room).await?;
        if room.is_archived() {
            let project_name = self.project_name_of(room.project).await?;
            let target = self.saved_target(room.id).await?;
            return Ok(ManagedRoom {
                room,
                project_name,
                target,
                already_archived: true,
            });
        }
        let now = self.clock.now();
        let archived = self.rooms.set_archived(room.id, Some(now)).await?;
        self.emit_event(&archived, RoomsChangeKind::Archived, now);
        let project_name = self.project_name_of(archived.project).await?;
        let target = self.saved_target(archived.id).await?;
        Ok(ManagedRoom {
            room: archived,
            project_name,
            target,
            already_archived: false,
        })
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
        let deleted = self.rooms.delete_channel(id).await?;
        let now = self.clock.now();
        self.emit_event(&deleted.room, RoomsChangeKind::Deleted, now);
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
            return Err(RoomManageError::Refused(
                "Task threads cannot be modified with room management tools.".to_owned(),
            ));
        }
        if let Some(family) = &self.family
            && family.person_of(room.id).await?.is_some()
        {
            return Err(RoomManageError::Refused(
                "Family rooms cannot be modified with room management tools.".to_owned(),
            ));
        }
        if let Some(agents) = &self.agents
            && agents
                .list()
                .await?
                .iter()
                .any(|agent| !agent.id.is_main() && agent.dm_room_id == Some(room.id))
        {
            return Err(RoomManageError::Refused(
                "Configured agent rooms cannot be modified with room management tools; manage them \
                 via agents instead."
                    .to_owned(),
            ));
        }
        Ok(())
    }

    async fn guard_update(&self, room: &Room, input: &RoomUpdate) -> Result<(), RoomManageError> {
        if room.is_main() {
            if input.archived == Some(true) {
                return Err(RoomManageError::Refused(
                    "Main cannot be archived.".to_owned(),
                ));
            }
            if input.name.is_some() {
                return Err(RoomManageError::Refused(
                    "Main cannot be renamed.".to_owned(),
                ));
            }
            if !matches!(input.project, ProjectUpdate::Keep) {
                return Err(RoomManageError::Refused(
                    "Main cannot be linked to a project.".to_owned(),
                ));
            }
            if !matches!(input.target, RoomTargetPatch::Keep) {
                return Err(RoomManageError::Refused(
                    "Main cannot be pinned to a hut.".to_owned(),
                ));
            }
            if input.archived == Some(false) {
                return Err(RoomManageError::Refused(
                    "Main cannot be modified with room_update.".to_owned(),
                ));
            }
        }
        self.guard_non_owner_room(room).await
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

    fn emit_event(&self, room: &Room, kind: RoomsChangeKind, at: Timestamp) {
        self.live_events.send(RoomsEvent {
            room: room_to_api(room.id),
            kind,
            name: room.name.clone(),
            project: room.project.map(project_to_api),
            archived: room.is_archived(),
            at: timestamp_to_api(at),
        });
    }
}

fn validate_name(raw: &str) -> Result<String, RoomManageError> {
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
