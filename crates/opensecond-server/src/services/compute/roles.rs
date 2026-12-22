//! An agent's two roles: its own turns (`primary`) and the threads and task runs it starts
//! (`work`), each settled to what the machine that runs it takes.
//!
//! - A turn the server's own event started runs at low effort when the agent says so
//!   ([`AgentBrain::low_effort_events`]) and the model takes effort levels.
//! - An ACP agent takes its level in the model's id (`gemini-4-neon-high`), so a level picked
//!   as an option is written into the id here, against the ids that agent lists.
//! - Work runs on the machine it is started on: the agent's work target stands for that
//!   machine's instance of the same driver when it names another machine's, and is left out
//!   when that machine has none, so the Space's worker policy picks as it does without one.

use std::collections::BTreeMap;

use opensecond_core::agents::AgentId;
use opensecond_core::compute::{AgentBrain, ComputePolicy, ComputeTarget, DriverKind, PolicyTier};
use opensecond_core::providers::models;
use opensecond_core::task::Task;
use opensecond_core::{RoomId, SpaceId};

use super::{ComputeError, ComputeService, InventoryItem};

/// The effort a turn steps down to.
const LOW: &str = "low";

/// The turn a chat target is resolved for.
#[derive(Clone, Copy, Debug)]
pub struct ChatAsk<'a> {
    /// The room it runs in.
    pub room: RoomId,
    /// The agent whose turn it is, when it is not the room's own.
    pub agent: Option<&'a AgentId>,
    /// The server's own event started it, not a person.
    pub event: bool,
}

impl ChatAsk<'_> {
    /// A turn of `room`'s own agent that a person started.
    #[must_use]
    pub const fn of(room: RoomId) -> Self {
        Self {
            room,
            agent: None,
            event: false,
        }
    }
}

/// What an agent's threads and task runs run on, on one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentWork {
    /// The target, on that machine.
    pub target: ComputeTarget,
    /// Whether the agent picked this very instance: else only its model holds, and the machine
    /// picks the account.
    pub own_instance: bool,
    /// Whether the agent stays locked to this target's driver (no cross-provider fallback).
    pub strict_provider: bool,
}

/// How an agent's threads and task runs resolve on one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkResolution {
    /// Run on this target (honoring `strict_provider` against cross-provider fallback).
    Target(AgentWork),
    /// No explicit `work` target is configured, but the agent is locked to `driver`.
    LockedDriver {
        /// Driver the agent's primary target locks it to.
        driver: DriverKind,
    },
    /// Leave target selection to the Space's worker policy and runner defaults.
    PolicyDefault,
}

impl WorkResolution {
    /// The resolved work target, when one was selected.
    #[must_use]
    pub const fn target(&self) -> Option<&AgentWork> {
        match self {
            Self::Target(work) => Some(work),
            Self::LockedDriver { .. } | Self::PolicyDefault => None,
        }
    }

    /// Consumes into the resolved work target, when one was selected.
    #[must_use]
    pub fn into_target(self) -> Option<AgentWork> {
        match self {
            Self::Target(work) => Some(work),
            Self::LockedDriver { .. } | Self::PolicyDefault => None,
        }
    }
}

/// Human-readable label for a compute driver in refusal messages.
#[must_use]
pub const fn driver_label(driver: DriverKind) -> &'static str {
    match driver {
        DriverKind::Acp => "acp",
        DriverKind::Claude => "claude",
        DriverKind::Codex => "codex",
        DriverKind::OpenCode => "opencode",
        DriverKind::Http => "http",
    }
}

impl AgentWork {
    /// The account to insist on: the instance the agent picked. An ACP agent has no accounts.
    #[must_use]
    pub fn account(&self) -> Option<String> {
        (self.own_instance && self.target.driver != DriverKind::Acp)
            .then(|| self.target.instance_id.clone())
    }

    /// The effort it runs at. An ACP agent's is in the model's id.
    #[must_use]
    pub fn effort(&self) -> Option<String> {
        effort_of(&self.target)
    }
}

/// The effort `target` is launched with, when its driver takes one apart from the model's id.
#[must_use]
pub fn effort_of(target: &ComputeTarget) -> Option<String> {
    (target.driver != DriverKind::Acp)
        .then(|| target.options.get(models::REASONING).cloned())
        .flatten()
}

/// `target`'s options over `defaults`.
pub(super) fn merged(
    target: &ComputeTarget,
    defaults: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut options = defaults.clone();
    options.extend(target.options.clone());
    options
}

