//! Structured interactive cards ([`MessageBlock`]) attached to assistant chat messages.
//!
//! Persisted in `message_blocks`, hydrated in `GET /api/state`, `GET /api/history`, and `LiveHub`
//! `chat_message` frames. Unknown stored `kind` values degrade gracefully to
//! [`MessageBlock::Unknown`].

use std::collections::BTreeSet;

use opensecond_api as api;
use opensecond_api::chat::{ChatMessage, DecisionCardBlock, DecisionCardState, MessageBlock};
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::task::{AskId, Status, TaskId};
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{
    AgentStore, DbError, MessageBlockStore, NewMessageBlock, RoomStore, TaskStore,
};

use crate::convert::{
    message_from_api, message_to_api, room_to_api, task_to_api, timestamp_to_api,
};

/// Masks user-visible text inside a structured [`api::choices::Choice`] card.
#[must_use]
pub(crate) fn mask_choice(choice: &api::choices::Choice) -> api::choices::Choice {
    api::choices::Choice {
        label: mask_secrets(&choice.label, &[], None),
        title: choice.title.as_deref().map(|s| mask_secrets(s, &[], None)),
        summary: choice
            .summary
            .as_deref()
            .map(|s| mask_secrets(s, &[], None)),
        badge: choice.badge.as_deref().map(|s| mask_secrets(s, &[], None)),
        then: choice.then.as_deref().map(|s| mask_secrets(s, &[], None)),
        more: choice.more.as_deref().map(|s| mask_secrets(s, &[], None)),
        fields: choice.fields.as_ref().map(|fields| {
            fields
                .iter()
                .map(|field| api::choices::ChoiceField {
                    key: mask_secrets(&field.key, &[], None),
                    value: mask_secrets(&field.value, &[], None),
                })
                .collect()
        }),
        why: choice.why.as_deref().map(|s| mask_secrets(s, &[], None)),
        media: choice.media.clone(),
    }
}

/// Builds a masked, ask-linked [`DecisionCardBlock`] directly from the authoritative ask record.
#[must_use]
pub(crate) fn decision_block_from_ask(
    task_id: TaskId,
    room_id: RoomId,
    ask_id: AskId,
    action: &str,
    decision: &api::tasks::Decision,
) -> DecisionCardBlock {
    DecisionCardBlock {
        ask_id: Some(message_to_api(MessageId::new(ask_id.get()))),
        task_id: Some(task_to_api(task_id)),
        thread_id: Some(room_to_api(room_id)),
        session_id: None,
        action: Some(mask_secrets(action, &[], None)),
        question: mask_secrets(&decision.question, &[], None),
        options: decision
            .options
            .iter()
            .map(|o| mask_secrets(o, &[], None))
            .collect(),
        choices: decision
            .choices
            .as_ref()
            .map(|items| items.iter().map(mask_choice).collect()),
        notes: decision
            .notes
            .as_ref()
            .map(|items| items.iter().map(|n| mask_secrets(n, &[], None)).collect()),
        context: decision
            .context
            .as_deref()
            .map(|c| mask_secrets(c, &[], None)),
        brief: decision.brief.as_ref().map(|items| {
            items
                .iter()
                .map(|item| mask_secrets(item, &[], None))
                .collect()
        }),
        recommend: decision.recommend,
        draft: decision
            .draft
            .as_deref()
            .map(|d| mask_secrets(d, &[], None)),
        chat: decision.chat.clone(),
        kind: decision.kind.clone(),
        multi_select: false,
        urgency: decision.urgency.clone(),
        asked: decision.asked.clone(),
        checked: decision.checked.clone(),
        state: Some(DecisionCardState::Open),
        answered_choice: None,
        answered_at: None,
    }
}

