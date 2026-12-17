//! The profile (`opensecond_core::memory::profile`): the few lines about the owner that every
//! session's prompt carries, and the slice of a project's facts its room's prompt carries too,
//! so the assistant knows the owner from its first word (ADR 0034). It is made from the facts
//! as a session starts, and kept in the context folder's `_profile.md` for the owner to read.

use std::sync::Arc;

use jiff::tz::TimeZone;
use opensecond_core::task::ProjectId;
use opensecond_core::{Clock, SpaceId};
use opensecond_db::ProjectStore;
use opensecond_plugin_memory::MemoryPlugin;
use opensecond_plugin_memory::profile::{build_profile, build_prompt_profile_in_space};

use super::facts::FactService;

/// Makes the profile via `opensecond-plugin-memory` synthesis helpers while preserving kernel
/// shims.
#[derive(Clone, Debug)]
pub struct ProfileService {
    facts: FactService,
    projects: ProjectStore,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
    memory: Option<MemoryPlugin>,
}

impl ProfileService {
    /// The profile of `facts`; a room's project is named from `projects`; the day is `clock`'s
    /// in `zone`.
    #[must_use]
    pub fn new(
        facts: FactService,
        projects: ProjectStore,
        clock: Arc<dyn Clock>,
        zone: TimeZone,
    ) -> Self {
        Self {
            facts,
            projects,
            clock,
            zone,
            memory: None,
        }
    }

    /// Attaches [`MemoryPlugin`] to the profile shim.
    #[must_use]
    pub fn with_memory(mut self, memory: MemoryPlugin) -> Self {
        self.memory = Some(memory);
        self
    }

    /// Today, as the facts' `valid` ranges are written (`2026-11-28`).
    fn today(&self) -> String {
        self.clock
            .now()
            .to_zoned_datetime(self.zone.clone())
            .date()
            .to_string()
    }

    /// The profile now, written to `_profile.md` too when it changed. Empty: no fact fits.
    ///
    /// # Errors
    ///
    /// When the facts can't be read or the file written.
    pub async fn profile(&self) -> Result<String, super::facts::FactError> {
        let facts = self.facts.facts(None).await?;
        let rendered = build_profile(&facts, &self.today());
        self.facts.write_profile(rendered.file_markdown).await?;
        Ok(rendered.body)
    }

    /// What a session's prompt says about the owner in a room of `project` (none: a room of
    /// no project): the profile, then the project's slice.
    ///
    /// # Errors
    ///
    /// When the facts can't be read, or the project's name.
    pub async fn for_prompt(
        &self,
        project: Option<ProjectId>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        self.for_prompt_in_space(project, None).await
    }

    /// What a session's prompt says about the owner in a room of `project` and `space`:
    /// filters facts to `space` (plus globally shared facts) and updates `_profile.md` when
    /// running for Personal/global scope.
    ///
    /// # Errors
    ///
    /// When the facts can't be read, or the project's name.
    pub async fn for_prompt_in_space(
        &self,
        project: Option<ProjectId>,
        space: Option<SpaceId>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let facts = self.facts.facts(None).await?;
        let project_name = match project {
            Some(project_id) => self.projects.get(project_id).await?.map(|p| p.name),
            None => None,
        };
        let rendered = build_prompt_profile_in_space(
            &facts,
            project_name.as_deref(),
            &self.today(),
            space.map(SpaceId::get),
        );
        if space.is_none() || space == Some(SpaceId::PERSONAL) {
            self.facts
                .write_profile(rendered.profile.file_markdown)
                .await?;
        }
        Ok(rendered.prompt_section)
    }
}