/// Settles `target` and its `options`: lowered to low effort when `lower` and the model takes
/// it, and an ACP model's level written into its id. `listed` are the ids the target's ACP
/// agent lists.
pub(super) fn settle(
    target: &mut ComputeTarget,
    options: &mut BTreeMap<String, String>,
    lower: bool,
    listed: &[String],
) {
    let is_acp = target.driver == DriverKind::Acp;
    if lower {
        let takes_low = match target.driver {
            DriverKind::Claude | DriverKind::Http | DriverKind::Codex => true,
            DriverKind::Acp => {
                let low = models::acp_model_at(&target.model, Some(LOW), listed);
                models::acp_level(&low).is_some_and(|(_, level)| level == LOW)
            }
            DriverKind::OpenCode => false,
        };
        let now = options
            .get(models::REASONING)
            .map(String::as_str)
            .or_else(|| models::acp_level(&target.model).map(|(_, level)| level));
        if takes_low && now != Some("minimal") {
            options.insert(models::REASONING.to_owned(), LOW.to_owned());
        }
    }
    if is_acp {
        target.model = models::acp_model_at(
            &target.model,
            options.get(models::REASONING).map(String::as_str),
            listed,
        );
    }
}

/// `base` with `target` before its tiers, which stay as fallbacks. When `strict_provider` is
/// `true`, cross-provider fallback tiers are dropped and cross-provider handoff is disabled.
pub(super) fn preferring(
    target: ComputeTarget,
    mut base: ComputePolicy,
    strict_provider: bool,
) -> ComputePolicy {
    let same = |other: &ComputeTarget| {
        other.device == target.device
            && other.instance_id == target.instance_id
            && other.model == target.model
    };
    let rest: Vec<PolicyTier> = base
        .tiers
        .into_iter()
        .filter(|tier| !same(&tier.target))
        .filter(|tier| !strict_provider || tier.target.driver == target.driver)
        .collect();
    if strict_provider {
        base.allow_cross_provider_handoff = false;
    }
    base.tiers = std::iter::once(PolicyTier {
        priority: 0,
        target,
        opt_in_only: false,
    })
    .chain(
        (1_u16..)
            .zip(rest)
            .map(|(priority, tier)| PolicyTier { priority, ..tier }),
    )
    .collect();
    base
}

/// Restricts `base` strictly to `driver` tiers and disables cross-provider handoff.
pub(super) fn restrict_driver(mut base: ComputePolicy, driver: DriverKind) -> ComputePolicy {
    let tiers: Vec<PolicyTier> = base
        .tiers
        .into_iter()
        .filter(|tier| tier.target.driver == driver)
        .collect();
    base.allow_cross_provider_handoff = false;
    base.tiers = (0_u16..)
        .zip(tiers)
        .map(|(priority, tier)| PolicyTier { priority, ..tier })
        .collect();
    base
}

/// `work` as `machine` runs it: its own instance there, else an enabled one of the same driver.
fn on_machine(
    work: &ComputeTarget,
    machine: &str,
    inventory: &[InventoryItem],
    strict_provider: bool,
) -> Option<AgentWork> {
    let here = || {
        inventory
            .iter()
            .filter(|i| i.device == machine && i.driver == work.driver && i.enabled && i.logged_in)
    };
    if work.device == machine
        && let Some(own) = here().find(|i| i.instance_id == work.instance_id)
    {
        return Some(AgentWork {
            target: own.to_target(Some(&work.model), work.options.clone()),
            own_instance: true,
            strict_provider,
        });
    }
    here().find(|i| !i.opt_in).map(|other| AgentWork {
        target: other.to_target(Some(&work.model), work.options.clone()),
        own_instance: false,
        strict_provider,
    })
}

impl ComputeService {
    /// The ids `target`'s ACP agent lists: what its machine's runner reports, and its
    /// instance's configured ones. None for another driver, whose ids carry no level.
    pub(super) async fn acp_ids(
        &self,
        target: &ComputeTarget,
    ) -> Result<Vec<String>, ComputeError> {
        if target.driver != DriverKind::Acp {
            return Ok(Vec::new());
        }
        let mut ids = self.parts.runners.engines(&target.device).acp_models;
        if ids.is_empty() {
            let inventory = self.collect_inventory().await?;
            ids = inventory
                .iter()
                .find(|i| i.device == target.device && i.instance_id == target.instance_id)
                .or_else(|| {
                    inventory
                        .iter()
                        .find(|i| i.device == target.device && i.driver == DriverKind::Acp)
                })
                .map_or_default(|i| i.models.clone());
        }
        Ok(ids)
    }

