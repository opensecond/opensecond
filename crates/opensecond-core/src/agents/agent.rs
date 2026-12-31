//! An agent's own row: who it is, who it works for, its room, its project and its budget.

use std::fmt;

use super::error::{AgentError, text_field};
use super::id::AgentId;
use crate::compute::PrincipalKind;
use crate::space::SpaceKind;
use crate::task::ProjectId;
use crate::{RoomId, SpaceId};

/// Wire / storage string for [`PrincipalKind::InternalSpecialist`].
pub const PRINCIPAL_INTERNAL_SPECIALIST: &str = "internal_specialist";
/// Wire / storage string for [`PrincipalKind::ExternalPrincipal`].
pub const PRINCIPAL_EXTERNAL_PRINCIPAL: &str = "external_principal";

/// Canonical snake-case string for [`PrincipalKind`].
#[must_use]
pub const fn principal_kind_as_str(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::InternalSpecialist => PRINCIPAL_INTERNAL_SPECIALIST,
        PrincipalKind::ExternalPrincipal => PRINCIPAL_EXTERNAL_PRINCIPAL,
    }
}

/// Parses a snake-case [`PrincipalKind`] wire/storage value.
#[must_use]
pub fn parse_principal_kind(raw: &str) -> Option<PrincipalKind> {
    match raw {
        PRINCIPAL_INTERNAL_SPECIALIST => Some(PrincipalKind::InternalSpecialist),
        PRINCIPAL_EXTERNAL_PRINCIPAL => Some(PrincipalKind::ExternalPrincipal),
        _ => None,
    }
}

/// The longest name, in characters.
pub const NAME_MAX: usize = 80;
/// The longest short role label (e.g. "Architect", "Product Designer"), in characters.
pub const ROLE_MAX: usize = 80;
/// The longest principal, in characters.
pub const PRINCIPAL_MAX: usize = 120;
/// The longest persona, in characters.
pub const PERSONA_MAX: usize = 50_000;
/// The longest escalation note, in characters.
pub const ESCALATION_NOTE_MAX: usize = 500;
/// Default cap on simultaneously running bounded Threads assigned to one Agent.
pub const DEFAULT_MAX_CONCURRENT_THREADS: u8 = 4;
/// Minimum allowed value for `max_concurrent_threads`.
pub const MIN_CONCURRENT_THREADS: u8 = 1;
/// Maximum allowed value for `max_concurrent_threads`.
pub const MAX_CONCURRENT_THREADS_CAP: u8 = 32;

/// Calm UI placement mode for a configured agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisibilityMode {
    /// Direct reports appear on Home; nested agents stay in their lead's team drawer unless
    /// escalated.
    #[default]
    Auto,
    /// Pin the agent directly to Home even when it reports to another agent.
    HomeDirect,
    /// Tuck the agent into its branch lead's team drawer unless escalated.
    TeamDrawer,
}

impl VisibilityMode {
    /// Its canonical snake-case wire/storage word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::HomeDirect => "home_direct",
            Self::TeamDrawer => "team_drawer",
        }
    }

    /// Parses a snake-case [`VisibilityMode`] wire/storage value.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "auto" => Some(Self::Auto),
            "home_direct" => Some(Self::HomeDirect),
            "team_drawer" => Some(Self::TeamDrawer),
            _ => None,
        }
    }

    /// Maps this mode onto [`crate::supervise::VisibilityOverride`].
    #[must_use]
    pub const fn to_supervise(self) -> crate::supervise::VisibilityOverride {
        match self {
            Self::Auto => crate::supervise::VisibilityOverride::Auto,
            Self::HomeDirect => crate::supervise::VisibilityOverride::Pinned,
            Self::TeamDrawer => crate::supervise::VisibilityOverride::Hidden,
        }
    }
}

/// Escalation routing policy for a configured agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EscalationPolicy {
    /// Escalate to the direct manager first, reaching the owner when the manager is blocked or a
    /// hard brake/safety rule fires.
    #[default]
    OneHop,
    /// Escalate directly to the human owner.
    DirectOwner,
    /// Escalate only to the manager unless a hard brake or safety floor fires.
    ManagerOnly,
}

