//! Kernel adapter implementing [`ScheduleSource`] via `opensecond-plugin-routines`.

use futures_util::future::BoxFuture;
use opensecond_api::scheduled::ScheduledItem;
use opensecond_api::wake::Watch;
use opensecond_db::TaskStore;
use opensecond_plugin_routines::{
    AssistantSchedule as PluginAssistantSchedule, OpenTaskRef, ScheduleSourcesData,
    ScheduledCheckin,
};

use crate::services::routines::RoutineService;
use crate::services::scheduled::{ScheduleSource, tasks_in};
use crate::services::wake::WakeService;

/// Kernel schedule source exposing watches, check-ins, and routines to the Scheduled page.
#[derive(Clone, Debug)]
pub struct AssistantSchedule {
    inner: PluginAssistantSchedule<KernelScheduleData>,
}

impl AssistantSchedule {
    /// Builds a schedule source reading watches/check-ins from `wake`, tasks from `tasks`, and
    /// routines from `routines`.
    #[must_use]
    pub fn new(wake: WakeService, routines: RoutineService, tasks: TaskStore) -> Self {
        Self {
            inner: PluginAssistantSchedule::new(KernelScheduleData { wake, tasks }, routines),
        }
    }
}

#[derive(Clone, Debug)]
struct KernelScheduleData {
    wake: WakeService,
    tasks: TaskStore,
}

impl ScheduleSourcesData for KernelScheduleData {
    fn watches(&self) -> BoxFuture<'_, Vec<Watch>> {
        Box::pin(async move {
            match self.wake.watches().await {
                Ok(watches) => watches,
                Err(error) => {
                    tracing::warn!(%error, "the watches can't be read");
                    Vec::new()
                }
            }
        })
    }

    fn checkins(&self) -> BoxFuture<'_, Vec<ScheduledCheckin>> {
        Box::pin(async move {
            match self.wake.checkins().await {
                Ok(checkins) => checkins
                    .into_iter()
                    .map(|checkin| {
                        let task_ids = tasks_in(&checkin.why)
                            .into_iter()
                            .map(opensecond_api::ids::TaskId::get)
                            .collect();
                        ScheduledCheckin { checkin, task_ids }
                    })
                    .collect(),
                Err(error) => {
                    tracing::warn!(%error, "the check-ins can't be read");
                    Vec::new()
                }
            }
        })
    }

    fn open_tasks(&self) -> BoxFuture<'_, Vec<OpenTaskRef>> {
        Box::pin(async move {
            match self.tasks.open().await {
                Ok(open) => open
                    .into_iter()
                    .map(|t| OpenTaskRef {
                        id: t.id.get(),
                        runner: t.runner,
                    })
                    .collect(),
                Err(error) => {
                    tracing::warn!(%error, "the open tasks can't be read for the Scheduled page");
                    Vec::new()
                }
            }
        })
    }
}

impl ScheduleSource for AssistantSchedule {
    fn items(&self) -> BoxFuture<'_, Vec<ScheduledItem>> {
        Box::pin(self.inner.read())
    }
}
