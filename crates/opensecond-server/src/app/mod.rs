//! The app: its state (the services, wired once) and the router with its middleware.

mod accessors;
mod build;
mod deps;
mod kernels;
mod plugin_accessors;
mod plugin_bridges;
mod plugin_bridges_agents;
mod plugin_bridges_w23;
mod plugins;
mod router;
mod wiring;

use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

pub use deps::{Dependencies, GuardDeps, PersonalDependencies};
pub(crate) use kernels::Inner;
pub use plugin_bridges::{build_fact_service, build_learning_service};
pub use plugin_bridges_w23::intake_router;
pub use router::router;

use crate::services::scheduled_messages::ScheduledMessagesService;

type ScheduledRegistry = Vec<(Weak<Inner>, ScheduledMessagesService)>;

static SCHEDULED_MESSAGES: LazyLock<Mutex<ScheduledRegistry>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

pub(super) fn register_scheduled_messages(inner: &Arc<Inner>, service: &ScheduledMessagesService) {
    let mut registry = SCHEDULED_MESSAGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    registry.retain(|(weak, _)| weak.strong_count() > 0);
    registry.push((Arc::downgrade(inner), service.clone()));
}

fn lookup_scheduled_messages(inner: &Arc<Inner>) -> ScheduledMessagesService {
    let target = Arc::downgrade(inner);
    let mut registry = SCHEDULED_MESSAGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    registry.retain(|(weak, _)| weak.strong_count() > 0);
    registry
        .iter()
        .find(|(weak, _)| weak.ptr_eq(&target))
        .map_or_else(ScheduledMessagesService::empty, |(_, service)| {
            service.clone()
        })
}

/// Everything a handler can reach: the services, wired once at start-up. Cheap to clone.
#[derive(Clone, Debug)]
pub struct AppState {
    pub(super) inner: Arc<Inner>,
    pub(super) scheduled_messages: ScheduledMessagesService,
}

impl AppState {
    pub(crate) fn from_inner(inner: Arc<Inner>) -> Self {
        let scheduled_messages = lookup_scheduled_messages(&inner);
        Self {
            inner,
            scheduled_messages,
        }
    }

    /// Scheduled send persistence, cancellation, and due-message delivery.
    #[must_use]
    pub fn scheduled_messages(&self) -> &ScheduledMessagesService {
        &self.scheduled_messages
    }
}