impl EscalationPolicy {
    /// Its canonical snake-case wire/storage word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneHop => "one_hop",
            Self::DirectOwner => "direct_owner",
            Self::ManagerOnly => "manager_only",
        }
    }

    /// Parses a snake-case [`EscalationPolicy`] wire/storage value.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "one_hop" => Some(Self::OneHop),
            "direct_owner" => Some(Self::DirectOwner),
            "manager_only" => Some(Self::ManagerOnly),
            _ => None,
        }
    }
}

/// The default agent's name, as the apps show it.
pub const DEFAULT_NAME: &str = "Main";
/// Who the default agent works for.
pub const DEFAULT_PRINCIPAL: &str = "the owner";

/// A configured assistant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    /// Its id.
    pub id: AgentId,
    /// Its name, as the apps show it.
    pub name: String,
    /// Optional concise role subtitle (e.g. "Architect", "QA & Release").
    pub role: Option<String>,
    /// Optional custom avatar slug or emoji shown in the unified list circle.
    pub avatar: Option<String>,
    /// Optional accent color token or hex string used for `@mention` tinting.
    pub accent: Option<String>,
    /// Its system prompt; none for the default agent, which runs on the server's own rules.
    pub persona: Option<String>,
    /// Who it works for, a display name only: the policies decide, not this.
    pub principal: String,
    /// Its optional 1:1 private DM room (`rooms.kind = 'direct'`); decoupled from work ownership.
    pub dm_room_id: Option<RoomId>,
    /// The project it is scoped to: it reads that project's facts and never writes them.
    pub project: Option<ProjectId>,
    /// The most its approved spending may add up to in a calendar month; none: no spending.
    pub spend_cap: Option<SpendCap>,
    /// A disabled agent's room takes no turns and its approvals are not routed.
    pub enabled: bool,
    /// Its tasks' workers may run shell commands (as the server's user): for an agent the owner
    /// trusts. Off by default, and always off for the default agent, whose workers are the
    /// owner's own.
    pub worker_shell: bool,
    /// Owning Space for this persistent Team Lead (`1` is the Personal Space).
    pub home_space: SpaceId,
    /// Security boundary classification: internal specialist vs. external/client-facing principal.
    pub principal_kind: PrincipalKind,
    /// Optional manager agent id; `None` means the agent reports directly to the owner / Home.
    pub reports_to: Option<AgentId>,
    /// Optional execution budget limit in USD cents; `None` means uncapped.
    pub budget_limit_cents: Option<u64>,
    /// Accumulated own spend in USD cents.
    pub budget_spent_cents: u64,
    /// Calm UI placement mode.
    pub visibility_mode: VisibilityMode,
    /// Escalation routing policy.
    pub escalation_policy: EscalationPolicy,
    /// Optional concise note when escalated for owner attention.
    pub escalation_note: Option<String>,
    /// Maximum bounded Threads this Agent may hold in `running` simultaneously (`1..=32`).
    pub max_concurrent_threads: u8,
    /// Default notification preference (`all`, `important`, or `muted`).
    pub notification_mode: crate::room_notifications::NotificationMode,
}

impl Agent {
    /// The default agent: the assistant the server already runs, in Main, with no persona of
    /// its own, every tool, and every approval the owner's.
    #[must_use]
    pub fn main() -> Self {
        Self {
            id: AgentId::MAIN,
            name: DEFAULT_NAME.to_owned(),
            role: None,
            avatar: None,
            accent: None,
            persona: None,
            principal: DEFAULT_PRINCIPAL.to_owned(),
            dm_room_id: Some(RoomId::MAIN),
            project: None,
            spend_cap: None,
            enabled: true,
            worker_shell: false,
            home_space: SpaceId::PERSONAL,
            principal_kind: PrincipalKind::InternalSpecialist,
            reports_to: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            visibility_mode: VisibilityMode::Auto,
            escalation_policy: EscalationPolicy::OneHop,
            escalation_note: None,
            max_concurrent_threads: DEFAULT_MAX_CONCURRENT_THREADS,
            notification_mode: crate::room_notifications::NotificationMode::All,
        }
    }

