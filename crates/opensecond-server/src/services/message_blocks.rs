//! Structured interactive cards ([`MessageBlock`]) attached to assistant chat messages.
//!
//! Core persistence and decision-card hydration live in [`opensecond_server_chat::message_blocks`].
//! This wrapper adds [`hydrate_issue_blocks`], which depends on
//! [`TaskService`](crate::services::tasks::TaskService).

use std::collections::BTreeSet;

use opensecond_api as api;
use opensecond_api::chat::{ChatMessage, MessageBlock};
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::task::{Status, TaskId};
use opensecond_db::{AgentStore, DbError, RoomStore, TaskStore};
pub use opensecond_server_chat::message_blocks::*;

use crate::convert::room_to_api;

fn issue_assignee_fields(
    task: &opensecond_core::task::Task,
    agent_names: &std::collections::BTreeMap<String, String>,
) -> (Option<String>, Option<String>) {
    let assignee_agent_id = task
        .assignee_agent_id
        .as_ref()
        .map(|id| id.as_str().to_owned())
        .or_else(|| {
            (task.owner == opensecond_core::task::Owner::Assistant)
                .then(|| opensecond_core::agents::AgentId::MAIN.as_str().to_owned())
        });
    let agent_name = assignee_agent_id
        .as_deref()
        .and_then(|id| agent_names.get(id).cloned());
    (assignee_agent_id, agent_name)
}

async fn running_issue_ids(
    task_rows: &[opensecond_core::task::Task],
    thread_rooms: &std::collections::BTreeMap<TaskId, opensecond_core::room::Room>,
    task_service: Option<&crate::services::tasks::TaskService>,
    live_hub: Option<&crate::services::live::LiveHub>,
) -> Result<BTreeSet<TaskId>, DbError> {
    let mut running_ids = match task_service {
        Some(svc) => svc.live_running_task_ids(task_rows).await?,
        None => BTreeSet::new(),
    };
    if let Some(hub) = live_hub {
        for task in task_rows {
            if matches!(task.status, Status::Todo | Status::Working)
                && !task.finding
                && let Some(room) = thread_rooms.get(&task.id)
                && (hub.now(room.id).is_some_and(|l| l.agent_id.is_some())
                    || !hub.lanes(room.id).is_empty())
            {
                running_ids.insert(task.id);
            }
        }
    }
    Ok(running_ids)
}

/// Hydrates inline [`MessageBlock::IssueCard`] and [`MessageBlock::IssueList`] payloads from live
/// `TaskStore`, `RoomStore`, and `AgentStore` rows so `# issues` messages always reflect current
/// status, title, assignee, thread room, live running state, and open decision prompts.
///
/// Makes zero database queries when no issue blocks appear in `lines`.
///
/// # Errors
///
/// [`DbError`] when reading task, room, or agent rows fails.
pub async fn hydrate_issue_blocks(
    tasks: &TaskStore,
    rooms: &RoomStore,
    agents: &AgentStore,
    task_service: Option<&crate::services::tasks::TaskService>,
    live_hub: Option<&crate::services::live::LiveHub>,
    lines: &mut [ChatMessage],
) -> Result<(), DbError> {
    let mut task_ids = BTreeSet::new();
    for line in lines.iter() {
        for block in &line.blocks {
            match block {
                MessageBlock::IssueCard(card) => {
                    task_ids.insert(TaskId::new(card.task_id.get()));
                }
                MessageBlock::IssueList(list) => {
                    for item in &list.items {
                        task_ids.insert(TaskId::new(item.task_id.get()));
                    }
                }
                _ => {}
            }
        }
    }
    if task_ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<TaskId> = task_ids.into_iter().collect();
    let (task_rows, thread_rooms, agent_rows) =
        tokio::try_join!(tasks.many(&ids), rooms.of_tasks(&ids), agents.list(),)?;
    let running_ids = running_issue_ids(&task_rows, &thread_rooms, task_service, live_hub).await?;
    let by_id: std::collections::BTreeMap<TaskId, opensecond_core::task::Task> =
        task_rows.into_iter().map(|t| (t.id, t)).collect();
    let agent_names: std::collections::BTreeMap<String, String> = agent_rows
        .into_iter()
        .map(|a| (a.id.as_str().to_owned(), a.name))
        .collect();

    for line in lines.iter_mut() {
        for block in &mut line.blocks {
            match block {
                MessageBlock::IssueCard(card) => {
                    let tid = TaskId::new(card.task_id.get());
                    let Some(task) = by_id.get(&tid) else {
                        continue;
                    };
                    card.key = task.key();
                    card.title = mask_secrets(&task.title, &[], None);
                    card.status = api::tasks::TaskStatus::from(task.status.as_str());
                    let (assignee_id, agent_name) = issue_assignee_fields(task, &agent_names);
                    card.assignee_agent_id = assignee_id;
                    card.agent_name = agent_name;
                    card.thread_room = thread_rooms
                        .get(&tid)
                        .map(|r| room_to_api(r.id))
                        .or(card.thread_room);
                    card.channel_id = task.room.map(room_to_api).or(card.channel_id);
                    card.is_running = Some(running_ids.contains(&tid));
                    card.decision = (task.status == Status::Waiting)
                        .then(|| {
                            task.decision.as_deref().and_then(|raw| {
                                serde_json::from_str::<api::tasks::Decision>(raw).ok()
                            })
                        })
                        .flatten();
                }
                MessageBlock::IssueList(list) => {
                    for item in &mut list.items {
                        let tid = TaskId::new(item.task_id.get());
                        let Some(task) = by_id.get(&tid) else {
                            continue;
                        };
                        item.key = task.key();
                        item.title = mask_secrets(&task.title, &[], None);
                        item.status = api::tasks::TaskStatus::from(task.status.as_str());
                        let (assignee_id, agent_name) = issue_assignee_fields(task, &agent_names);
                        item.assignee_agent_id = assignee_id;
                        item.agent_name = agent_name;
                        item.thread_room = thread_rooms
                            .get(&tid)
                            .map(|r| room_to_api(r.id))
                            .or(item.thread_room);
                        item.channel_id = task.room.map(room_to_api).or(item.channel_id);
                        item.is_running = Some(running_ids.contains(&tid));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
