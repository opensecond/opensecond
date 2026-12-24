//! Tasks the assistant proposes with its answers: `propose_task` queues one on the room's
//! running turn, it is kept with the answer that turn posts, and it rides on that answer's chat
//! line wherever the chat is shown (the state's `chat`, `GET /api/history`, the live stream).
//!
//! Nothing is made when the assistant proposes. When the person taps Start, the answer is
//! branched into a task thread (the assistant's own task, worked in the background), and the
//! proposal points at it from then on. Not now sets it aside. Neither puts anything under
//! Needs you or among the person's own tasks.

use std::sync::Arc;

use opensecond_api::chat::ChatMessage;
use opensecond_api::ids::ProposalId;
use opensecond_api::proposals::{ProposalKind, ProposalState, TaskProposal};
use opensecond_api::task_thread::BranchTaskRequest;
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{DbError, MessageProposalStore, MessageStore, StoredProposal};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::convert::message_from_api;
use crate::services::task_threads::{TaskThreadError, TaskThreadService};

/// A task the assistant proposed during a turn, before its answer is posted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProposalDraft {
    /// A task or a routine.
    pub kind: ProposalKind,
    /// A few words.
    pub title: String,
    /// What it would do.
    pub summary: String,
    /// What it covers, on one line.
    pub scope: Option<String>,
    /// About how long it would take.
    pub eta: Option<String>,
    /// More for the thread that works it, beyond the summary.
    pub brief: Option<String>,
}

/// A proposal as it is kept: the draft and where it is now.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Kept {
    kind: String,
    title: String,
    summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    eta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    brief: Option<String>,
    state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    room: Option<i64>,
}

impl Kept {
    fn of(draft: &ProposalDraft) -> Self {
        Self {
            kind: draft.kind.as_str().to_owned(),
            title: draft.title.clone(),
            summary: draft.summary.clone(),
            scope: draft.scope.clone(),
            eta: draft.eta.clone(),
            brief: draft.brief.clone(),
            state: ProposalState::Proposed.as_str().to_owned(),
            task: None,
            key: None,
            room: None,
        }
    }

    fn read(stored: &StoredProposal) -> Option<Self> {
        match serde_json::from_str(&stored.body) {
            Ok(kept) => Some(kept),
            Err(error) => {
                tracing::warn!(%error, id = stored.id, "a proposal could not be read");
                None
            }
        }
    }

    fn state(&self) -> ProposalState {
        ProposalState::from(self.state.as_str())
    }

    fn to_api(&self, id: i64) -> TaskProposal {
        TaskProposal {
            id: ProposalId::new(id),
            kind: ProposalKind::from(self.kind.as_str()),
            title: self.title.clone(),
            summary: self.summary.clone(),
            scope: self.scope.clone(),
            eta: self.eta.clone(),
            state: self.state(),
            task_id: self.task.map(opensecond_api::ids::TaskId::new),
            task_key: self.key.clone(),
            thread_room: self.room.map(opensecond_api::ids::RoomId::new),
        }
    }

    /// The brief the started thread works from, beyond the answer it branches from.
    fn thread_brief(&self) -> String {
        let mut brief = String::new();
        if ProposalKind::from(self.kind.as_str()) == ProposalKind::Routine {
            brief.push_str(
                "Set this up as a routine that runs on its own schedule, then confirm the \
                 schedule in this thread.\n\n",
            );
        }
        brief.push_str(&self.summary);
        if let Some(scope) = &self.scope {
            brief.push_str("\n\nScope: ");
            brief.push_str(scope);
        }
        if let Some(eta) = &self.eta {
            brief.push_str("\nExpected: ");
            brief.push_str(eta);
        }
        if let Some(more) = &self.brief {
            brief.push_str("\n\n");
            brief.push_str(more);
        }
        brief
    }

    fn json(&self) -> Result<String, TaskThreadError> {
        serde_json::to_string(self).map_err(|error| {
            tracing::warn!(%error, "a proposal could not be written");
            TaskThreadError::Refused("the proposal could not be saved".to_owned())
        })
    }
}

/// Keeps `drafts` as `message`'s proposals; them as the chat shows them.
///
/// # Errors
///
/// [`DbError`].
pub async fn keep(
    store: &MessageProposalStore,
    message: MessageId,
    drafts: &[ProposalDraft],
) -> Result<Vec<TaskProposal>, DbError> {
    let mut kept = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let proposal = Kept::of(draft);
        match serde_json::to_string(&proposal) {
            Ok(json) => {
                let id = store.add(message, json).await?;
                kept.push(proposal.to_api(id));
            }
            Err(error) => tracing::warn!(%error, "a proposal could not be written"),
        }
    }
    Ok(kept)
}

/// Puts each line's kept proposals back on it.
///
/// # Errors
///
/// [`DbError`].
pub async fn fill(store: &MessageProposalStore, lines: &mut [ChatMessage]) -> Result<(), DbError> {
    let ids: Vec<MessageId> = lines
        .iter()
        .filter(|line| !line.mine)
        .map(|line| message_from_api(line.id))
        .collect();
    let kept = store.of_messages(&ids).await?;
    apply(kept, lines);
    Ok(())
}

