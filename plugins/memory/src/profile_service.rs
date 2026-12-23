//! Prompt profile synthesis service (`opensecond_core::memory::profile`), owned by
//! `opensecond-plugin-memory`.

use std::sync::Arc;

use jiff::tz::TimeZone;
use opensecond_core::task::ProjectId;
use opensecond_core::{Clock, SpaceId};

use crate::fact_service::{FactError, FactService};
use crate::host::ProjectNameLookup;
use crate::profile::{build_profile, build_prompt_profile_in_space};

/// Synthesizes `_profile.md` and prompt profile slices from [`FactService`].
#[derive(Clone, Debug)]
pub struct ProfileService {
    facts: FactService,
    projects: Arc<dyn ProjectNameLookup>,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
}

impl ProfileService {
    /// Creates a [`ProfileService`] over `facts`, `projects`, `clock`, and `zone`.
    #[must_use]
    pub fn new(
        facts: FactService,
        projects: Arc<dyn ProjectNameLookup>,
        clock: Arc<dyn Clock>,
        zone: TimeZone,
    ) -> Self {
        Self {
            facts,
            projects,
            clock,
            zone,
        }
    }

    fn today(&self) -> String {
        self.clock
            .now()
            .to_zoned_datetime(self.zone.clone())
            .date()
            .to_string()
    }

    /// Rebuilds the owner profile and updates `_profile.md` when changed.
    ///
    /// # Errors
    ///
    /// [`FactError`].
    pub async fn profile(&self) -> Result<String, FactError> {
        let facts = self.facts.facts(None).await?;
        let rendered = build_profile(&facts, &self.today());
        self.facts.write_profile(rendered.file_markdown).await?;
        Ok(rendered.body)
    }

    /// Prompt profile text for a room in `project`.
    ///
    /// # Errors
    ///
    /// When reading facts or looking up `project` fails.
    pub async fn for_prompt(
        &self,
        project: Option<ProjectId>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        self.for_prompt_in_space(project, None).await
    }

    /// Prompt profile text filtered to `space` (plus globally shared facts).
    ///
    /// # Errors
    ///
    /// When reading facts or looking up `project` fails.
    pub async fn for_prompt_in_space(
        &self,
        project: Option<ProjectId>,
        space: Option<SpaceId>,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let facts = self.facts.facts(None).await?;
        let project_name = match project {
            Some(project_id) => self.projects.project_name(project_id).await?,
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