/// Persists `blocks` for `message` in display order. Does nothing when `blocks` is empty.
///
/// # Errors
///
/// [`DbError`] when persisting blocks fails.
pub async fn keep(
    store: &MessageBlockStore,
    message: MessageId,
    blocks: &[MessageBlock],
    now: jiff::Timestamp,
) -> Result<(), DbError> {
    if blocks.is_empty() {
        return Ok(());
    }
    let mut entries = Vec::with_capacity(blocks.len());
    for block in blocks {
        let Ok(payload_json) = block.payload_json() else {
            tracing::warn!(
                kind = block.kind(),
                "message block payload could not be serialized"
            );
            continue;
        };
        entries.push(NewMessageBlock {
            kind: block.kind().to_owned(),
            payload_json,
        });
    }
    if entries.is_empty() {
        return Ok(());
    }
    store.set(message, &entries, now).await
}

/// Hydrates each chat line's [`ChatMessage::blocks`] from `store`.
///
/// # Errors
///
/// [`DbError`] when reading blocks fails.
pub async fn fill(store: &MessageBlockStore, lines: &mut [ChatMessage]) -> Result<(), DbError> {
    let ids: Vec<MessageId> = lines.iter().map(|line| message_from_api(line.id)).collect();
    let kept = store.of_messages(&ids).await?;
    apply(kept, lines);
    Ok(())
}

/// Applies pre-fetched message blocks onto `lines`.
pub(crate) fn apply(
    mut kept: std::collections::BTreeMap<MessageId, Vec<opensecond_db::StoredMessageBlock>>,
    lines: &mut [ChatMessage],
) {
    if kept.is_empty() {
        return;
    }
    for line in lines {
        if let Some(stored_blocks) = kept.remove(&message_from_api(line.id)) {
            let mut decoded = Vec::with_capacity(stored_blocks.len());
            for stored in stored_blocks {
                match MessageBlock::from_stored(&stored.kind, &stored.payload_json) {
                    Ok(block) => decoded.push(block),
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            id = %line.id,
                            kind = %stored.kind,
                            "a message block's JSON could not be parsed"
                        );
                    }
                }
            }
            line.blocks = decoded;
        }
    }
}

fn apply_open_ask_to_card(
    card: &mut DecisionCardBlock,
    row: &opensecond_db::AskHydrationRow,
    decision: &api::tasks::Decision,
) {
    if let Some(action) = row.action.as_deref() {
        card.action = Some(mask_secrets(action, &[], None));
    }
    card.question = mask_secrets(&decision.question, &[], None);
    card.options = decision
        .options
        .iter()
        .map(|o| mask_secrets(o, &[], None))
        .collect();
    card.choices = decision
        .choices
        .as_ref()
        .map(|items| items.iter().map(mask_choice).collect());
    card.notes = decision
        .notes
        .as_ref()
        .map(|items| items.iter().map(|n| mask_secrets(n, &[], None)).collect());
    card.context = decision
        .context
        .as_deref()
        .map(|c| mask_secrets(c, &[], None));
    card.brief = decision.brief.as_ref().map(|items| {
        items
            .iter()
            .map(|item| mask_secrets(item, &[], None))
            .collect()
    });
    card.recommend = decision.recommend;
    card.draft = decision
        .draft
        .as_deref()
        .map(|d| mask_secrets(d, &[], None));
    card.chat.clone_from(&decision.chat);
    card.kind.clone_from(&decision.kind);
    card.urgency.clone_from(&decision.urgency);
    card.asked.clone_from(&decision.asked);
    card.checked.clone_from(&decision.checked);
    card.state = Some(DecisionCardState::Open);
    card.answered_choice = None;
    card.answered_at = None;
}

