//! A page of a room's chat (`GET /api/history`): older messages for "Show earlier", or what
//! came after a message the app already holds. The messages read as they do in the state's
//! `chat`, files and quotes included.

use std::sync::{Arc, OnceLock};

use opensecond_api::chat::ChatPage;
use opensecond_core::message::HistoryQuery;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    DbError, MessageBlockStore, MessageProposalStore, MessageRefStore, MessageTraceStore,
    SnapshotStore, SuggestedReplyStore,
};

use crate::services::chat::chat_lines;
use crate::services::task_threads::TaskThreadService;

/// Reads pages of a room's chat.
#[derive(Clone, Debug)]
pub struct HistoryService {
    snapshots: SnapshotStore,
    clock: Arc<dyn Clock>,
    refs: Option<MessageRefStore>,
    traces: Option<MessageTraceStore>,
    proposals: Option<MessageProposalStore>,
    suggested_replies: Option<SuggestedReplyStore>,
    blocks: Option<MessageBlockStore>,
    task_threads: Arc<OnceLock<TaskThreadService>>,
}

impl HistoryService {
    /// A service over the snapshots' store, telling the messages' ages with `clock`.
    #[must_use]
    pub fn new(snapshots: SnapshotStore, clock: Arc<dyn Clock>) -> Self {
        Self {
            snapshots,
            clock,
            refs: None,
            traces: None,
            proposals: None,
            suggested_replies: None,
            blocks: None,
            task_threads: Arc::default(),
        }
    }

    /// Binds [`TaskThreadService`] so paginated history lines populate anchor thread summaries.
    pub fn use_task_threads(&self, task_threads: TaskThreadService) {
        drop(self.task_threads.set(task_threads));
    }

    /// The same service, putting the answers' chips (kept in `refs`) on their lines.
    #[must_use]
    pub fn with_refs(mut self, refs: MessageRefStore) -> Self {
        self.refs = Some(refs);
        self
    }

    /// The same service, putting the tasks proposed with the answers on their lines.
    #[must_use]
    pub fn with_proposals(mut self, proposals: MessageProposalStore) -> Self {
        self.proposals = Some(proposals);
        self
    }

    /// The same service, putting the one-tap answers offered with the answers on their lines.
    #[must_use]
    pub fn with_suggested_replies(mut self, replies: SuggestedReplyStore) -> Self {
        self.suggested_replies = Some(replies);
        self
    }

    /// The same service, putting structured `MessageBlock` cards on their lines.
    #[must_use]
    pub fn with_blocks(mut self, blocks: MessageBlockStore) -> Self {
        self.blocks = Some(blocks);
        self
    }

    /// The same service, putting the answers' trace summaries on their lines.
    #[must_use]
    pub fn with_traces(mut self, traces: MessageTraceStore) -> Self {
        self.traces = Some(traces);
        self
    }

    /// The page of `room` (which must exist) that `query` asks for: at most 60 messages, the
    /// newest of the range, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`] when the store fails.
    pub async fn page(&self, room: RoomId, query: HistoryQuery) -> Result<ChatPage, DbError> {
        let page = self.snapshots.history(room, query).await?;
        let mut chat = chat_lines(
            &page.chat,
            &page.quoted,
            &page.quotes,
            &page.reply_quotes,
            &page.files,
            &page.pinned_ids,
            self.clock.now(),
        );
        if let Some(refs) = &self.refs {
            crate::services::refs::fill(refs, &mut chat).await?;
        }
        if let Some(traces) = &self.traces {
            crate::services::traces::fill(traces, &mut chat).await?;
        }
        if let Some(proposals) = &self.proposals {
            crate::services::proposals::fill(proposals, &mut chat).await?;
        }
        if let Some(replies) = &self.suggested_replies {
            crate::services::suggested_replies::fill(replies, &mut chat).await?;
        }
        if let Some(blocks) = &self.blocks {
            crate::services::message_blocks::fill(blocks, &mut chat).await?;
        }
        if let Some(tt) = self.task_threads.get() {
            tt.fill_anchors(&mut chat, &[]).await?;
        }
        Ok(ChatPage { chat })
    }
}
