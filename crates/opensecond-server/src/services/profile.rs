//! Kernel adapter bridging `opensecond-plugin-memory`'s [`ProfileService`] to Core services.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::tz::TimeZone;
use opensecond_core::Clock;
use opensecond_core::task::ProjectId;
pub use opensecond_plugin_memory::{MemoryStorageError, ProfileService, ProjectNameLookup};

use crate::services::facts::FactService;

/// Builds a [`ProfileService`] backed by `facts`, `clock`, and `zone`.
#[must_use]
pub fn build_profile_service(
    facts: FactService,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
) -> ProfileService {
    ProfileService::new(facts, Arc::new(EmptyProjectNameLookup), clock, zone)
}

#[derive(Clone, Copy, Debug, Default)]
struct EmptyProjectNameLookup;

impl ProjectNameLookup for EmptyProjectNameLookup {
    fn project_name(
        &self,
        _project: ProjectId,
    ) -> BoxFuture<'_, Result<Option<String>, MemoryStorageError>> {
        Box::pin(async { Ok(None) })
    }
}
