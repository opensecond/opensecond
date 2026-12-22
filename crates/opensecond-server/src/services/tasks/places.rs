//! Where a task lives: its Space and, when it has one, its Channel. A task made in a Channel
//! takes that Channel's Space, a subtask its parent's, and any other the Personal Space; the
//! person can move one (and everything under it) to another Space or Channel.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_api as api;
use opensecond_core::task::area::{NodeState, TaskFilter};
use opensecond_core::task::board::week_start;
use opensecond_core::task::{Status, Task, TaskChange, TaskId, Who};
use opensecond_core::{RoomId, SpaceId};

use super::{TaskError, TaskService};

/// A task's line mark, by its own state.
const fn mark(state: NodeState) -> &'static str {
    match state {
        NodeState::Done => "✓",
        NodeState::Working => "~",
        NodeState::NeedsYou => "!",
        NodeState::NotStarted => "○",
    }
}

/// A Space and a Channel given for a task, checked: both exist, and the Channel is in the
/// Space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    /// The Space given.
    pub(crate) space: Option<SpaceId>,
    /// The Channel given.
    pub(crate) channel: Option<RoomId>,
}

/// The tasks under each parent (none: the top), as an outline reads them.
type Kids<'a> = BTreeMap<Option<TaskId>, Vec<&'a Task>>;

/// Whether `t` or anything under it matches.
fn keep(t: &Task, kids: &Kids<'_>, matches: &dyn Fn(&Task) -> bool) -> bool {
    matches(t)
        || kids
            .get(&Some(t.id))
            .is_some_and(|under| under.iter().any(|k| keep(k, kids, matches)))
}

/// The lines of the tasks under `at`, `depth` levels in, and of theirs below them.
fn lines(
    out: &mut String,
    at: Option<TaskId>,
    depth: usize,
    kids: &Kids<'_>,
    matches: &dyn Fn(&Task) -> bool,
) {
    for t in kids.get(&at).into_iter().flatten() {
        if !keep(t, kids, matches) {
            continue;
        }
        out.push_str(&"  ".repeat(depth));
        out.push_str(mark(NodeState::own(t.status)));
        out.push(' ');
        out.push_str(&t.key());
        out.push(' ');
        out.push_str(&t.title);
        out.push('\n');
        lines(out, Some(t.id), depth + 1, kids, matches);
    }
}

/// A move of a task's Channel: left as it is, out of its Channel, or into one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ChannelMove {
    /// Left as it is.
    #[default]
    Keep,
    /// Out of its Channel.
    Clear,
    /// Into this Channel (its id).
    To(i64),
}

impl ChannelMove {
    /// The move a `Some(None)` / `Some(Some(id))` / `None` patch says.
    #[expect(clippy::option_option, reason = "a patch: left out, null, or a value")]
    pub(crate) fn of(patch: Option<Option<i64>>) -> Self {
        match patch {
            None => Self::Keep,
            Some(None) => Self::Clear,
            Some(Some(id)) => Self::To(id),
        }
    }

    const fn to(self) -> Option<i64> {
        match self {
            Self::To(id) => Some(id),
            Self::Keep | Self::Clear => None,
        }
    }
}