    /// Checks the agent as it would be stored: a name and a principal that say something and
    /// are not too long, a persona (when given) that says something, a valid optional DM room,
    /// concurrency cap in `1..=32`, and a valid owning Space + principal classification.
    /// The default agent stays as [`Agent::main`] makes it, but for its spending cap, budget,
    /// escalation policy/note, and concurrency cap: it cannot be renamed, given a persona, a
    /// project or another DM room, or disabled.
    ///
    /// # Errors
    ///
    /// [`AgentError`] naming the first field refused.
    pub fn validate(&self) -> Result<(), AgentError> {
        if self.id.is_main() {
            return self.validate_main();
        }
        text_field(&self.name, "name", NAME_MAX)?;
        if let Some(role) = &self.role {
            text_field(role, "role", ROLE_MAX)?;
            if role.chars().any(char::is_control) {
                return Err(AgentError::ControlChar("role"));
            }
        }
        text_field(&self.principal, "principal", PRINCIPAL_MAX)?;
        if let Some(persona) = &self.persona {
            text_field(persona, "persona", PERSONA_MAX)?;
        }
        if self.dm_room_id == Some(RoomId::MAIN) {
            return Err(AgentError::MainRoom);
        }
        if self.home_space.get() <= 0 {
            return Err(AgentError::InvalidHomeSpace(self.home_space));
        }
        if self.home_space == SpaceId::PERSONAL
            && self.principal_kind == PrincipalKind::ExternalPrincipal
        {
            return Err(AgentError::ExternalPrincipalInPersonalSpace);
        }
        if self.reports_to.as_ref() == Some(&self.id) {
            return Err(AgentError::SelfReport(self.id.clone()));
        }
        if !(MIN_CONCURRENT_THREADS..=MAX_CONCURRENT_THREADS_CAP)
            .contains(&self.max_concurrent_threads)
        {
            return Err(AgentError::InvalidMaxConcurrentThreads(
                self.max_concurrent_threads,
            ));
        }
        if let Some(note) = &self.escalation_note {
            text_field(note, "escalation_note", ESCALATION_NOTE_MAX)?;
        }
        Ok(())
    }

    /// Verifies that this agent's [`PrincipalKind`] is allowed in a Space of `space_kind`.
    ///
    /// # Errors
    ///
    /// [`AgentError::ExternalPrincipalInPersonalSpace`] when an external-principal agent targets
    /// a Personal Space.
    pub fn validate_home_space_kind(&self, space_kind: SpaceKind) -> Result<(), AgentError> {
        if space_kind == SpaceKind::Personal
            && self.principal_kind == PrincipalKind::ExternalPrincipal
        {
            return Err(AgentError::ExternalPrincipalInPersonalSpace);
        }
        Ok(())
    }

    fn validate_main(&self) -> Result<(), AgentError> {
        let main = Self {
            role: self.role.clone(),
            avatar: self.avatar.clone(),
            accent: self.accent.clone(),
            spend_cap: self.spend_cap.clone(),
            budget_limit_cents: self.budget_limit_cents,
            budget_spent_cents: self.budget_spent_cents,
            escalation_policy: self.escalation_policy,
            escalation_note: self.escalation_note.clone(),
            max_concurrent_threads: self.max_concurrent_threads,
            notification_mode: self.notification_mode,
            ..Self::main()
        };
        let refused = if self.name != main.name {
            Some("keeps its name")
        } else if self.principal != main.principal {
            Some("works for the owner")
        } else if self.persona.is_some() {
            Some("runs on the server's own rules, with no persona")
        } else if self.dm_room_id != main.dm_room_id {
            Some("keeps Main as its room")
        } else if self.project.is_some() {
            Some("is not scoped to a project")
        } else if !self.enabled {
            Some("cannot be disabled")
        } else if self.worker_shell {
            Some("has the owner's own workers, not an agent's")
        } else if self.home_space != main.home_space {
            Some("belongs to the Personal Space")
        } else if self.principal_kind != main.principal_kind {
            Some("is always an internal specialist")
        } else if self.reports_to.is_some() {
            Some("reports directly to the owner")
        } else if self.visibility_mode == VisibilityMode::TeamDrawer {
            Some("stays on Home")
        } else {
            None
        };
        if let Some(why) = refused {
            return Err(AgentError::DefaultAgent(why));
        }
        if !(MIN_CONCURRENT_THREADS..=MAX_CONCURRENT_THREADS_CAP)
            .contains(&self.max_concurrent_threads)
        {
            return Err(AgentError::InvalidMaxConcurrentThreads(
                self.max_concurrent_threads,
            ));
        }
        if let Some(note) = &self.escalation_note {
            text_field(note, "escalation_note", ESCALATION_NOTE_MAX)?;
        }
        if let Some(role) = &self.role {
            text_field(role, "role", ROLE_MAX)?;
            if role.chars().any(char::is_control) {
                return Err(AgentError::ControlChar("role"));
            }
        }
        Ok(())
    }
}

