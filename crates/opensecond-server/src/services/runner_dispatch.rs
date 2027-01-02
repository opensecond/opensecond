//! Core runner-backed dispatcher tracking per-runner dispatch metadata and waking hooks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use opensecond_core::task::TaskId;
use opensecond_core::task::lifecycle::TaskFailureCause;
use opensecond_core::{Clock, MessageId};
use opensecond_db::{Database, DbError};

use crate::services::compute::ComputeService;
use crate::services::room_target::RoomTargetService;
use crate::services::runners::RunnerService;

/// Unified runner-backed dispatcher handle kept in Core for runner lifecycle coordination.
#[derive(Clone, Debug)]
pub struct RunnerTaskDispatcher {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    db: Database,
    _runners: RunnerService,
    _room_targets: RoomTargetService,
    clock: Arc<dyn Clock>,
    _max_working: Option<usize>,
    compute: OnceLock<ComputeService>,
    live: OnceLock<crate::services::live::LiveHub>,
    sync: OnceLock<crate::services::sync::SyncService>,
    last_failures: Mutex<HashMap<TaskId, TaskFailureCause>>,
    last_dispatched: Mutex<HashMap<TaskId, jiff::Timestamp>>,
}

impl RunnerTaskDispatcher {
    /// Creates a new unified dispatcher over `db`, `runners`, `room_targets`, and `clock`.
    #[must_use]
    pub fn new(
        db: Database,
        runners: RunnerService,
        room_targets: RoomTargetService,
        clock: Arc<dyn Clock>,
        max_working: Option<usize>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                db,
                _runners: runners,
                _room_targets: room_targets,
                clock,
                _max_working: max_working,
                compute: OnceLock::new(),
                live: OnceLock::new(),
                sync: OnceLock::new(),
                last_failures: Mutex::default(),
                last_dispatched: Mutex::default(),
            }),
        }
    }

    /// Binds [`ComputeService`] after construction.
    pub fn use_compute(&self, compute: ComputeService) {
        drop(self.inner.compute.set(compute));
    }

    /// Binds [`LiveHub`](crate::services::live::LiveHub) so clearing queued messages notifies
    /// active thread views immediately.
    pub fn use_live(&self, live: crate::services::live::LiveHub) {
        drop(self.inner.live.set(live));
    }

    /// Binds [`SyncService`](crate::services::sync::SyncService) so clearing queued messages
    /// publishes updated `chat_message` (`queued: false`) frames to home SSE v5 streams.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.inner.sync.set(sync));
    }

    /// Clears persisted `threadQueued:<room>` entries for `task`'s bounded room, if any.
    pub async fn clear_thread_queued(&self, task: TaskId, context: &str) {
        let Ok(Some(thread_room)) = self.inner.db.rooms().of_task(task).await else {
            return;
        };
        let key = crate::services::runners::mirror::queued_key(thread_room.id);
        let existing = self
            .inner
            .db
            .settings()
            .get(&key)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        if let Err(error) = self.inner.db.settings().remove(&key).await {
            tracing::debug!(%error, task = task.get(), context, "failed clearing threadQueued");
            return;
        }
        let cleared: Vec<MessageId> = existing
            .into_iter()
            .map(|e| MessageId::new(e.message_id))
            .collect();
        if cleared.is_empty() {
            return;
        }
        if let Some(live) = self.inner.live.get() {
            crate::services::runners::mirror::notify_queued_cleared(
                &self.inner.db,
                live,
                self.inner.sync.get(),
                self.inner.clock.as_ref(),
                thread_room.id,
                &cleared,
            )
            .await;
        }
    }

    /// Timestamp when `task` was last dispatched, if tracked in memory.
    #[must_use]
    pub fn dispatched_at(&self, task: TaskId) -> Option<jiff::Timestamp> {
        self.inner
            .last_dispatched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&task)
            .copied()
    }

    /// Most recent dispatch failure cause recorded for `task`, if any.
    #[must_use]
    pub fn failure_of(&self, task: TaskId) -> Option<TaskFailureCause> {
        self.inner
            .last_failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&task)
            .cloned()
    }

    /// Re-evaluates runner reconnect hooks for `machine`. Task scheduling is owned by plugins
    /// outside Core; Core returns `Ok(0)`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub fn wake_tasks_for_runner(
        &self,
        _machine: &str,
    ) -> impl Future<Output = Result<usize, DbError>> {
        std::future::ready(Ok(0))
    }
}