impl TaskService {
    /// The Space of the room `room`, when there is such a room.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub(crate) async fn space_of_room(&self, room: RoomId) -> Result<Option<SpaceId>, TaskError> {
        Ok(self.tasks.space_of_room(room).await?)
    }

    /// The Space `space` and the Channel `channel`, checked.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a Space or a Channel that isn't there, or a Channel in
    /// another Space; [`TaskError::Db`].
    pub(crate) async fn place(
        &self,
        space: Option<i64>,
        channel: Option<i64>,
    ) -> Result<Place, TaskError> {
        let space = match space {
            Some(id) => {
                let id = SpaceId::new(id);
                if id.get() <= 0 || self.spaces.get(id).await?.is_none() {
                    return Err(TaskError::refused(format!("no Space {id}")));
                }
                Some(id)
            }
            None => None,
        };
        let channel = match channel {
            Some(id) => {
                let id = RoomId::new(id);
                if id.get() <= 0 || self.rooms.get(id).await?.is_none() {
                    return Err(TaskError::refused(format!("no Channel {id}")));
                }
                if let (Some(space), Some(at)) = (space, self.tasks.space_of_room(id).await?)
                    && space != at
                {
                    return Err(TaskError::refused(format!(
                        "Channel {id} is in Space {at}, not Space {space}"
                    )));
                }
                Some(id)
            }
            None => None,
        };
        Ok(Place { space, channel })
    }

    /// Puts a move to `space` and `channel` into `change`,
    /// checked as [`Self::place`] checks them.
    ///
    /// # Errors
    ///
    /// As [`Self::place`].
    pub(crate) async fn place_change(
        &self,
        change: &mut TaskChange,
        space: Option<i64>,
        channel: ChannelMove,
    ) -> Result<(), TaskError> {
        let place = self.place(space, channel.to()).await?;
        if let Some(space) = place.space {
            change.space = Some(space);
        }
        match channel {
            ChannelMove::To(_) => change.room = Some(place.channel),
            ChannelMove::Clear => change.room = Some(None),
            ChannelMove::Keep => {}
        }
        Ok(())
    }

    /// The person's change of a task from `PATCH /api/tasks/{id}`: its title, its Space, its
    /// Channel; the task after, as the lists show it (none: no such task).
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a body with nothing to change, a title the rules refuse, or a
    /// Space or Channel that isn't there; [`TaskError::Db`].
    pub async fn patch_task(
        &self,
        id: TaskId,
        patch: &api::task_rename::RenameTask,
    ) -> Result<Option<api::tasks::Issue>, TaskError> {
        if self.tasks.get(id).await?.is_none() {
            return Ok(None);
        }
        let channel = match &patch.channel_id {
            api::task_actions::Edit::Keep => ChannelMove::Keep,
            api::task_actions::Edit::Clear => ChannelMove::Clear,
            api::task_actions::Edit::Set(room) => ChannelMove::To(room.get()),
        };
        if patch.title.is_none() && patch.space_id.is_none() && channel == ChannelMove::Keep {
            return Err(TaskError::refused(
                "say what changes: { title }, { spaceId } or { channelId }",
            ));
        }
        let mut change = TaskChange::default();
        self.place_change(&mut change, patch.space_id, channel)
            .await?;
        if let Some(title) = &patch.title
            && self.rename(id, title).await?.is_none()
        {
            return Ok(None);
        }
        if !change.is_empty() {
            self.update(id, change, Who::Person, None).await?;
        }
        self.issue(id).await
    }

    /// The tasks of a Space or a Channel as trees, one line per task (its mark, key and title),
    /// subtasks under their parents at any depth: open ones, this week's done ones and open
    /// parents' subtasks, cut by `filter`'s states and owner (a task stays when it matches or
    /// something under it does).
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a Space or Channel that isn't there; [`TaskError::Db`].
    pub async fn place_outline(
        &self,
        space: Option<i64>,
        channel: Option<i64>,
        filter: &TaskFilter,
    ) -> Result<String, TaskError> {
        let place = self.place(space, channel).await?;
        let now = self.now();
        let listed: Vec<Task> = self
            .tasks
            .listed(week_start(now, &self.zone), now)
            .await?
            .into_iter()
            .filter(|t| t.status != Status::Canceled)
            .filter(|t| {
                place
                    .space
                    .is_none_or(|s| t.space.unwrap_or(SpaceId::PERSONAL) == s)
            })
            .filter(|t| place.channel.is_none_or(|c| t.room == Some(c)))
            .collect();
        let ids: BTreeSet<TaskId> = listed.iter().map(|t| t.id).collect();
        let mut kids: Kids<'_> = BTreeMap::new();
        for t in &listed {
            let parent = t.parent.filter(|p| ids.contains(p));
            kids.entry(parent).or_default().push(t);
        }
        let matches = |t: &Task| {
            (filter.states.is_empty() || filter.states.contains(&NodeState::own(t.status)))
                && filter.owner.is_none_or(|owner| t.owner == owner)
        };
        let mut header = Vec::new();
        if let Some(space) = place.space
            && let Some(found) = self.spaces.get(space).await?
        {
            header.push(format!("Space {} ({space})", found.name));
        }
        if let Some(channel) = place.channel
            && let Some(found) = self.rooms.get(channel).await?
        {
            header.push(format!("Channel {} ({channel})", found.name));
        }
        let mut out = format!("{}\n", header.join(", "));
        let before = out.len();
        lines(&mut out, None, 0, &kids, &matches);
        if out.len() == before {
            out.push_str("No tasks.\n");
        }
        Ok(out)
    }

    /// Threads as trees, filtered by optional Space, Channel, states, and owner.
    /// Every line prints `thread-<room_id>` alongside the rolled-up state mark and title.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for an unknown Space or Channel; [`TaskError::Db`].
    pub async fn thread_outline(
        &self,
        space: Option<i64>,
        channel: Option<i64>,
        filter: &TaskFilter,
    ) -> Result<String, TaskError> {
        let place = self.place(space, channel).await?;
        let now = self.now();
        let listed: Vec<Task> = self
            .tasks
            .listed(week_start(now, &self.zone), now)
            .await?
            .into_iter()
            .filter(|t| t.status != Status::Canceled)
            .filter(|t| {
                place
                    .space
                    .is_none_or(|s| t.space.unwrap_or(SpaceId::PERSONAL) == s)
            })
            .filter(|t| place.channel.is_none_or(|c| t.room == Some(c)))
            .collect();
        let rooms = self.rooms.list().await?;
        let room_by_task: BTreeMap<TaskId, RoomId> = rooms
            .iter()
            .filter_map(|r| r.task.map(|t| (t, r.id)))
            .collect();
        let ids: BTreeSet<TaskId> = listed.iter().map(|t| t.id).collect();
        let mut kids: Kids<'_> = BTreeMap::new();
        for t in &listed {
            let parent = t.parent.filter(|p| ids.contains(p));
            kids.entry(parent).or_default().push(t);
        }
        let matches = |t: &Task| {
            (filter.states.is_empty() || filter.states.contains(&NodeState::own(t.status)))
                && filter.owner.is_none_or(|owner| t.owner == owner)
        };
        let mut out = String::new();
        let mut header = Vec::new();
        if let Some(space) = place.space
            && let Some(found) = self.spaces.get(space).await?
        {
            header.push(format!("Space {} ({space})", found.name));
        }
        if let Some(channel) = place.channel
            && let Some(found) = self.rooms.get(channel).await?
        {
            header.push(format!("Channel {} ({channel})", found.name));
        }
        if !header.is_empty() {
            out.push_str(&header.join(", "));
            out.push('\n');
        }
        let before = out.len();
        thread_lines(&mut out, None, 0, &kids, &room_by_task, &matches);
        if out.len() == before {
            out.push_str("No threads.\n");
        }
        Ok(out)
    }

    /// Threads as structured JSON trees (with `thread_id` pointing at each Thread's room id).
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for an unknown Space or Channel; [`TaskError::Db`].
    pub async fn thread_list_json(
        &self,
        space: Option<i64>,
        channel: Option<i64>,
        filter: &TaskFilter,
    ) -> Result<serde_json::Value, TaskError> {
        let place = self.place(space, channel).await?;
        let now = self.now();
        let listed: Vec<Task> = self
            .tasks
            .listed(week_start(now, &self.zone), now)
            .await?
            .into_iter()
            .filter(|t| t.status != Status::Canceled)
            .filter(|t| {
                place
                    .space
                    .is_none_or(|s| t.space.unwrap_or(SpaceId::PERSONAL) == s)
            })
            .filter(|t| place.channel.is_none_or(|c| t.room == Some(c)))
            .collect();
        let rooms = self.rooms.list().await?;
        let room_by_task: BTreeMap<TaskId, RoomId> = rooms
            .iter()
            .filter_map(|r| r.task.map(|t| (t, r.id)))
            .collect();
        let ids: BTreeSet<TaskId> = listed.iter().map(|t| t.id).collect();
        let mut kids: Kids<'_> = BTreeMap::new();
        for t in &listed {
            let parent = t.parent.filter(|p| ids.contains(p));
            kids.entry(parent).or_default().push(t);
        }
        let matches = |t: &Task| {
            (filter.states.is_empty() || filter.states.contains(&NodeState::own(t.status)))
                && filter.owner.is_none_or(|owner| t.owner == owner)
        };
        let nodes = thread_nodes(None, &kids, &room_by_task, &matches);
        Ok(serde_json::Value::Array(nodes))
    }
}