/// Refuses deleting the default agent.
///
/// # Errors
///
/// [`AgentError::DefaultAgent`] for `main`.
pub fn check_delete(id: &AgentId) -> Result<(), AgentError> {
    if id.is_main() {
        Err(AgentError::DefaultAgent("cannot be deleted"))
    } else {
        Ok(())
    }
}

/// A monthly spending cap: an amount in a currency's smallest unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpendCap {
    /// The most, in cents (the currency's hundredth).
    pub cents: u64,
    /// Its currency.
    pub currency: Currency,
}

/// An ISO 4217 currency code: three capital letters (`EUR`, `USD`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Currency(String);

impl Currency {
    /// The code, if `code` is three capital ASCII letters.
    ///
    /// # Errors
    ///
    /// [`AgentError::Currency`].
    pub fn parse(code: &str) -> Result<Self, AgentError> {
        if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) {
            Ok(Self(code.to_owned()))
        } else {
            Err(AgentError::Currency(code.to_owned()))
        }
    }

    /// The code.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent() -> Agent {
        Agent {
            id: AgentId::parse("client-a").unwrap(),
            name: "Example helper".to_owned(),
            role: Some("Analyst".to_owned()),
            avatar: None,
            accent: None,
            persona: Some("You help the example team.".to_owned()),
            principal: "Example Ltd".to_owned(),
            dm_room_id: Some(RoomId::new(5)),
            project: Some(ProjectId::new(2)),
            spend_cap: Some(SpendCap {
                cents: 10_000,
                currency: Currency::parse("EUR").unwrap(),
            }),
            enabled: true,
            worker_shell: true,
            home_space: SpaceId::PERSONAL,
            principal_kind: PrincipalKind::InternalSpecialist,
            reports_to: None,
            budget_limit_cents: None,
            budget_spent_cents: 0,
            visibility_mode: VisibilityMode::Auto,
            escalation_policy: EscalationPolicy::OneHop,
            escalation_note: None,
            max_concurrent_threads: DEFAULT_MAX_CONCURRENT_THREADS,
            notification_mode: crate::room_notifications::NotificationMode::All,
        }
    }

    #[test]
    fn a_full_agent_is_valid() {
        assert_eq!(agent().validate(), Ok(()));
        assert_eq!(Agent::main().validate(), Ok(()));
    }

    #[test]
    fn blank_or_long_fields_are_refused() {
        let mut a = agent();
        a.name = "  ".to_owned();
        assert_eq!(a.validate(), Err(AgentError::Blank("name")));
        let mut a = agent();
        a.principal = "x".repeat(PRINCIPAL_MAX + 1);
        assert_eq!(
            a.validate(),
            Err(AgentError::TooLong {
                field: "principal",
                max: PRINCIPAL_MAX
            })
        );
        let mut a = agent();
        a.persona = Some(String::new());
        assert_eq!(a.validate(), Err(AgentError::Blank("persona")));
        let mut a = agent();
        a.persona = None;
        assert_eq!(a.validate(), Ok(()));
    }

    #[test]
    fn another_agent_never_takes_main() {
        let mut a = agent();
        a.dm_room_id = Some(RoomId::MAIN);
        assert_eq!(a.validate(), Err(AgentError::MainRoom));
        a.dm_room_id = None;
        assert_eq!(a.validate(), Ok(()), "headless agents have no DM room yet");
        a.max_concurrent_threads = 0;
        assert_eq!(
            a.validate(),
            Err(AgentError::InvalidMaxConcurrentThreads(0))
        );
        a.max_concurrent_threads = 33;
        assert_eq!(
            a.validate(),
            Err(AgentError::InvalidMaxConcurrentThreads(33))
        );
    }

    /// A change to an agent, and why the default agent refuses it.
    type Refused = (fn(&mut Agent), &'static str);

    #[test]
    fn external_principal_requires_non_personal_space() {
        let mut external = agent();
        external.principal_kind = PrincipalKind::ExternalPrincipal;
        assert_eq!(
            external.validate(),
            Err(AgentError::ExternalPrincipalInPersonalSpace)
        );
        external.home_space = SpaceId::new(3);
        assert_eq!(external.validate(), Ok(()));
        assert_eq!(
            external.validate_home_space_kind(SpaceKind::Personal),
            Err(AgentError::ExternalPrincipalInPersonalSpace)
        );
        assert_eq!(external.validate_home_space_kind(SpaceKind::Shared), Ok(()));

        let mut bad_space = agent();
        bad_space.home_space = SpaceId::new(0);
        assert_eq!(
            bad_space.validate(),
            Err(AgentError::InvalidHomeSpace(SpaceId::new(0)))
        );
    }

    #[test]
    fn the_default_agent_keeps_its_shape() {
        let changes: [Refused; 11] = [
            (|a| a.name = "Renamed".to_owned(), "keeps its name"),
            (
                |a| a.principal = "Someone".to_owned(),
                "works for the owner",
            ),
            (
                |a| a.persona = Some("Be terse.".to_owned()),
                "runs on the server's own rules, with no persona",
            ),
            (
                |a| a.dm_room_id = Some(RoomId::new(4)),
                "keeps Main as its room",
            ),
            (
                |a| a.project = Some(ProjectId::new(1)),
                "is not scoped to a project",
            ),
            (|a| a.enabled = false, "cannot be disabled"),
            (
                |a| a.worker_shell = true,
                "has the owner's own workers, not an agent's",
            ),
            (
                |a| a.home_space = SpaceId::new(2),
                "belongs to the Personal Space",
            ),
            (
                |a| a.principal_kind = PrincipalKind::ExternalPrincipal,
                "is always an internal specialist",
            ),
            (
                |a| a.reports_to = Some(AgentId::parse("eng-lead").unwrap()),
                "reports directly to the owner",
            ),
            (
                |a| a.visibility_mode = VisibilityMode::TeamDrawer,
                "stays on Home",
            ),
        ];
        for (change, why) in changes {
            let mut main = Agent::main();
            change(&mut main);
            assert_eq!(main.validate(), Err(AgentError::DefaultAgent(why)));
        }
        let mut main = Agent::main();
        main.spend_cap = Some(SpendCap {
            cents: 500,
            currency: Currency::parse("USD").unwrap(),
        });
        main.budget_limit_cents = Some(2_000);
        main.budget_spent_cents = 500;
        main.escalation_policy = EscalationPolicy::DirectOwner;
        main.escalation_note = Some("Budget check requested".to_owned());
        assert_eq!(main.validate(), Ok(()), "its cap and budget may change");

        let mut self_report = agent();
        self_report.reports_to = Some(self_report.id.clone());
        assert_eq!(
            self_report.validate(),
            Err(AgentError::SelfReport(self_report.id))
        );
    }

    #[test]
    fn the_default_agent_is_never_deleted() {
        assert_eq!(
            check_delete(&AgentId::MAIN),
            Err(AgentError::DefaultAgent("cannot be deleted"))
        );
        assert_eq!(check_delete(&agent().id), Ok(()));
    }

    #[test]
    fn currencies() {
        assert_eq!(Currency::parse("EUR").unwrap().to_string(), "EUR");
        for bad in ["eur", "EU", "EURO", "E1R", ""] {
            assert_eq!(
                Currency::parse(bad),
                Err(AgentError::Currency(bad.to_owned()))
            );
        }
    }
}