/// Applies pre-fetched message proposals onto `lines`.
pub(crate) fn apply(
    mut kept: std::collections::BTreeMap<MessageId, Vec<StoredProposal>>,
    lines: &mut [ChatMessage],
) {
    if kept.is_empty() {
        return;
    }
    for line in lines {
        if let Some(found) = kept.remove(&message_from_api(line.id)) {
            line.proposals = found
                .iter()
                .filter_map(|stored| Kept::read(stored).map(|k| k.to_api(stored.id)))
                .collect();
        }
    }
}

/// Starts and sets aside proposals, one change at a time, so a second tap never starts a
/// second task.
#[derive(Clone, Debug)]
pub struct ProposalService {
    store: MessageProposalStore,
    messages: MessageStore,
    settling: Arc<Mutex<()>>,
}

impl ProposalService {
    /// A service over the proposals and the messages they came with.
    #[must_use]
    pub fn new(store: MessageProposalStore, messages: MessageStore) -> Self {
        Self {
            store,
            messages,
            settling: Arc::default(),
        }
    }

    /// Proposal `id` of `room`, as kept.
    async fn find(
        &self,
        room: RoomId,
        id: ProposalId,
    ) -> Result<(StoredProposal, Kept), TaskThreadError> {
        let Some(stored) = self.store.get(id.get()).await? else {
            return Err(TaskThreadError::NotFound);
        };
        let Some(message) = self.messages.get(stored.message).await? else {
            return Err(TaskThreadError::NotFound);
        };
        if message.room != room {
            return Err(TaskThreadError::NotFound);
        }
        let kept = Kept::read(&stored)
            .ok_or_else(|| TaskThreadError::Refused("the proposal could not be read".to_owned()))?;
        Ok((stored, kept))
    }

    /// Starts proposal `id` of `room`: branches its answer into a task thread whose worker
    /// starts now, and points the proposal at it. One already started is answered as it is.
    ///
    /// # Errors
    ///
    /// [`TaskThreadError::NotFound`] when the room has no such proposal; what branching the
    /// answer refuses.
    pub async fn start(
        &self,
        room: RoomId,
        id: ProposalId,
        threads: &TaskThreadService,
    ) -> Result<TaskProposal, TaskThreadError> {
        let _settling = self.settling.lock().await;
        let (stored, mut kept) = self.find(room, id).await?;
        if kept.state() == ProposalState::Started {
            return Ok(kept.to_api(stored.id));
        }
        let branched = threads
            .branch_message(
                stored.message,
                BranchTaskRequest {
                    title: Some(kept.title.clone()),
                    brief: Some(kept.thread_brief()),
                    start: true,
                    ..BranchTaskRequest::default()
                },
            )
            .await?;
        ProposalState::Started.as_str().clone_into(&mut kept.state);
        kept.task = Some(branched.task.get());
        kept.key = Some(branched.key);
        kept.room = Some(branched.room.get());
        self.store.set(stored.id, kept.json()?).await?;
        Ok(kept.to_api(stored.id))
    }

    /// Sets proposal `id` of `room` aside. One already started stays started; one already set
    /// aside is answered as it is.
    ///
    /// # Errors
    ///
    /// [`TaskThreadError::NotFound`] when the room has no such proposal.
    pub async fn dismiss(
        &self,
        room: RoomId,
        id: ProposalId,
    ) -> Result<TaskProposal, TaskThreadError> {
        let _settling = self.settling.lock().await;
        let (stored, mut kept) = self.find(room, id).await?;
        if kept.state() == ProposalState::Proposed {
            ProposalState::Dismissed
                .as_str()
                .clone_into(&mut kept.state);
            self.store.set(stored.id, kept.json()?).await?;
        }
        Ok(kept.to_api(stored.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(kind: ProposalKind) -> ProposalDraft {
        ProposalDraft {
            kind,
            title: "Tidy the notes".to_owned(),
            summary: "Group the fixes.".to_owned(),
            scope: Some("docs only".to_owned()),
            eta: Some("about an hour".to_owned()),
            brief: Some("Keep the headings.".to_owned()),
        }
    }

    #[test]
    fn a_new_proposal_is_proposed_and_shows_no_task() {
        let api = Kept::of(&draft(ProposalKind::Task)).to_api(7);
        assert_eq!(api.id, ProposalId::new(7));
        assert_eq!(api.state, ProposalState::Proposed);
        assert_eq!(api.scope.as_deref(), Some("docs only"));
        assert_eq!(api.task_id, None);
        assert_eq!(api.thread_room, None);
    }

    #[test]
    fn the_thread_brief_carries_every_part_and_a_routine_says_so() {
        let task = Kept::of(&draft(ProposalKind::Task)).thread_brief();
        assert_eq!(
            task,
            "Group the fixes.\n\nScope: docs only\nExpected: about an hour\n\nKeep the headings."
        );
        let routine = Kept::of(&draft(ProposalKind::Routine)).thread_brief();
        assert!(routine.starts_with("Set this up as a routine"));
        assert!(routine.ends_with("Keep the headings."));
    }
}