fn thread_lines(
    out: &mut String,
    at: Option<TaskId>,
    depth: usize,
    kids: &Kids<'_>,
    room_by_task: &BTreeMap<TaskId, RoomId>,
    matches: &dyn Fn(&Task) -> bool,
) {
    for t in kids.get(&at).into_iter().flatten() {
        if !keep(t, kids, matches) {
            continue;
        }
        out.push_str(&"  ".repeat(depth));
        out.push_str(mark(NodeState::own(t.status)));
        out.push(' ');
        if let Some(room_id) = room_by_task.get(&t.id) {
            out.push_str("thread-");
            out.push_str(&room_id.get().to_string());
            out.push(' ');
        } else {
            out.push_str(&t.key());
            out.push(' ');
        }
        out.push_str(&t.title);
        out.push('\n');
        thread_lines(out, Some(t.id), depth + 1, kids, room_by_task, matches);
    }
}

fn thread_nodes(
    at: Option<TaskId>,
    kids: &Kids<'_>,
    room_by_task: &BTreeMap<TaskId, RoomId>,
    matches: &dyn Fn(&Task) -> bool,
) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for t in kids.get(&at).into_iter().flatten() {
        if !keep(t, kids, matches) {
            continue;
        }
        let thread_id = room_by_task.get(&t.id).map(|id| id.get());
        let sub_threads = thread_nodes(Some(t.id), kids, room_by_task, matches);
        out.push(serde_json::json!({
            "threadId": thread_id,
            "handle": thread_id.map(|id| format!("thread-{id}")),
            "taskId": t.id.get(),
            "title": t.title,
            "status": t.status.as_str(),
            "owner": t.owner.as_str(),
            "parentChannelId": t.room.map(RoomId::get),
            "spaceId": t.space.map(SpaceId::get),
            "subThreads": sub_threads,
        }));
    }
    out
}
