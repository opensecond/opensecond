//! A page of a room's chat (`GET /api/history`): older messages for "Show earlier", or what
//! came after a message the app already holds. The messages read as they do in the state's
//! `chat`, files and quotes included.

use std::sync::{Arc, OnceLock};

use opensecond_api::chat::ChatPage;
use opensecond_core::message::HistoryQuery;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    AgentStore, DbError, MessageBlockStore, MessageProposalStore, MessageRefStore,
    MessageTraceStore, RoomStore, SnapshotStore, SuggestedReplyStore, TaskStore,
};

use crate::services::chat::chat_lines;
use crate::services::live::LiveHub;
use crate::services::task_threads::TaskThreadService;
use crate::services::tasks::TaskService;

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
    tasks: Option<TaskStore>,
    rooms: Option<RoomStore>,
    agents: Option<AgentStore>,
    task_service: Option<TaskService>,
    live: Option<LiveHub>,
    decorators: Option<crate::plugins::PluginStateRegistry>,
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
            tasks: None,
            rooms: None,
            agents: None,
            task_service: None,
            live: None,
            decorators: None,
            task_threads: Arc::default(),
        }
    }

    /// Attaches the unified [`crate::plugins::PluginStateRegistry`] so message block decorators
    /// run generically on paginated chat messages.
    #[must_use]
    pub fn with_decorators(mut self, decorators: crate::plugins::PluginStateRegistry) -> Self {
        self.decorators = Some(decorators);
        self
    }

    /// Binds [`TaskService`] so issue blocks hydrate live running state on history pages.
    #[must_use]
    pub fn with_task_service(mut self, task_service: TaskService) -> Self {
        self.task_service = Some(task_service);
        self
    }

    /// Binds [`LiveHub`] so issue blocks reflect active in-memory thread turns on history pages.
    #[must_use]
    pub fn with_live(mut self, live: LiveHub) -> Self {
        self.live = Some(live);
        self
    }

    /// Binds [`RoomStore`] so issue blocks hydrate live thread room links on history pages.
    #[must_use]
    pub fn with_rooms(mut self, rooms: RoomStore) -> Self {
        self.rooms = Some(rooms);
        self
    }

    /// Binds [`AgentStore`] so issue blocks hydrate assignee display names on history pages.
    #[must_use]
    pub fn with_agents(mut self, agents: AgentStore) -> Self {
        self.agents = Some(agents);
        self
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

    /// The same service, hydrating ask-linked `DecisionCardBlock` entries from `tasks`.
    #[must_use]
    pub fn with_tasks(mut self, tasks: TaskStore) -> Self {
        self.tasks = Some(tasks);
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
        let all_ids: Vec<opensecond_core::MessageId> = chat
            .iter()
            .map(|line| crate::convert::message_from_api(line.id))
            .collect();
        let non_mine_ids: Vec<opensecond_core::MessageId> = chat
            .iter()
            .filter(|line| !line.mine)
            .map(|line| crate::convert::message_from_api(line.id))
            .collect();
        let assistant_ids: Vec<opensecond_core::MessageId> = chat
            .iter()
            .filter(|line| !line.mine && !line.event)
            .map(|line| crate::convert::message_from_api(line.id))
            .collect();
        let (refs_map, traces_map, proposals_map, replies_map, blocks_map) = tokio::try_join!(
            async {
                match &self.refs {
                    Some(store) => store.of_messages(&all_ids).await,
                    None => Ok(std::collections::BTreeMap::new()),
                }
            },
            async {
                match &self.traces {
                    Some(store) => store.summaries_of(&assistant_ids).await,
                    None => Ok(std::collections::BTreeMap::new()),
                }
            },
            async {
                match &self.proposals {
                    Some(store) => store.of_messages(&non_mine_ids).await,
                    None => Ok(std::collections::BTreeMap::new()),
                }
            },
            async {
                match &self.suggested_replies {
                    Some(store) => store.of_messages(&assistant_ids).await,
                    None => Ok(std::collections::BTreeMap::new()),
                }
            },
            async {
                match &self.blocks {
                    Some(store) => store.of_messages(&all_ids).await,
                    None => Ok(std::collections::BTreeMap::new()),
                }
            },
        )?;
        crate::services::refs::apply(&refs_map, &mut chat);
        crate::services::traces::apply(&traces_map, &mut chat);
        crate::services::suggested_replies::apply(replies_map, &mut chat);
        crate::services::message_blocks::apply(blocks_map, &mut chat);
        if let Some(decorators) = &self.decorators
            && decorators.has_message_decorators()
        {
            decorators.decorate_messages(&mut chat).await;
        } else {
            crate::services::message_blocks::apply_proposals(proposals_map, &mut chat);
            if let Some(tasks) = &self.tasks {
                crate::services::message_blocks::hydrate_decisions(tasks, &mut chat).await?;
                if let (Some(rooms), Some(agents)) = (&self.rooms, &self.agents) {
                    crate::services::message_blocks::hydrate_issue_blocks(
                        tasks,
                        rooms,
                        agents,
                        self.task_service.as_ref(),
                        self.live.as_ref(),
                        &mut chat,
                    )
                    .await?;
                }
            }
        }
        if let Some(tt) = self.task_threads.get() {
            tt.fill_anchors(&mut chat, &[]).await?;
            tt.apply_queued_flags(room, &mut chat).await?;
        }
        Ok(ChatPage { chat })
    }
}
