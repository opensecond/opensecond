//! Kernel adapter bridging `opensecond-plugin-memory`'s [`ProfileService`] to `ProjectStore`.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::tz::TimeZone;
use opensecond_core::Clock;
use opensecond_core::task::ProjectId;
use opensecond_db::ProjectStore;
pub use opensecond_plugin_memory::{MemoryStorageError, ProfileService, ProjectNameLookup};

use crate::services::facts::FactService;

/// Builds a [`ProfileService`] resolving project names from `projects`.
#[must_use]
pub fn build_profile_service(
    facts: FactService,
    projects: ProjectStore,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
) -> ProfileService {
    ProfileService::new(
        facts,
        Arc::new(KernelProjectNameLookup(projects)),
        clock,
        zone,
    )
}

#[derive(Clone, Debug)]
struct KernelProjectNameLookup(ProjectStore);

impl ProjectNameLookup for KernelProjectNameLookup {
    fn project_name(
        &self,
        project: ProjectId,
    ) -> BoxFuture<'_, Result<Option<String>, MemoryStorageError>> {
        Box::pin(async move {
            self.0
                .get(project)
                .await
                .map(|opt| opt.map(|p| p.name))
                .map_err(|err| MemoryStorageError(err.to_string()))
        })
    }
}