/// Hydrates ask-linked [`DecisionCardBlock`] entries live from the authoritative task ask record.
///
/// Pure coding-runner question cards (`session_id.is_some()`) are left untouched so their
/// session-scoped choices are never overwritten by `thread_work` ask state. Makes zero database
/// queries when no task-linked decision blocks are present.
///
/// # Errors
///
/// [`DbError`] when reading task ask state or answer rows fails.
pub async fn hydrate_decisions(
    tasks: &TaskStore,
    lines: &mut [ChatMessage],
) -> Result<(), DbError> {
    let mut task_ids = BTreeSet::new();
    for line in lines.iter() {
        for block in &line.blocks {
            if let MessageBlock::Decision(card) = block
                && let Some(tid) = card.task_id
                && card.session_id.is_none()
            {
                task_ids.insert(TaskId::new(tid.get()));
            }
        }
    }
    if task_ids.is_empty() {
        return Ok(());
    }
    let unique_tasks: Vec<TaskId> = task_ids.into_iter().collect();
    let rows = tasks.ask_hydration_rows(&unique_tasks).await?;

    let mut closed_ask_ids = BTreeSet::new();
    for line in lines.iter() {
        for block in &line.blocks {
            if let MessageBlock::Decision(card) = block
                && let Some(tid) = card.task_id
                && card.session_id.is_none()
            {
                let effective_ask_id = card.ask_id.unwrap_or(line.id);
                let ask_id = AskId::new(effective_ask_id.get());
                let is_open = rows.get(&TaskId::new(tid.get())).is_some_and(|row| {
                    row.status == Status::Waiting
                        && row.last_ask == Some(ask_id)
                        && row.decision.is_some()
                });
                if !is_open {
                    closed_ask_ids.insert(ask_id);
                }
            }
        }
    }
    let closed_list: Vec<AskId> = closed_ask_ids.into_iter().collect();
    let answers = tasks.answers_for_asks(&closed_list).await?;

    for line in lines.iter_mut() {
        let line_id = line.id;
        for block in &mut line.blocks {
            if let MessageBlock::Decision(card) = block
                && let Some(tid) = card.task_id
                && card.session_id.is_none()
            {
                let effective_ask_id = card.ask_id.unwrap_or(line_id);
                let ask_id = AskId::new(effective_ask_id.get());
                card.ask_id = Some(effective_ask_id);
                let Some(row) = rows.get(&TaskId::new(tid.get())) else {
                    continue;
                };
                if row.status == Status::Waiting
                    && row.last_ask == Some(ask_id)
                    && let Some(decision) = row
                        .decision
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<api::tasks::Decision>(raw).ok())
                {
                    apply_open_ask_to_card(card, row, &decision);
                } else if let Some(answer) = answers.get(&ask_id) {
                    let trimmed = answer.text.trim();
                    let choice = trimmed.strip_prefix("Chose: ").map_or(trimmed, str::trim);
                    card.state = Some(DecisionCardState::Answered);
                    card.answered_choice = Some(mask_secrets(choice, &[], None));
                    card.answered_at = Some(timestamp_to_api(answer.at));
                } else {
                    card.state = Some(DecisionCardState::Resolved);
                    card.answered_choice = None;
                    card.answered_at = Some(timestamp_to_api(row.updated));
                }
            }
        }
    }
    Ok(())
}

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

#[derive(serde::Deserialize)]
struct StoredProposalBody {
    kind: String,
    title: String,
    summary: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    eta: Option<String>,
    state: String,
    #[serde(default)]
    task: Option<i64>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    room: Option<i64>,
}

/// Applies pre-fetched message proposals onto `lines`.
pub(crate) fn apply_proposals(
    mut kept: std::collections::BTreeMap<MessageId, Vec<opensecond_db::StoredProposal>>,
    lines: &mut [ChatMessage],
) {
    if kept.is_empty() {
        return;
    }
    for line in lines {
        if let Some(found) = kept.remove(&message_from_api(line.id)) {
            line.proposals = found
                .iter()
                .filter_map(|stored| {
                    let body: StoredProposalBody = match serde_json::from_str(&stored.body) {
                        Ok(body) => body,
                        Err(error) => {
                            tracing::warn!(%error, id = stored.id, "a proposal could not be read");
                            return None;
                        }
                    };
                    Some(api::proposals::TaskProposal {
                        id: api::ids::ProposalId::new(stored.id),
                        kind: api::proposals::ProposalKind::from(body.kind.as_str()),
                        title: body.title,
                        summary: body.summary,
                        scope: body.scope,
                        eta: body.eta,
                        state: api::proposals::ProposalState::from(body.state.as_str()),
                        task_id: body.task.map(api::ids::TaskId::new),
                        task_key: body.key,
                        thread_room: body.room.map(api::ids::RoomId::new),
                    })
                })
                .collect();
        }
    }
}
