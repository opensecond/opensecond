//! Kernel adapter bridging `opensecond-plugin-memory`'s [`FactService`] to `EventStore`.

use std::path::PathBuf;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::Clock;
use opensecond_core::event::NewEvent;
use opensecond_db::EventStore;
use opensecond_plugin_memory::MemoryPlugin;
pub use opensecond_plugin_memory::facts::{
    FORGOTTEN, FactWriteDisposition, ProjectChange, SetFact, SetPerson, SpaceChange, fact_to_api,
};
pub use opensecond_plugin_memory::{
    FOLDER, FactError, FactEventSink, FactService, FactWriteOutcome, MemoryStorageError,
    write_whole,
};

/// Builds a [`FactService`] delivering fact change events through `events`.
#[must_use]
pub fn build_fact_service(
    root: PathBuf,
    clock: Arc<dyn Clock>,
    events: EventStore,
    memory: Option<&MemoryPlugin>,
) -> FactService {
    let service = FactService::new(root, clock, Arc::new(KernelFactEventSink(events)));
    match memory {
        Some(plugin) => plugin.attach_facts(service),
        None => service,
    }
}

/// Kernel event sink forwarding fact events into `EventStore`.
#[derive(Clone, Debug)]
pub struct KernelFactEventSink(pub EventStore);

impl FactEventSink for KernelFactEventSink {
    fn record_event(
        &self,
        event: NewEvent,
        now: Timestamp,
    ) -> BoxFuture<'_, Result<(), MemoryStorageError>> {
        Box::pin(async move {
            self.0
                .add(event, now)
                .await
                .map(drop)
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }
}
