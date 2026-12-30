//! Kernel adapter implementing [`opensecond_plugin_tasks::TasksHostPort`] over Core stores.

use std::pin::Pin;
use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use opensecond_api::proposals::ProposalState;
use opensecond_core::message::HistoryQuery;
use opensecond_core::task::Status;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    MessageProposalStore, MessageStore, RoomStore, SpaceStore, TaskStore, WorkItemBoardQuery,
    WorkItemStore,
};
pub use opensecond_plugin_tasks::TasksPluginService;
use opensecond_plugin_tasks::{TasksHostPort, TasksSummary};
use serde::Deserialize;

use crate::services::plan::PlanService;

#[derive(Deserialize)]
struct ProposalStateOnly {
    state: String,
}

/// Host port backing `opensecond-plugin-tasks` with Core SQLite stores without exposing database
/// handles to the plugin crate.
#[derive(Clone, Debug)]
pub struct KernelTasksHost {
    tasks: TaskStore,
    plan: PlanService,
    work_items: WorkItemStore,
    spaces: SpaceStore,
    rooms: RoomStore,
    messages: MessageStore,
    proposals: MessageProposalStore,
    clock: Arc<dyn Clock>,
}

impl KernelTasksHost {
    /// Creates a [`KernelTasksHost`] over the Core task, goal, work-item, room, and proposal
    /// stores.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "wires explicit Core stores required by TasksHostPort without exposing Database"
    )]
    pub fn new(
        tasks: TaskStore,
        plan: PlanService,
        work_items: WorkItemStore,
        spaces: SpaceStore,
        rooms: RoomStore,
        messages: MessageStore,
        proposals: MessageProposalStore,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            tasks,
            plan,
            work_items,
            spaces,
            rooms,
            messages,
            proposals,
            clock,
        }
    }

    async fn count_issues(&self) -> Result<u64, String> {
        let spaces = self
            .spaces
            .list()
            .await
            .map_err(|err| format!("list spaces: {err}"))?;
        let mut total: u64 = 0;
        for space in spaces {
            let board = self
                .work_items
                .board(&WorkItemBoardQuery {
                    space_id: space.id,
                    include_backlog: true,
                    done_since: Timestamp::UNIX_EPOCH,
                    build_tracking_enabled: false,
                })
                .await
                .map_err(|err| format!("load work-item board for space {}: {err}", space.id))?;
            let count = u64::try_from(board.backlog.len())
                .unwrap_or(u64::MAX)
                .saturating_add(u64::try_from(board.todo.len()).unwrap_or(u64::MAX))
                .saturating_add(u64::try_from(board.working.len()).unwrap_or(u64::MAX))
                .saturating_add(u64::try_from(board.in_review.len()).unwrap_or(u64::MAX))
                .saturating_add(u64::try_from(board.done.len()).unwrap_or(u64::MAX))
                .saturating_add(u64::from(board.canceled_count))
                .saturating_add(u64::from(board.older_done_count));
            total = total.saturating_add(count);
        }
        Ok(total)
    }

    async fn count_open_proposals(&self) -> Result<u64, String> {
        let rooms = self
            .rooms
            .list()
            .await
            .map_err(|err| format!("list rooms: {err}"))?;
        let proposed = ProposalState::Proposed.as_str();
        let mut open: u64 = 0;
        for room in rooms {
            let messages = self
                .messages
                .page(room.id, HistoryQuery::default())
                .await
                .map_err(|err| format!("page room {} messages: {err}", room.id))?;
            if messages.is_empty() {
                continue;
            }
            let message_ids: Vec<_> = messages.into_iter().map(|m| m.id).collect();
            let by_message = self
                .proposals
                .of_messages(&message_ids)
                .await
                .map_err(|err| format!("load proposals for room {}: {err}", room.id))?;
            for items in by_message.into_values() {
                for item in items {
                    if let Ok(parsed) = serde_json::from_str::<ProposalStateOnly>(&item.body)
                        && parsed.state == proposed
                    {
                        open = open.saturating_add(1);
                    }
                }
            }
        }
        Ok(open)
    }
}

impl TasksHostPort for KernelTasksHost {
    fn summary(&self) -> Pin<Box<dyn Future<Output = Result<TasksSummary, String>> + Send + '_>> {
        Box::pin(async move {
            let open_tasks = self
                .tasks
                .open()
                .await
                .map_err(|err| format!("load open tasks: {err}"))?;
            let mut active_count: u64 = 0;
            let mut waiting_count: u64 = 0;
            for task in open_tasks {
                match task.status {
                    Status::Todo | Status::Working => {
                        active_count = active_count.saturating_add(1);
                    }
                    Status::Waiting => {
                        waiting_count = waiting_count.saturating_add(1);
                    }
                    Status::Done | Status::Canceled => {}
                }
            }

            let now = self.clock.now();
            let upper = now
                .checked_add(SignedDuration::from_hours(24))
                .unwrap_or(now);
            let done_count = self
                .tasks
                .count_done(Timestamp::UNIX_EPOCH, upper)
                .await
                .map_err(|err| format!("count done tasks: {err}"))?;

            let goals_count = u64::try_from(
                self.plan
                    .goals()
                    .await
                    .map_err(|err| format!("list goals: {err}"))?
                    .len(),
            )
            .unwrap_or(u64::MAX);

            let issues_count = self.count_issues().await?;
            let open_proposals_count = self.count_open_proposals().await?;

            Ok(TasksSummary {
                active_count,
                waiting_count,
                done_count,
                goals_count,
                issues_count,
                open_proposals_count,
            })
        })
    }

    fn on_room_deleted(
        &self,
        room_id: i64,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async move {
            self.tasks
                .clear_origin_room(RoomId::new(room_id))
                .await
                .map_err(|err| format!("clear origin room {room_id}: {err}"))
        })
    }

    fn on_space_deleted(
        &self,
        space_id: i64,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        Box::pin(async move {
            tracing::debug!(space_id, "tasks plugin notified of space deletion");
            Ok(())
        })
    }

    fn on_run_lifecycle(
        &self,
        run_id: &str,
        room_id: Option<i64>,
        state: &str,
        summary: Option<&str>,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        let run_id = run_id.to_owned();
        let state = state.to_owned();
        let summary = summary.map(ToOwned::to_owned);
        Box::pin(async move {
            tracing::debug!(
                %run_id,
                ?room_id,
                %state,
                summary = summary.as_deref(),
                "tasks plugin observed run lifecycle transition"
            );
            Ok(())
        })
    }

    fn active_thread_ids_from(
        &self,
        open_room_ids: &[i64],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<i64>, String>> + Send + '_>> {
        let pairs: Vec<(RoomId, i64)> = open_room_ids
            .iter()
            .copied()
            .map(|id| (RoomId::new(id), 0))
            .collect();
        Box::pin(async move {
            let active = self
                .tasks
                .filter_active_thread_ids(&pairs)
                .await
                .map_err(|err| format!("filter active thread ids: {err}"))?;
            Ok(active.into_iter().map(RoomId::get).collect())
        })
    }
}