    /// The chat target `selected` as the turn `event` started runs it, with its options.
    pub(super) async fn settled_chat(
        &self,
        mut selected: ComputeTarget,
        brain: Option<&AgentBrain>,
        event: bool,
    ) -> Result<(ComputeTarget, BTreeMap<String, String>), ComputeError> {
        let mut options = brain.map_or_else(
            || selected.options.clone(),
            |b| merged(&selected, &b.options),
        );
        let lower = event && brain.is_some_and(|b| b.low_effort_events);
        let listed = self.acp_ids(&selected).await?;
        settle(&mut selected, &mut options, lower, &listed);
        Ok((selected, options))
    }

    /// The agent whose task `task` is: the one of the Channel it was made in, else the default
    /// agent.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn task_agent(&self, task: &Task) -> Result<AgentId, ComputeError> {
        match task.room {
            Some(room) => self.scope_agent(room).await,
            None => Ok(AgentId::MAIN),
        }
    }

    /// The owning agent and Space of `task_id` (falling back to `main` and Personal Space when
    /// the task has no row yet).
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn task_agent_and_space(
        &self,
        task_id: opensecond_core::task::TaskId,
    ) -> Result<(AgentId, SpaceId), ComputeError> {
        let Some(task) = self.parts.db.tasks().get(task_id).await? else {
            return Ok((AgentId::MAIN, SpaceId::PERSONAL));
        };
        let agent = self.task_agent(&task).await?;
        let space = self.task_space_id(&task).await?;
        Ok((agent, space))
    }

    /// The agent `room` belongs to.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn scope_agent(&self, room: RoomId) -> Result<AgentId, ComputeError> {
        let mut current = room;
        let rooms = self.parts.db.rooms();
        let agents = self.parts.db.agents();
        for _ in 0..=opensecond_core::tree::MAX_TREE_DEPTH {
            if let Some(agent) = agents.by_dm_room(current).await? {
                return Ok(agent.id);
            }
            let Some(row) = rooms.get(current).await? else {
                break;
            };
            if let Some(tid) = row.task
                && let Some((_, opensecond_core::task::ThreadAssignee::Agent(id))) =
                    self.parts.db.tasks().assignee_of_task(tid).await?
            {
                return Ok(id);
            }
            let Some(parent) = row.parent else {
                break;
            };
            current = parent;
        }
        Ok(AgentId::MAIN)
    }

    /// Whether the agent for `room` (or `agent` when explicitly named) has provider lock enabled.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`].
    pub async fn agent_strict_provider(
        &self,
        room: RoomId,
        agent: Option<&AgentId>,
    ) -> Result<bool, ComputeError> {
        let agent_id = match agent {
            Some(agent) => agent.as_str().to_owned(),
            None => self.scope_agent(room).await?.as_str().to_owned(),
        };
        Ok(self
            .parts
            .db
            .compute()
            .get_brain(&agent_id)
            .await?
            .is_some_and(|b| b.strict_provider))
    }

    /// What `agent`'s threads and task runs for `room` resolve to on `machine`: an explicit
    /// `work` target, a driver lock derived from `primary`, or [`WorkResolution::PolicyDefault`].
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`], or a refusal error when `strict_provider` is enabled and no
    /// permitted instance of the locked provider exists on `machine`.
    pub async fn resolve_agent_work(
        &self,
        agent: &AgentId,
        room: Option<RoomId>,
        machine: &str,
    ) -> Result<WorkResolution, ComputeError> {
        let Some(brain) = self.parts.db.compute().get_brain(agent.as_str()).await? else {
            return Ok(WorkResolution::PolicyDefault);
        };
        let strict = brain.strict_provider;
        let Some(mut work) = brain.work else {
            if strict && let Some(primary) = brain.primary {
                let inventory = self.collect_inventory().await?;
                if let Some(mut found) = on_machine(&primary, machine, &inventory, true) {
                    let space = match room {
                        Some(room) => self.room_space_id(room).await?,
                        None => SpaceId::PERSONAL,
                    };
                    self.ensure_target_permitted_in_space(space, &found.target)
                        .await?;
                    let listed = self.acp_ids(&found.target).await?;
                    let mut options = found.target.options.clone();
                    settle(&mut found.target, &mut options, false, &listed);
                    found.target.options = options;
                    return Ok(WorkResolution::Target(found));
                }
                return Err(ComputeError::Invalid(format!(
                    "Agent `{agent}` is locked to provider `{}`, which is not available on `{machine}`.",
                    driver_label(primary.driver)
                )));
            }
            return Ok(WorkResolution::PolicyDefault);
        };
        work.options = merged(&work, &brain.work_options);
        let inventory = self.collect_inventory().await?;
        let Some(mut found) = on_machine(&work, machine, &inventory, strict) else {
            if strict {
                return Err(ComputeError::Invalid(format!(
                    "Agent `{agent}` is locked to provider `{}`, which is not available on `{machine}`.",
                    driver_label(work.driver)
                )));
            }
            tracing::info!(%agent, %machine, model = %work.model, "the machine can't run the agent's work model: the worker policy picks");
            return Ok(WorkResolution::PolicyDefault);
        };
        let space = match room {
            Some(room) => self.room_space_id(room).await?,
            None => SpaceId::PERSONAL,
        };
        match self
            .ensure_target_permitted_in_space(space, &found.target)
            .await
        {
            Ok(()) => {}
            Err(ComputeError::SpaceComputeDenied(why)) => {
                if strict {
                    return Err(ComputeError::SpaceComputeDenied(why));
                }
                tracing::info!(%agent, %why, "the Space doesn't allow the agent's work target: the worker policy picks");
                return Ok(WorkResolution::PolicyDefault);
            }
            Err(other) => return Err(other),
        }
        let listed = self.acp_ids(&found.target).await?;
        let mut options = found.target.options.clone();
        settle(&mut found.target, &mut options, false, &listed);
        found.target.options = options;
        Ok(WorkResolution::Target(found))
    }

    /// What `agent`'s threads and task runs for `room` run on, on `machine`; none when the agent
    /// leaves it to the Space's worker policy, or when `machine` or the Space can't run its
    /// pick (unless `strict_provider` refuses).
    ///
    /// # Errors
    ///
    /// [`ComputeError`].
    pub async fn agent_work(
        &self,
        agent: &AgentId,
        room: Option<RoomId>,
        machine: &str,
    ) -> Result<Option<AgentWork>, ComputeError> {
        Ok(self
            .resolve_agent_work(agent, room, machine)
            .await?
            .into_target())
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::compute::CostClass;

    use super::*;

    fn target(driver: DriverKind, model: &str, effort: Option<&str>) -> ComputeTarget {
        ComputeTarget {
            device: "workstation".to_owned(),
            instance_id: "one".to_owned(),
            driver,
            continuation_family: "family".to_owned(),
            model: model.to_owned(),
            options: options(effort),
            cost_class: CostClass::IncludedQuota,
            supports_native_swarm: false,
            supports_guarded_gate: true,
        }
    }

    fn options(effort: Option<&str>) -> BTreeMap<String, String> {
        effort
            .map(|value| (models::REASONING.to_owned(), value.to_owned()))
            .into_iter()
            .collect()
    }

    fn helium() -> Vec<String> {
        ["", "-low", "-medium", "-high", "-xhigh"]
            .map(|level| format!("gemini-helium{level}"))
            .to_vec()
    }

    fn settled(
        driver: DriverKind,
        model: &str,
        effort: Option<&str>,
        lower: bool,
        listed: &[String],
    ) -> (String, Option<String>) {
        let mut target = target(driver, model, effort);
        let mut options = target.options.clone();
        settle(&mut target, &mut options, lower, listed);
        (target.model, options.remove(models::REASONING))
    }

    #[test]
    fn an_acp_level_is_written_into_the_model() {
        let ids = helium();
        let word = |w: &str| Some(w.to_owned());
        let at = |model, effort, lower| settled(DriverKind::Acp, model, effort, lower, &ids);
        assert_eq!(
            at("gemini-helium", Some("medium"), false),
            ("gemini-helium-medium".to_owned(), word("medium"))
        );
        assert_eq!(
            at("gemini-helium", None, false),
            ("gemini-helium".to_owned(), None)
        );
        assert_eq!(
            at("gemini-helium-high", Some("medium"), true),
            ("gemini-helium-low".to_owned(), word("low"))
        );
        assert_eq!(
            at("gemini-helium-high", None, true),
            ("gemini-helium-low".to_owned(), word("low"))
        );
    }

    #[test]
    fn low_effort_is_only_for_models_that_take_it() {
        let ids = helium();
        assert_eq!(
            settled(
                DriverKind::Claude,
                "claude-opus-5-5",
                Some("high"),
                true,
                &[]
            )
            .1,
            Some("low".to_owned())
        );
        assert_eq!(
            settled(
                DriverKind::Claude,
                "claude-opus-5-5",
                Some("high"),
                false,
                &[]
            )
            .1,
            Some("high".to_owned())
        );
        assert_eq!(
            settled(DriverKind::OpenCode, "local/model", None, true, &[]).1,
            None
        );
        // A model its agent lists at no level keeps its id and takes no effort.
        assert_eq!(
            settled(
                DriverKind::Acp,
                "gemini-pro-orchestrator-neon",
                None,
                true,
                &ids
            ),
            ("gemini-pro-orchestrator-neon".to_owned(), None)
        );
    }

    #[test]
    fn work_falls_to_the_same_driver_on_the_machine_it_starts_on() {
        let item = |device: &str, id: &str, driver, enabled| InventoryItem {
            device: device.to_owned(),
            instance_id: id.to_owned(),
            driver,
            continuation_family: "family".to_owned(),
            models: Vec::new(),
            enabled,
            logged_in: true,
            opt_in: false,
            cost_class: CostClass::IncludedQuota,
            supports_native_swarm: false,
            used_5h: None,
            used_7d: None,
            resets_5h: None,
            resets_7d: None,
            limited_until: None,
        };
        let inventory = [
            item("workstation", "one", DriverKind::Claude, true),
            item("laptop", "one", DriverKind::Claude, false),
            item("laptop", "two", DriverKind::Claude, true),
        ];
        let work = target(DriverKind::Claude, "claude-opus-5-5", Some("high"));
        let own = on_machine(&work, "workstation", &inventory, false).unwrap();
        assert_eq!(own.account().as_deref(), Some("one"));
        assert_eq!(own.effort().as_deref(), Some("high"));
        let other = on_machine(&work, "laptop", &inventory, false).unwrap();
        assert_eq!(other.target.instance_id, "two");
        assert_eq!(other.target.model, "claude-opus-5-5");
        assert_eq!(other.account(), None);
        let gemini = target(DriverKind::Acp, "gemini-helium", None);
        assert_eq!(on_machine(&gemini, "laptop", &inventory, true), None);
    }

    #[test]
    fn strict_provider_drops_cross_provider_tiers_and_disables_handoff() {
        let primary = target(DriverKind::Acp, "gemini-helium", Some("medium"));
        let same_driver = target(DriverKind::Acp, "gemini-neon", Some("high"));
        let other_driver = target(DriverKind::Claude, "claude-opus-5-5", Some("high"));
        let base = ComputePolicy {
            id: "mixed".to_owned(),
            label: "Mixed".to_owned(),
            tiers: vec![
                PolicyTier {
                    priority: 0,
                    target: other_driver.clone(),
                    opt_in_only: false,
                },
                PolicyTier {
                    priority: 1,
                    target: same_driver.clone(),
                    opt_in_only: false,
                },
            ],
            max_cooldown_ms: 60_000,
            allow_cross_provider_handoff: true,
        };

        let relaxed = preferring(primary.clone(), base.clone(), false);
        assert!(relaxed.allow_cross_provider_handoff);
        assert_eq!(relaxed.tiers.len(), 3);
        assert_eq!(relaxed.tiers[1].target.driver, DriverKind::Claude);

        let locked = preferring(primary, base.clone(), true);
        assert!(!locked.allow_cross_provider_handoff);
        assert_eq!(locked.tiers.len(), 2);
        assert!(
            locked
                .tiers
                .iter()
                .all(|tier| tier.target.driver == DriverKind::Acp)
        );
        assert_eq!(locked.tiers[1].target.model, same_driver.model);

        let restricted = restrict_driver(base, DriverKind::Acp);
        assert!(!restricted.allow_cross_provider_handoff);
        assert_eq!(restricted.tiers.len(), 1);
        assert_eq!(restricted.tiers[0].priority, 0);
        assert_eq!(restricted.tiers[0].target.model, "gemini-neon");
    }

    #[test]
    fn event_turns_clamp_helium_variants_to_low_thinking() {
        let ids = ["", "-low", "-medium", "-high", "-xhigh"]
            .map(|level| format!("gemini-4-helium{level}"))
            .to_vec();
        assert_eq!(
            settled(
                DriverKind::Acp,
                "gemini-4-helium",
                Some("medium"),
                true,
                &ids
            ),
            ("gemini-4-helium-low".to_owned(), Some("low".to_owned()))
        );
        assert_eq!(
            settled(DriverKind::Acp, "gemini-4-helium-xhigh", None, true, &ids),
            ("gemini-4-helium-low".to_owned(), Some("low".to_owned()))
        );
        assert_eq!(
            settled(
                DriverKind::Acp,
                "gemini-4-helium",
                Some("medium"),
                false,
                &ids
            ),
            (
                "gemini-4-helium-medium".to_owned(),
                Some("medium".to_owned())
            )
        );
    }
}
