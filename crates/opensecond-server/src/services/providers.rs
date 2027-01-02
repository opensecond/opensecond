//! Provider instances across devices: the server's own agent accounts and each runner's
//! instances, with their health (`GET /api/providers`), and an owner's new instance on a runner
//! (`POST /api/providers`), change to one (`PATCH` and `PUT /api/providers/{device}/{id}`) or
//! removal of one (`DELETE`).
//!
//! A runner keeps its instances and answers for them itself (`GET /providers`, `POST
//! /providers`, `PUT` and `DELETE /providers/{id}`); the server asks every runner at once, each
//! within [`RUNNER_WAIT`], and names the ones that didn't answer. A secret in a write passes
//! through to the runner, which stores it; the server keeps none and never answers with one. The server's own agent accounts (`--agent-accounts`) are
//! Claude Code instances on the device [`SERVER_DEVICE`]; their health is what the server's
//! Claude probe last found, looked at again when it is older than [`HEALTH_FRESH`]. They
//! can't be changed here yet: they are the server's configuration.
//!
//! This is also where a model id is matched to the ACP agent on the server's side
//! ([`runs_on_acp`]): through [`opensecond_core::providers::driver_for_model`], never by a
//! prefix of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::join_all;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::agent_provider::{ClaudeCliState, ClaudeCliStatus};
use opensecond_api::approvals::Approval;
use opensecond_api::providers::picker::{
    ModeChoice, ModelOptionSpec, OptionKind, OptionRole, PickerModel,
};
use opensecond_api::providers::registry::{
    AcpRegistryAgent, AcpRegistryPage, AcpRegistryQuery, RegistryInstallReply,
    RegistryInstallRequest, RegistryInstallStatus, RegistryUpdateRequest, RunnerRegistryInstall,
    RunnerRegistryUpdate, SandboxMode as ApiSandboxMode,
};
use opensecond_api::providers::{
    AccessMode, Choice, ConfigValue, FieldControl, NewProvider, ProviderAuth, ProviderCreate,
    ProviderDescriptor, ProviderDriver, ProviderField, ProviderHealth, ProviderInstance,
    ProviderPatch, ProviderSource, ProviderWrite, ProvidersPage, RunnerProviders, VisibleWhen,
};
use opensecond_core::Clock;
use opensecond_core::account::{AccountUse, window};
use opensecond_core::agents::AgentId;
use opensecond_core::approvals::{ActionKind, SUMMARY_MAX};
use opensecond_core::providers::models::{self, ModelDescriptor, OptionDescriptor};
use opensecond_core::providers::pools::PoolPolicy;
use opensecond_core::providers::registry::{
    RegistryDistributionKind, SandboxMode as CoreSandboxMode, canonical_install_payload,
    valid_agent_id, valid_version,
};
use opensecond_core::providers::{
    Control, DRIVERS, DriverKind, FieldSpec, InstanceId, ModePolicy, ModeScope, ProviderRecord,
    RuntimeMode, continuation_family, descriptor, driver_for_model, initials,
};
use opensecond_db::{LEGACY_MODE_POLICY, MODE_POLICY, PoolStore, SettingStore, UsageStore};
use serde_json::Value;

use crate::convert::timestamp_to_api;
use crate::services::accounts::SERVER_MACHINE;
use crate::services::agent_provider::{ClaudeCliProbe, ClaudeProbeRequest};
use crate::services::approvals::{
    ApprovalError, ApprovalService, Asked, StepAsk, StepUse, UseOutcome,
};
use crate::services::claude::AgentAccount;
use crate::services::ember_model::{EmberModels, Provider};
use crate::services::pools::{LivePools, SERVER_CLAUDE_POOL_ID, freshest_usage};
use crate::services::runner_api::{RunnerError, Verb};
use crate::services::runners::RunnerService;

/// The device the server's own instances are on.
pub const SERVER_DEVICE: &str = SERVER_MACHINE;

/// How long a runner has to list its instances before it is named as not answering.
pub const RUNNER_WAIT: Duration = Duration::from_secs(5);

/// How long the list waits for a Claude probe that is under way; one that takes longer
/// finishes on its own and shows the next time.
pub const PROBE_WAIT: Duration = Duration::from_secs(3);

/// How long what the Claude probe found stands before it is looked at again.
pub const HEALTH_FRESH: SignedDuration = SignedDuration::from_mins(10);

/// The id the server's own ACP agent goes by, as an instance.
const SERVER_ACP: &str = "acp";

/// The server's ACP agent as an instance record listing `models`, for
/// [`driver_for_model`].
fn acp_record(models: &[String]) -> Option<ProviderRecord> {
    let id = InstanceId::new(SERVER_ACP).ok()?;
    let mut record = ProviderRecord::new(id, DriverKind::Acp, "ACP agent");
    record.acp_models = models.to_vec();
    Some(record)
}

/// Whether `model` runs on an ACP agent that lists `acp_models`: one of them, or a model of
/// the ACP driver's families (`gemini-`). Claude Code takes every other.
#[must_use]
pub fn runs_on_acp(model: &str, acp_models: &[String]) -> bool {
    driver_for_model(model, acp_record(acp_models).as_ref()) == DriverKind::Acp
}

/// Why an instance wasn't changed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProviderChangeError {
    /// The instance is one of the server's own, which are its configuration.
    #[error(
        "The server's own accounts are set in its configuration (--agent-accounts) and can't \
         be changed here yet."
    )]
    ServerDevice,
    /// No runner has that name.
    #[error("No device {0}.")]
    UnknownDevice(String),
    /// The runner has no instance of that id.
    #[error("No provider {id} on {device}.")]
    UnknownInstance {
        /// The runner.
        device: String,
        /// The id asked for.
        id: String,
    },
    /// The runner already has an instance of that id.
    #[error("There is already a provider {id} on {device}.")]
    Taken {
        /// The runner.
        device: String,
        /// The id asked for.
        id: String,
    },
    /// The change breaks a rule, in words (the server's, or the runner's).
    #[error("{0}")]
    Invalid(String),
    /// A Proof approval is missing, unapproved, expired, tampered with, or already used.
    #[error("{0}")]
    Forbidden(String),
    /// The runner didn't answer, or answered with something that isn't an instance.
    #[error("{0}")]
    Runner(String),
}

/// What the Claude probe found for one of the server's accounts, and when.
#[derive(Clone, Debug)]
struct Probed {
    status: ClaudeCliStatus,
    at: Timestamp,
}

/// The owner's ceilings, as kept in `settings` ([`ModePolicy::default`] when none is kept, or it
/// can't be read).
pub async fn mode_policy(settings: &SettingStore) -> ModePolicy {
    match settings
        .get_with_fallback(&MODE_POLICY, &LEGACY_MODE_POLICY)
        .await
    {
        Ok(Some(policy)) => policy,
        Ok(None) => ModePolicy::default(),
        Err(error) => {
            tracing::warn!(%error, "the mode ceilings could not be read");
            ModePolicy::default()
        }
    }
}

/// Default model ids offered for `codex` instances when `config.models` is empty.
const CODEX_DEFAULT_MODELS: &[&str] = &["gpt-5.4", "gpt-5.4-mini", "o3"];

/// Default model id offered for `opencode` instances when `config.models` is empty.
const OPENCODE_DEFAULT_MODELS: &[&str] = &["opencode/default"];

/// What [`ProviderService`] is built from.
#[derive(Clone, Debug)]
pub struct ProviderParts {
    /// The runners.
    pub runners: RunnerService,
    /// Where the accounts the person removed from the apps are kept.
    pub settings: SettingStore,
    /// What looks at the server's Claude Code and its login.
    pub probe: Arc<dyn ClaudeCliProbe>,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// The server's own agent accounts, in the order they are tried.
    pub accounts: Vec<AgentAccount>,
    /// Usage readings for quota meters and cooldown checks.
    pub usage: UsageStore,
    /// Pool policies (`server-claude` + runner pools) for member policy and cooldown enrichment.
    pub pools: PoolStore,
    /// Live cooldown map shared with [`crate::services::pools::PoolService`].
    pub live_pools: LivePools,
    /// Optional model catalog for enriching `GET /api/providers` with model lists and availability.
    pub models: Option<EmberModels>,
}

/// How long a cached listing of runner provider instances stands before asking runners again.
const RUNNER_PROVIDERS_FRESH: SignedDuration = SignedDuration::from_secs(10);

/// Cached runner provider listing keyed by the sorted list of known runner machines.
#[derive(Clone, Debug)]
struct CachedRunnerInstances {
    machines: Vec<String>,
    at: Timestamp,
    instances: Vec<ProviderInstance>,
    unreachable: Vec<String>,
}

/// Provider instances on every device, and changes to a runner's.
#[derive(Clone, Debug)]
pub struct ProviderService {
    parts: Arc<ProviderParts>,
    health: Arc<Mutex<BTreeMap<String, Probed>>>,
    probing: Arc<Mutex<BTreeSet<String>>>,
    runner_cache: Arc<Mutex<Option<CachedRunnerInstances>>>,
}

impl ProviderService {
    /// The service over `parts`.
    #[must_use]
    pub fn new(parts: ProviderParts) -> Self {
        Self {
            parts: Arc::new(parts),
            health: Arc::default(),
            probing: Arc::default(),
            runner_cache: Arc::default(),
        }
    }

    fn invalidate_runner_cache(&self) {
        *self
            .runner_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The drivers this server knows and every instance: the server's own first, then each
    /// runner's, runners by name, each runner's in its own order. A runner that doesn't answer
    /// within [`RUNNER_WAIT`] is named in `unreachable`.
    pub async fn page(&self) -> ProvidersPage {
        self.page_with_catalog(false).await
    }

    /// Same as [`Self::page`], reusing a short-lived cache of runner provider listings for
    /// read-only UI routes (`GET /api/providers`, model picker).
    pub async fn page_cached(&self) -> ProvidersPage {
        self.page_with_catalog(true).await
    }

    /// Lists provider instances without enriching the model catalog (used by `ComputeService`
    /// inventory collection so its future never recurses back into compute resolution).
    pub(crate) async fn page_raw(&self) -> ProvidersPage {
        self.page_raw_with_policy(false).await.0
    }

    async fn page_with_catalog(&self, allow_cache: bool) -> ProvidersPage {
        let (mut page, policy) = self.page_raw_with_policy(allow_cache).await;
        let claude_models = self.claude_model_ids().await;
        for instance in &mut page.instances {
            self.enrich_catalog(instance, &claude_models, policy);
        }
        page
    }

    async fn page_raw_with_policy(&self, allow_cache: bool) -> (ProvidersPage, ModePolicy) {
        let (pool_res, policy, (mut instances, (theirs, unreachable), usage_res)) = tokio::join!(
            self.parts.pools.all(),
            mode_policy(&self.parts.settings),
            async {
                tokio::join!(
                    self.server_instances(),
                    self.runner_instances(allow_cache),
                    self.parts.usage.all(),
                )
            }
        );
        instances.extend(theirs);
        let policies: Vec<PoolPolicy> = match pool_res {
            Ok(stored) => stored.into_iter().map(|s| s.policy).collect(),
            Err(error) => {
                tracing::warn!(%error, "stored pools could not be read");
                Vec::new()
            }
        };
        let usage_rows: Vec<AccountUse> = match usage_res {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "usage rows could not be read");
                Vec::new()
            }
        };
        self.enrich_instances(&mut instances, &policies, &usage_rows);
        let mut devices: Vec<String> = self
            .parts
            .runners
            .machines()
            .into_iter()
            .filter(|machine| machine != SERVER_DEVICE)
            .collect();
        devices.sort();
        devices.dedup();
        (
            ProvidersPage {
                descriptors: descriptors(),
                instances,
                unreachable,
                devices,
                ceiling: Some(AccessMode::from(policy.rooms.word())),
            },
            policy,
        )
    }

    /// Raw ACP model ids (levels not folded) reported by `instance.config["models"]` and its
    /// runner.
    #[must_use]
    pub(crate) fn raw_acp_model_ids(&self, instance: &ProviderInstance) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        if let Some(ConfigValue::List(listed)) = instance.config.get("models") {
            ids.extend(listed.iter().cloned());
        }
        for seen in self.parts.runners.engines(&instance.device).acp_models {
            if !ids.contains(&seen) {
                ids.push(seen);
            }
        }
        ids
    }

    async fn claude_model_ids(&self) -> Vec<String> {
        let Some(models) = &self.parts.models else {
            return Vec::new();
        };
        let default = match models.default().await {
            Ok(choice) => choice,
            Err(error) => {
                tracing::warn!(%error, "default model could not be read for providers catalog");
                None
            }
        };
        let mut claude: Vec<String> = models
            .options()
            .into_iter()
            .filter(|option| option.provider == Provider::Claude)
            .map(|option| option.model)
            .collect();
        if let Some(default) = default.filter(|d| d.provider == Provider::Claude)
            && let Some(at) = claude.iter().position(|m| *m == default.model)
        {
            let first = claude.remove(at);
            claude.insert(0, first);
        }
        claude
    }

    fn enrich_catalog(
        &self,
        instance: &mut ProviderInstance,
        claude: &[String],
        policy: ModePolicy,
    ) {
        let driver = DriverKind::from(instance.driver.as_str());
        let acp_ids = if driver == DriverKind::Acp {
            self.raw_acp_model_ids(instance)
        } else {
            Vec::new()
        };
        let models_down = (instance.source == ProviderSource::Server && driver.is_account())
            .then(|| {
                self.parts
                    .models
                    .as_ref()
                    .and_then(|models| models.why_down(Provider::Claude))
            })
            .flatten();
        enrich_catalog_with(instance, &driver, claude, &acp_ids, policy, models_down);
    }

    /// Changes the instance `id` on the runner `device` as `change` says (its label, accent,
    /// pool policy metadata, or whether it may be picked), and reads the runner's accounts again
    /// so what they say follows at once.
    ///
    /// # Errors
    ///
    /// [`ProviderChangeError`].
    pub async fn change(
        &self,
        device: &str,
        id: &str,
        change: &ProviderPatch,
    ) -> Result<ProviderInstance, ProviderChangeError> {
        self.write(
            device,
            id,
            &ProviderWrite {
                enabled: change.enabled,
                label: change.label.clone(),
                accent: change.accent.clone(),
                order: change.order,
                groups: change.groups.clone(),
                groups_only: change.groups_only,
                opt_in: change.opt_in,
                ..ProviderWrite::default()
            },
        )
        .await
    }

    /// Changes the instance `id` on the runner `device` as `write` says (each part given
    /// replaces the instance's; a secret goes to the runner's store), and reads the runner's
    /// accounts again.
    ///
    /// # Errors
    ///
    /// [`ProviderChangeError`].
    pub async fn write(
        &self,
        device: &str,
        id: &str,
        write: &ProviderWrite,
    ) -> Result<ProviderInstance, ProviderChangeError> {
        self.runner_device(device)?;
        // Only an instance's id is put into the runner's path.
        let instance = InstanceId::new(id).map_err(|_| unknown(device, id))?;
        check_write(&instance, write)?;
        let body = serde_json::to_value(write)
            .map_err(|error| ProviderChangeError::Invalid(error.to_string()))?;
        let route = format!("/providers/{instance}");
        let answer = self
            .forward(device, id, Verb::Put, &route, Some(body))
            .await?;
        self.answered(device, answer).await
    }

    /// Adds the instance `create` describes on its runner: its id as given, or made from its
    /// label (`_2` and on when taken there). Reads the runner's accounts again.
    ///
    /// # Errors
    ///
    /// [`ProviderChangeError`]: [`ProviderChangeError::Taken`] when the id given is taken.
    pub async fn create(
        &self,
        create: &ProviderCreate,
    ) -> Result<ProviderInstance, ProviderChangeError> {
        let device = create.device.as_str();
        self.runner_device(device)?;
        let label = create.write.label.as_deref().map_or("", str::trim);
        if label.is_empty() {
            return Err(ProviderChangeError::Invalid(
                "A provider needs a label of 1 to 60 characters.".to_owned(),
            ));
        }
        let given = create
            .id
            .as_deref()
            .map(|id| {
                InstanceId::new(id)
                    .map_err(|error| ProviderChangeError::Invalid(format!("{error}.")))
            })
            .transpose()?;
        let scratch_id = given
            .clone()
            .or_else(|| derive_id(label, &[]))
            .ok_or_else(|| {
                ProviderChangeError::Invalid("Not a label an id can be made from.".to_owned())
            })?;
        check_write(&scratch_id, &create.write)?;
        let listed = self.listed(device).await.ok_or_else(|| {
            ProviderChangeError::Runner(format!(
                "The runner on {device} didn't list its providers."
            ))
        })?;
        let taken: Vec<&str> = listed.iter().map(|instance| instance.id.as_str()).collect();
        let id = match given {
            Some(id) if taken.contains(&id.as_str()) => {
                return Err(ProviderChangeError::Taken {
                    device: device.to_owned(),
                    id: id.to_string(),
                });
            }
            Some(id) => id,
            None => derive_id(label, &taken).ok_or_else(|| {
                ProviderChangeError::Invalid("Not a label an id can be made from.".to_owned())
            })?,
        };
        let body = serde_json::to_value(NewProvider {
            id: id.to_string(),
            driver: create.driver.clone(),
            write: create.write.clone(),
        })
        .map_err(|error| ProviderChangeError::Invalid(error.to_string()))?;
        let answer = self
            .forward(device, id.as_str(), Verb::Post, "/providers", Some(body))
            .await?;
        self.answered(device, answer).await
    }

    /// Removes the instance `id` from the runner `device`, with its secrets, and reads the
    /// runner's accounts again.
    ///
    /// # Errors
    ///
    /// [`ProviderChangeError`].
    pub async fn delete(&self, device: &str, id: &str) -> Result<(), ProviderChangeError> {
        self.runner_device(device)?;
        let instance = InstanceId::new(id).map_err(|_| unknown(device, id))?;
        let route = format!("/providers/{instance}");
        self.forward(device, id, Verb::Delete, &route, None).await?;
        self.invalidate_runner_cache();
        if let Err(error) = self.parts.runners.refresh_accounts(device).await {
            tracing::debug!(%device, %error, "a runner's accounts could not be read after a removal");
        }
        Ok(())
    }

    /// Queries the ACP registry on `query.device` or the first connected non-server runner.
    ///
    /// # Errors
    ///
    /// [`ProviderChangeError::ServerDevice`] when `query.device` is `server`,
    /// [`ProviderChangeError::UnknownDevice`] when a named device is not paired, or
    /// [`ProviderChangeError::Runner`] when no runner answered cleanly within [`RUNNER_WAIT`].
    pub async fn acp_registry(
        &self,
        query: &AcpRegistryQuery,
    ) -> Result<AcpRegistryPage, ProviderChangeError> {
        let route = acp_registry_route(query);
        if let Some(device) = query.device.as_deref() {
            self.runner_device(device)?;
            return self.fetch_acp_registry(device, &route).await;
        }
        let errors = self.parts.runners.errors();
        let mut machines: Vec<String> = self
            .parts
            .runners
            .machines()
            .into_iter()
            .filter(|machine| machine != SERVER_DEVICE)
            .collect();
        if machines.is_empty() {
            return Err(ProviderChangeError::Runner(
                "No connected runner could answer the ACP registry request.".to_owned(),
            ));
        }
        // Prefer runners without a recent error so one degraded peer does not hide healthy ones.
        machines.sort_by_key(|machine| {
            let has_error = errors.get(machine).and_then(Option::as_ref).is_some();
            (has_error, machine.clone())
        });
        let mut last_error = None;
        for machine in machines {
            match self.fetch_acp_registry(&machine, &route).await {
                Ok(page) => return Ok(page),
                Err(ProviderChangeError::Runner(why) | ProviderChangeError::UnknownDevice(why)) => {
                    last_error = Some(why);
                }
                Err(other) => return Err(other),
            }
        }
        Err(ProviderChangeError::Runner(last_error.unwrap_or_else(
            || "No connected runner answered the ACP registry request.".to_owned(),
        )))
    }

    /// Requests owner Proof approval (`install_agent`) for installing a pinned ACP registry agent
    /// on `device`, or verifies and consumes `req.approval_id` and installs it on the runner.
    ///
    /// # Errors
    ///
    /// [`ProviderChangeError`].
    pub async fn install_registry_provider(
        &self,
        approvals: &ApprovalService,
        device: &str,
        req: &RegistryInstallRequest,
    ) -> Result<RegistryInstallReply, ProviderChangeError> {
        self.runner_device(device)?;
        validate_agent_and_version(&req.agent_id, Some(&req.version))?;
        let given_id = req
            .id
            .as_deref()
            .map(|id| {
                InstanceId::new(id)
                    .map_err(|error| ProviderChangeError::Invalid(format!("{error}.")))
            })
            .transpose()?;
        let (sandbox_api, sandbox_core) = parse_sandbox(req.sandbox.as_ref())?;
        validate_pre_install_meta(
            given_id.as_ref(),
            &req.agent_id,
            req.label.as_deref(),
            req.accent.as_deref(),
        )?;

        let agent = self
            .fetch_registry_agent(device, &req.agent_id, &req.version)
            .await?;
        let dist_kind =
            validate_registry_policy(&agent, req.allow_unverified, req.allow_package_managers)?;
        let label = resolved_install_label(&agent, req.label.as_deref(), req.accent.as_deref())?;
        let id = self
            .resolve_install_id(device, given_id, &label, &agent.id)
            .await?;

        let ctx = RegistryMutationContext {
            device,
            agent: &agent,
            target_version: &req.version,
            dist_kind,
            sandbox_core,
            allow_unverified: req.allow_unverified,
            allow_package_managers: req.allow_package_managers,
            summary: fit_approval_summary(format!(
                "Install {} {} ({}) on {device}",
                agent.name,
                req.version,
                agent.distribution.as_str()
            )),
            approval_id: req.approval_id,
        };
        let body = serde_json::to_value(RunnerRegistryInstall {
            agent_id: agent.id.clone(),
            version: req.version.clone(),
            id: id.to_string(),
            label,
            accent: req.accent.clone(),
            sandbox: sandbox_api,
            allow_unverified: req.allow_unverified,
            allow_package_managers: req.allow_package_managers,
        })
        .map_err(|error| ProviderChangeError::Invalid(error.to_string()))?;
        self.execute_registry_mutation(approvals, &ctx, "/providers/registry/install", body)
            .await
    }

    /// Requests owner Proof approval (`install_agent`) for updating an installed registry agent
    /// `id` on `device`, or verifies and consumes `req.approval_id` and updates it on the runner.
    ///
    /// # Errors
    ///
    /// [`ProviderChangeError`].
    pub async fn update_registry_provider(
        &self,
        approvals: &ApprovalService,
        device: &str,
        id: &str,
        req: &RegistryUpdateRequest,
    ) -> Result<RegistryInstallReply, ProviderChangeError> {
        self.runner_device(device)?;
        let instance = InstanceId::new(id).map_err(|_| unknown(device, id))?;
        if let Some(version) = req.version.as_deref()
            && !valid_version(version)
        {
            return Err(ProviderChangeError::Invalid(format!(
                "Invalid ACP registry version {version}."
            )));
        }
        let requested_sandbox = req
            .sandbox
            .as_ref()
            .map(|mode| parse_sandbox(Some(mode)))
            .transpose()?;

        let registry_info = self.existing_registry_info(device, &instance).await?;
        let (_, sandbox_core) = match requested_sandbox {
            Some(parsed) => parsed,
            None => parse_sandbox(Some(&registry_info.sandbox))?,
        };
        let agent = self
            .fetch_registry_catalog_entry(device, &registry_info.agent_id)
            .await?;
        let target_version = req.version.as_deref().unwrap_or(&agent.version);
        if !valid_version(target_version) {
            return Err(ProviderChangeError::Invalid(format!(
                "Invalid ACP registry version {target_version}."
            )));
        }
        if agent.version != target_version {
            return Err(ProviderChangeError::Invalid(format!(
                "Requested version {target_version} does not match registry version {} for {}.",
                agent.version, agent.id
            )));
        }
        let dist_kind =
            validate_registry_policy(&agent, req.allow_unverified, req.allow_package_managers)?;

        let ctx = RegistryMutationContext {
            device,
            agent: &agent,
            target_version,
            dist_kind,
            sandbox_core,
            allow_unverified: req.allow_unverified,
            allow_package_managers: req.allow_package_managers,
            summary: fit_approval_summary(format!(
                "Update {} to {target_version} ({}) on {device}",
                agent.name,
                agent.distribution.as_str()
            )),
            approval_id: req.approval_id,
        };
        let body = serde_json::to_value(RunnerRegistryUpdate {
            version: target_version.to_owned(),
            sandbox: req.sandbox.clone(),
            allow_unverified: req.allow_unverified,
            allow_package_managers: req.allow_package_managers,
        })
        .map_err(|error| ProviderChangeError::Invalid(error.to_string()))?;
        let route = format!("/providers/{instance}/update");
        self.execute_registry_mutation(approvals, &ctx, &route, body)
            .await
    }

    async fn resolve_install_id(
        &self,
        device: &str,
        given_id: Option<InstanceId>,
        label: &str,
        agent_id: &str,
    ) -> Result<InstanceId, ProviderChangeError> {
        let listed = self.listed(device).await.ok_or_else(|| {
            ProviderChangeError::Runner(format!(
                "The runner on {device} didn't list its providers."
            ))
        })?;
        let taken: Vec<&str> = listed.iter().map(|item| item.id.as_str()).collect();
        match given_id {
            Some(id) if taken.contains(&id.as_str()) => Err(ProviderChangeError::Taken {
                device: device.to_owned(),
                id: id.to_string(),
            }),
            Some(id) => Ok(id),
            None => derive_id(label, &taken)
                .or_else(|| derive_id(agent_id, &taken))
                .ok_or_else(|| {
                    ProviderChangeError::Invalid("Not a label an id can be made from.".to_owned())
                }),
        }
    }

    async fn existing_registry_info(
        &self,
        device: &str,
        instance: &InstanceId,
    ) -> Result<opensecond_api::providers::registry::ProviderRegistryInfo, ProviderChangeError>
    {
        let listed = self.listed(device).await.ok_or_else(|| {
            ProviderChangeError::Runner(format!(
                "The runner on {device} didn't list its providers."
            ))
        })?;
        let existing = listed
            .iter()
            .find(|item| item.id == instance.as_str())
            .ok_or_else(|| unknown(device, instance.as_str()))?;
        existing.registry.clone().ok_or_else(|| {
            ProviderChangeError::Invalid(format!(
                "Provider {instance} on {device} was not installed from the ACP registry."
            ))
        })
    }

    async fn execute_registry_mutation(
        &self,
        approvals: &ApprovalService,
        ctx: &RegistryMutationContext<'_>,
        runner_route: &str,
        body: Value,
    ) -> Result<RegistryInstallReply, ProviderChangeError> {
        let target = registry_approval_target(ctx.device, &ctx.agent.id, ctx.target_version);
        let canonical_text = canonical_install_payload(
            ctx.device,
            &ctx.agent.id,
            ctx.target_version,
            ctx.dist_kind,
            &ctx.agent.artifact,
            ctx.agent.sha256.as_deref(),
            ctx.allow_unverified,
            ctx.allow_package_managers,
            ctx.sandbox_core,
            &ctx.agent.env_names,
        );
        if let Some(approval) = gate_registry_approval(
            approvals,
            ctx.device,
            &ctx.agent.id,
            &target,
            &ctx.summary,
            &canonical_text,
            ctx.approval_id
                .map(|aid| opensecond_core::ApprovalId::new(aid.get())),
        )
        .await?
        {
            return Ok(RegistryInstallReply {
                status: RegistryInstallStatus::ApprovalRequired,
                approval: Some(approval),
                instance: None,
            });
        }
        let answer = self
            .call_runner_raw(ctx.device, Verb::Post, runner_route, Some(body))
            .await?;
        let instance = self.answered(ctx.device, answer).await?;
        Ok(RegistryInstallReply {
            status: RegistryInstallStatus::Installed,
            approval: None,
            instance: Some(instance),
        })
    }

    async fn fetch_acp_registry(
        &self,
        device: &str,
        route: &str,
    ) -> Result<AcpRegistryPage, ProviderChangeError> {
        let asked = self
            .parts
            .runners
            .api()
            .call(device, Verb::Get, route, None);
        let answer = match tokio::time::timeout(RUNNER_WAIT, asked).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(RunnerError::Unknown(_))) => {
                return Err(ProviderChangeError::UnknownDevice(device.to_owned()));
            }
            Ok(Err(error)) => return Err(ProviderChangeError::Runner(error.to_string())),
            Err(_) => {
                return Err(ProviderChangeError::Runner(format!(
                    "The runner on {device} took too long to answer the ACP registry request."
                )));
            }
        };
        serde_json::from_value(answer).map_err(|_| {
            ProviderChangeError::Runner(format!(
                "The runner on {device} answered with an invalid ACP registry response."
            ))
        })
    }

    async fn fetch_registry_catalog_entry(
        &self,
        device: &str,
        agent_id: &str,
    ) -> Result<AcpRegistryAgent, ProviderChangeError> {
        let route = acp_registry_route(&AcpRegistryQuery {
            q: Some(agent_id.to_owned()),
            device: None,
            limit: Some(50),
            refresh: true,
        });
        let page = self.fetch_acp_registry(device, &route).await?;
        page.agents
            .into_iter()
            .find(|agent| agent.id == agent_id)
            .ok_or_else(|| {
                ProviderChangeError::Invalid(format!(
                    "No ACP registry agent {agent_id} on {device}."
                ))
            })
    }

    async fn fetch_registry_agent(
        &self,
        device: &str,
        agent_id: &str,
        expected_version: &str,
    ) -> Result<AcpRegistryAgent, ProviderChangeError> {
        let agent = self.fetch_registry_catalog_entry(device, agent_id).await?;
        if agent.version != expected_version {
            return Err(ProviderChangeError::Invalid(format!(
                "Requested version {expected_version} does not match registry version {} for {}.",
                agent.version, agent.id
            )));
        }
        Ok(agent)
    }

    async fn call_runner_raw(
        &self,
        device: &str,
        verb: Verb,
        route: &str,
        body: Option<Value>,
    ) -> Result<Value, ProviderChangeError> {
        match self
            .parts
            .runners
            .api()
            .call(device, verb, route, body)
            .await
        {
            Ok(answer) => Ok(answer),
            Err(RunnerError::Unknown(_)) => {
                Err(ProviderChangeError::UnknownDevice(device.to_owned()))
            }
            Err(RunnerError::Refused(why)) => Err(ProviderChangeError::Runner(why)),
            Err(other) => Err(ProviderChangeError::Runner(other.to_string())),
        }
    }

    /// Refuses the server's own device and a device no runner has.
    fn runner_device(&self, device: &str) -> Result<(), ProviderChangeError> {
        if device == SERVER_DEVICE {
            return Err(ProviderChangeError::ServerDevice);
        }
        if !self
            .parts
            .runners
            .machines()
            .iter()
            .any(|known| known == device)
        {
            return Err(ProviderChangeError::UnknownDevice(device.to_owned()));
        }
        Ok(())
    }

    /// Sends a request about instance `id` to the runner `device`, its refusal said as a
    /// change's.
    async fn forward(
        &self,
        device: &str,
        id: &str,
        verb: Verb,
        route: &str,
        body: Option<Value>,
    ) -> Result<Value, ProviderChangeError> {
        match self
            .parts
            .runners
            .api()
            .call(device, verb, route, body)
            .await
        {
            Ok(answer) => Ok(answer),
            Err(RunnerError::Unknown(_)) => {
                Err(ProviderChangeError::UnknownDevice(device.to_owned()))
            }
            Err(RunnerError::Refused(why)) => {
                Err(self.why_refused(device, id, why, verb == Verb::Post).await)
            }
            Err(other) => Err(ProviderChangeError::Runner(other.to_string())),
        }
    }

    /// The runner's answer as the instance it holds now, after reading its accounts again.
    async fn answered(
        &self,
        device: &str,
        answer: Value,
    ) -> Result<ProviderInstance, ProviderChangeError> {
        let changed = instance_of(device, answer).ok_or_else(|| {
            ProviderChangeError::Runner(format!(
                "The runner on {device} answered with something that isn't a provider."
            ))
        })?;
        self.invalidate_runner_cache();
        if let Err(error) = self.parts.runners.refresh_accounts(device).await {
            tracing::debug!(%device, %error, "a runner's accounts could not be read after a change");
        }
        Ok(changed)
    }

    /// Why the runner on `device` refused a change to `id` (or, `adding`, a new one): its
    /// instances, read again, say whether it has one of that id (a runner says only its words,
    /// not its status).
    async fn why_refused(
        &self,
        device: &str,
        id: &str,
        why: String,
        adding: bool,
    ) -> ProviderChangeError {
        match self.listed(device).await {
            Some(_) if adding => ProviderChangeError::Invalid(why),
            Some(listed) if listed.iter().any(|instance| instance.id == id) => {
                ProviderChangeError::Invalid(why)
            }
            Some(_) => ProviderChangeError::UnknownInstance {
                device: device.to_owned(),
                id: id.to_owned(),
            },
            None => ProviderChangeError::Runner(format!(
                "The runner on {device} doesn't change providers ({why})."
            )),
        }
    }

    /// The server's own agent accounts, less the ones the person removed, each with what the
    /// Claude probe found for it.
    async fn server_instances(&self) -> Vec<ProviderInstance> {
        let removed: Vec<String> = match self.parts.settings.removed_agent_accounts().await {
            Ok(list) => list,
            Err(error) => {
                tracing::warn!(%error, "the removed agent accounts could not be read");
                Vec::new()
            }
        };
        let accounts: Vec<&AgentAccount> = self
            .parts
            .accounts
            .iter()
            .filter(|account| !removed.contains(&account.id))
            .collect();
        let server_pool = match self.parts.pools.get(SERVER_CLAUDE_POOL_ID).await {
            Ok(stored) => stored.map(|s| s.policy),
            Err(error) => {
                tracing::warn!(%error, "server-claude pool policy could not be read");
                None
            }
        };
        let health = join_all(accounts.iter().map(|account| self.health_of(account))).await;
        let mut instances: Vec<ProviderInstance> = accounts
            .into_iter()
            .zip(health)
            .zip(0_i64..)
            .map(|((account, health), default_order)| {
                let member = server_pool.as_ref().and_then(|policy| {
                    policy
                        .members
                        .iter()
                        .find(|m| m.device == SERVER_DEVICE && m.instance_id.as_str() == account.id)
                });
                let (enabled, order, groups, groups_only, opt_in) = match member {
                    Some(m) => (
                        m.enabled,
                        Some(m.order),
                        m.groups.clone(),
                        m.groups_only,
                        m.opt_in,
                    ),
                    None => (true, Some(default_order), Vec::new(), false, false),
                };
                ProviderInstance {
                    id: account.id.clone(),
                    driver: ProviderDriver::Claude,
                    continuation_family: "claude".to_owned(),
                    device: SERVER_DEVICE.to_owned(),
                    label: account.id.clone(),
                    initials: initials(&account.id),
                    accent: None,
                    enabled,
                    order,
                    groups,
                    groups_only,
                    opt_in,
                    used_5h: None,
                    used_7d: None,
                    limited_until: None,
                    limited_why: None,
                    health,
                    source: ProviderSource::Server,
                    config: BTreeMap::new(),
                    secrets: BTreeMap::new(),
                    env: Vec::new(),
                    modes: Vec::new(),
                    registry: None,
                    models: Vec::new(),
                    available: None,
                    why: None,
                    mode_choices: Vec::new(),
                }
            })
            .collect();
        instances.sort_by(|a, b| {
            a.order
                .unwrap_or(i64::MAX)
                .cmp(&b.order.unwrap_or(i64::MAX))
                .then_with(|| a.id.cmp(&b.id))
        });
        instances
    }

    fn enrich_instances(
        &self,
        instances: &mut [ProviderInstance],
        policies: &[PoolPolicy],
        usage_rows: &[AccountUse],
    ) {
        let now = self.parts.clock.now();
        for inst in instances {
            if inst.continuation_family.is_empty() {
                inst.continuation_family = fallback_continuation_family(&inst.driver, &inst.id);
            }
            if let Some(usage) = freshest_usage(usage_rows, &inst.device, &inst.id) {
                let (five_hour, _) = window(usage.used5h, usage.resets5h, now);
                let (seven_day, _) = window(usage.used7d, usage.resets7d, now);
                if inst.used_5h.is_none() {
                    inst.used_5h = five_hour;
                }
                if inst.used_7d.is_none() {
                    inst.used_7d = seven_day;
                }
                if inst.limited_until.is_none() && usage.limited(now) {
                    inst.limited_until = usage.limited_until.map(timestamp_to_api);
                }
            }
            if let Some(limit) =
                self.parts
                    .live_pools
                    .active_limit(policies, &inst.device, &inst.id, now)
            {
                inst.limited_until = Some(timestamp_to_api(limit.until));
                inst.limited_why = Some(limit.why);
            }
        }
    }

    /// What the Claude probe found for `account`: kept when fresh, else looked at again (the
    /// list waits [`PROBE_WAIT`] at most for it); unknown when nothing has been found yet.
    async fn health_of(&self, account: &AgentAccount) -> ProviderHealth {
        let now = self.parts.clock.now();
        if let Some(fresh) = self
            .kept(&account.id)
            .filter(|probed| now.duration_since(probed.at) < HEALTH_FRESH)
        {
            return health_from(&fresh);
        }
        let started = self
            .probing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(account.id.clone());
        if started {
            let service = self.clone();
            let account = account.clone();
            let probe = tokio::spawn(async move {
                let request = ClaudeProbeRequest {
                    binary_path: None,
                    config_dir: account.config_dir.clone(),
                };
                if let Some(status) = service.parts.probe.probe(&request).await {
                    let at = service.parts.clock.now();
                    service
                        .health
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(account.id.clone(), Probed { status, at });
                }
                service
                    .probing
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&account.id);
            });
            drop(tokio::time::timeout(PROBE_WAIT, probe).await);
        }
        self.kept(&account.id)
            .map_or_else(ProviderHealth::default, |probed| health_from(&probed))
    }

    /// What the probe last found for the account `id`.
    fn kept(&self, id: &str) -> Option<Probed> {
        self.health
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    /// Every runner's instances, runners by name, and the names of the ones that didn't
    /// answer. Cached for [`RUNNER_PROVIDERS_FRESH`] keyed on the sorted runner list and
    /// invalidated on mutations.
    async fn runner_instances(&self, allow_cache: bool) -> (Vec<ProviderInstance>, Vec<String>) {
        let mut machines = self.parts.runners.machines();
        machines.sort();
        machines.dedup();
        let now = self.parts.clock.now();
        if allow_cache
            && let Some(cached) = self
                .runner_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .filter(|entry| {
                    entry.machines == machines
                        && now.duration_since(entry.at) >= SignedDuration::ZERO
                        && now.duration_since(entry.at) < RUNNER_PROVIDERS_FRESH
                })
        {
            return (cached.instances.clone(), cached.unreachable.clone());
        }
        let lists = join_all(machines.iter().map(|machine| self.listed(machine))).await;
        let mut instances = Vec::new();
        let mut unreachable = Vec::new();
        for (machine, listed) in machines.iter().cloned().zip(lists) {
            match listed {
                Some(listed) => instances.extend(listed),
                None => unreachable.push(machine),
            }
        }
        *self
            .runner_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(CachedRunnerInstances {
            machines,
            at: now,
            instances: instances.clone(),
            unreachable: unreachable.clone(),
        });
        (instances, unreachable)
    }

    /// `machine`'s instances as its runner lists them, within [`RUNNER_WAIT`]; `None` when it
    /// doesn't answer, or answers with something that isn't a list of them.
    async fn listed(&self, machine: &str) -> Option<Vec<ProviderInstance>> {
        let asked = self
            .parts
            .runners
            .api()
            .call(machine, Verb::Get, "/providers", None);
        let answer = match tokio::time::timeout(RUNNER_WAIT, asked).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(error)) => {
                tracing::debug!(%machine, %error, "a runner's providers could not be read");
                return None;
            }
            Err(_) => {
                tracing::debug!(%machine, "a runner's providers took too long");
                return None;
            }
        };
        let listed: RunnerProviders = match serde_json::from_value(answer) {
            Ok(listed) => listed,
            Err(error) => {
                tracing::debug!(%machine, %error, "a runner's providers don't read");
                return None;
            }
        };
        Some(
            listed
                .instances
                .into_iter()
                .map(|instance| on_runner(machine, instance))
                .collect(),
        )
    }
}

/// The drivers this server knows, as the apps render them: every field of their forms.
#[must_use]
pub fn descriptors() -> Vec<ProviderDescriptor> {
    DRIVERS
        .iter()
        .map(|driver| ProviderDescriptor {
            driver: ProviderDriver::from(driver.kind.as_str()),
            label: driver.label.to_owned(),
            multi_instance: driver.multi_instance,
            model_prefixes: driver
                .model_prefixes
                .iter()
                .map(|&prefix| prefix.to_owned())
                .collect(),
            description: driver.description.to_owned(),
            featured: driver.featured,
            fields: driver.fields.iter().map(field_of).collect(),
            env: driver.env,
            modes: driver
                .modes
                .iter()
                .map(|mode| AccessMode::from(mode.word()))
                .collect(),
        })
        .collect()
}

/// A driver's field as the wire carries it.
fn field_of(field: &FieldSpec) -> ProviderField {
    ProviderField {
        key: field.key.to_owned(),
        title: field.title.to_owned(),
        help: field.help.to_owned(),
        placeholder: field.placeholder.map(str::to_owned),
        control: FieldControl::from(field.control.word()),
        options: match field.control {
            Control::Select(choices) => choices
                .iter()
                .map(|choice| Choice {
                    value: choice.value.to_owned(),
                    label: choice.label.to_owned(),
                })
                .collect(),
            _ => Vec::new(),
        },
        scope: opensecond_api::providers::FieldScope::from(field.scope.word()),
        required: field.required,
        visible_when: field.visible_when.map(|when| VisibleWhen {
            key: when.key.to_owned(),
            any_of: when.any_of.iter().map(|&v| v.to_owned()).collect(),
        }),
    }
}

/// `instance` as one of `machine`'s runner's: the device is the name the server reaches the
/// runner by, whatever the runner wrote.
fn fallback_continuation_family(driver: &ProviderDriver, id: &str) -> String {
    if let Ok(parsed_id) = InstanceId::new(id) {
        let record = ProviderRecord::new(parsed_id, DriverKind::from(driver.as_str()), id);
        return continuation_family(&record);
    }
    match DriverKind::from(driver.as_str()) {
        DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
        DriverKind::Codex => "codex:~/.codex".to_owned(),
        DriverKind::OpenCode => "opencode:local".to_owned(),
        DriverKind::Acp => format!("acp:{id}"),
        DriverKind::Other(w) => format!("{w}:{id}"),
    }
}

fn on_runner(machine: &str, mut instance: ProviderInstance) -> ProviderInstance {
    machine.clone_into(&mut instance.device);
    instance.source = ProviderSource::Runner;
    if instance.continuation_family.is_empty() {
        instance.continuation_family = fallback_continuation_family(&instance.driver, &instance.id);
    }
    instance
}

/// A runner's answer to a change as the instance it changed, if it is one.
fn instance_of(machine: &str, answer: Value) -> Option<ProviderInstance> {
    serde_json::from_value(answer)
        .ok()
        .map(|instance| on_runner(machine, instance))
}

/// No instance `id` on `device`.
fn unknown(device: &str, id: &str) -> ProviderChangeError {
    ProviderChangeError::UnknownInstance {
        device: device.to_owned(),
        id: id.to_owned(),
    }
}

/// An instance id made from `label`: lower case, each character but a letter or digit a `-`,
/// trimmed of them; `_2`, `_3` and on when one of `taken` has it. `None` for a label with no
/// letter or digit.
#[must_use]
pub fn derive_id(label: &str, taken: &[&str]) -> Option<InstanceId> {
    let made: String = label
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let base = made.trim_matches('-');
    if base.is_empty() {
        return None;
    }
    let fit = |suffix: &str| -> String {
        let room = 64 - suffix.len();
        let head: String = base.chars().take(room).collect();
        format!("{}{suffix}", head.trim_end_matches('-'))
    };
    let first = fit("");
    if !taken.contains(&first.as_str()) {
        return InstanceId::new(first).ok();
    }
    // One of the first `taken.len() + 1` suffixes is always free.
    (2..=taken.len() + 2)
        .map(|n| fit(&format!("_{n}")))
        .find(|candidate| !taken.contains(&candidate.as_str()))
        .and_then(|candidate| InstanceId::new(candidate).ok())
}

/// Whether `write` keeps the rules an instance's runner applies that the server can check
/// without the instance (a label 1 to 60 characters once trimmed, an accent `#rrggbb` or empty,
/// variable names the rules take, known modes), so a write that breaks them never reaches it.
fn check_write(id: &InstanceId, write: &ProviderWrite) -> Result<(), ProviderChangeError> {
    let invalid = |why: String| ProviderChangeError::Invalid(why);
    let mut scratch = ProviderRecord::new(id.clone(), DriverKind::Claude, id.as_str());
    scratch
        .apply(&opensecond_core::providers::ProviderPatch {
            enabled: write.enabled,
            label: write.label.clone(),
            accent: write.accent.clone(),
            order: write.order,
            groups: write.groups.clone(),
            groups_only: write.groups_only,
            opt_in: write.opt_in,
        })
        .map_err(|error| invalid(format!("{error}.")))?;
    for variable in write.env.iter().flatten() {
        if let Some(refusal) = opensecond_core::providers::secrets::env_refusal(&variable.name) {
            return Err(invalid(format!("{refusal}.")));
        }
    }
    if let Some(mode) = write
        .modes
        .iter()
        .flatten()
        .find(|mode| RuntimeMode::parse(mode.as_str()).is_none())
    {
        return Err(invalid(format!("{} is not an access mode.", mode.as_str())));
    }
    Ok(())
}

/// Parameters shared between Proof gating and the runner install/update call.
struct RegistryMutationContext<'a> {
    device: &'a str,
    agent: &'a AcpRegistryAgent,
    target_version: &'a str,
    dist_kind: RegistryDistributionKind,
    sandbox_core: CoreSandboxMode,
    allow_unverified: bool,
    allow_package_managers: bool,
    summary: String,
    approval_id: Option<opensecond_api::ids::ApprovalId>,
}

/// Validates agent id and optional version string.
fn validate_agent_and_version(
    agent_id: &str,
    version: Option<&str>,
) -> Result<(), ProviderChangeError> {
    if !valid_agent_id(agent_id) {
        return Err(ProviderChangeError::Invalid(format!(
            "Invalid ACP registry agent id {agent_id}."
        )));
    }
    if let Some(ver) = version
        && !valid_version(ver)
    {
        return Err(ProviderChangeError::Invalid(format!(
            "Invalid ACP registry version {ver}."
        )));
    }
    Ok(())
}

/// Validates explicit label/accent before hitting the runner catalog.
fn validate_pre_install_meta(
    given_id: Option<&InstanceId>,
    agent_id: &str,
    label: Option<&str>,
    accent: Option<&str>,
) -> Result<(), ProviderChangeError> {
    if let Some(given_label) = label {
        let scratch_id = given_id
            .cloned()
            .or_else(|| derive_id(given_label, &[]))
            .or_else(|| derive_id(agent_id, &[]))
            .ok_or_else(|| {
                ProviderChangeError::Invalid("Not a label an id can be made from.".to_owned())
            })?;
        check_registry_meta(&scratch_id, given_label, accent)?;
    } else if let Some(accent) = accent {
        let scratch_id = given_id
            .cloned()
            .or_else(|| derive_id(agent_id, &[]))
            .ok_or_else(|| {
                ProviderChangeError::Invalid("Not an id an instance can have.".to_owned())
            })?;
        check_registry_meta(&scratch_id, scratch_id.as_str(), Some(accent))?;
    }
    Ok(())
}

/// Resolves and validates the final display label once the catalog entry is loaded.
fn resolved_install_label(
    agent: &AcpRegistryAgent,
    given: Option<&str>,
    accent: Option<&str>,
) -> Result<String, ProviderChangeError> {
    let label = match given {
        Some(text) => text.trim().to_owned(),
        None => default_registry_label(agent),
    };
    let scratch_id = derive_id(&label, &[])
        .or_else(|| derive_id(&agent.id, &[]))
        .ok_or_else(|| {
            ProviderChangeError::Invalid("Not a label an id can be made from.".to_owned())
        })?;
    check_registry_meta(&scratch_id, &label, accent)?;
    Ok(label)
}

/// Validates optional label and accent against provider rules via [`check_write`].
fn check_registry_meta(
    id: &InstanceId,
    label: &str,
    accent: Option<&str>,
) -> Result<(), ProviderChangeError> {
    check_write(
        id,
        &ProviderWrite {
            label: Some(label.to_owned()),
            accent: accent.map(str::to_owned),
            ..ProviderWrite::default()
        },
    )
}

/// Builds the runner-side `/acp-registry?...` path + query string.
fn acp_registry_route(query: &AcpRegistryQuery) -> String {
    let mut pairs = form_urlencoded::Serializer::new(String::new());
    if let Some(q) = query.q.as_deref() {
        pairs.append_pair("q", q);
    }
    if let Some(limit) = query.limit {
        pairs.append_pair("limit", &limit.to_string());
    }
    if query.refresh {
        pairs.append_pair("refresh", "true");
    }
    let encoded = pairs.finish();
    if encoded.is_empty() {
        "/acp-registry".to_owned()
    } else {
        format!("/acp-registry?{encoded}")
    }
}

/// Validates and converts an optional API [`ApiSandboxMode`] into API + core variants.
fn parse_sandbox(
    mode: Option<&ApiSandboxMode>,
) -> Result<(ApiSandboxMode, CoreSandboxMode), ProviderChangeError> {
    match mode {
        None => Ok((ApiSandboxMode::Auto, CoreSandboxMode::Auto)),
        Some(api_mode) => {
            let core_mode = CoreSandboxMode::parse(api_mode.as_str()).ok_or_else(|| {
                ProviderChangeError::Invalid(format!(
                    "{} is not a sandbox mode.",
                    api_mode.as_str()
                ))
            })?;
            Ok((api_mode.clone(), core_mode))
        }
    }
}

/// Enforces unverified-binary, package-manager, and env-denylist policy rules before Proof.
fn validate_registry_policy(
    agent: &AcpRegistryAgent,
    allow_unverified: bool,
    allow_package_managers: bool,
) -> Result<RegistryDistributionKind, ProviderChangeError> {
    let dist_kind =
        RegistryDistributionKind::parse(agent.distribution.as_str()).ok_or_else(|| {
            ProviderChangeError::Invalid(format!(
                "Unsupported ACP registry distribution {}.",
                agent.distribution.as_str()
            ))
        })?;
    if dist_kind == RegistryDistributionKind::Binary && agent.sha256.is_none() && !allow_unverified
    {
        return Err(ProviderChangeError::Invalid(
            "This binary distribution has no SHA-256 checksum; set allowUnverified to opt in."
                .to_owned(),
        ));
    }
    if matches!(
        dist_kind,
        RegistryDistributionKind::Npx | RegistryDistributionKind::Uvx
    ) && !allow_package_managers
    {
        return Err(ProviderChangeError::Invalid(format!(
            "Package manager distribution ({}) requires allowPackageManagers opt-in.",
            dist_kind.as_str()
        )));
    }
    for name in &agent.env_names {
        if let Some(refusal) = opensecond_core::providers::secrets::env_refusal(name) {
            return Err(ProviderChangeError::Invalid(format!("{refusal}.")));
        }
    }
    Ok(dist_kind)
}

/// Picks a 1..=60 char fallback label when `req.label` is omitted.
fn default_registry_label(agent: &AcpRegistryAgent) -> String {
    let candidate: String = agent.name.trim().chars().take(60).collect();
    if candidate.is_empty() {
        agent.id.chars().take(60).collect()
    } else {
        candidate
    }
}

/// Builds the Proof target string `{device}:{agent_id}@{version}`.
fn registry_approval_target(device: &str, agent_id: &str, version: &str) -> String {
    format!("{device}:{agent_id}@{version}")
}

/// Fits a summary line within Proof's `SUMMARY_MAX` limit.
fn fit_approval_summary(summary: String) -> String {
    if summary.chars().count() <= SUMMARY_MAX {
        summary
    } else {
        summary.chars().take(SUMMARY_MAX).collect()
    }
}

/// Either creates a pending owner-only `install_agent` Proof request (`Some(Approval)`) or
/// verifies and consumes `approval_id` once (`None`).
async fn gate_registry_approval(
    approvals: &ApprovalService,
    device: &str,
    agent_id: &str,
    target: &str,
    summary: &str,
    canonical_text: &str,
    approval_id: Option<opensecond_core::ApprovalId>,
) -> Result<Option<Approval>, ProviderChangeError> {
    let Some(aid) = approval_id else {
        let asked = approvals
            .request(
                &AgentId::MAIN,
                &StepAsk {
                    kind: ActionKind::InstallAgent,
                    target: target.to_owned(),
                    summary: summary.to_owned(),
                    text: Some(canonical_text.to_owned()),
                    files: Vec::new(),
                    amount_cents: None,
                    task: None,
                    in_guest_room: false,
                },
            )
            .await
            .map_err(|error| approval_to_provider_err(&error))?;
        return match asked {
            Asked::Waiting(requested) => {
                let shown = approvals
                    .show(&requested.request)
                    .await
                    .map_err(|error| approval_to_provider_err(&error))?;
                Ok(Some(shown))
            }
            Asked::NotNeeded(_) | Asked::TrustedRequest { .. } => {
                Err(ProviderChangeError::Forbidden(
                    "Installing an agent requires owner Proof approval.".to_owned(),
                ))
            }
        };
    };

    let existing = match approvals.status(&AgentId::MAIN, aid).await {
        Ok(row) => row,
        Err(ApprovalError::NotFound) => {
            return Err(ProviderChangeError::Forbidden(
                "No such install approval.".to_owned(),
            ));
        }
        Err(error) => return Err(approval_to_provider_err(&error)),
    };
    if existing.kind != ActionKind::InstallAgent || existing.target != target {
        return Err(ProviderChangeError::Forbidden(
            "Install approval does not match this device, agent, or version.".to_owned(),
        ));
    }
    let outcome = match approvals
        .use_for_step(
            &AgentId::MAIN,
            aid,
            &StepUse {
                text: Some(canonical_text.to_owned()),
                files: Vec::new(),
                by: format!("install_agent:{device}:{agent_id}"),
            },
        )
        .await
    {
        Ok(outcome) => outcome,
        Err(ApprovalError::NotFound) => {
            return Err(ProviderChangeError::Forbidden(
                "No such install approval.".to_owned(),
            ));
        }
        Err(error) => return Err(approval_to_provider_err(&error)),
    };
    match outcome {
        UseOutcome::Used(_) => Ok(None),
        UseOutcome::Refused(why) => Err(ProviderChangeError::Forbidden(why)),
    }
}

/// Maps an [`ApprovalError`] during `install_agent` Proof gating to [`ProviderChangeError`].
fn approval_to_provider_err(error: &ApprovalError) -> ProviderChangeError {
    match error {
        ApprovalError::Invalid(_)
        | ApprovalError::File(_)
        | ApprovalError::Malformed(_)
        | ApprovalError::OverCap(_) => ProviderChangeError::Invalid(error.to_string()),
        ApprovalError::NotFound
        | ApprovalError::NoAgent(_)
        | ApprovalError::Disabled(_)
        | ApprovalError::Unproven(_)
        | ApprovalError::NotYours(_)
        | ApprovalError::Mismatch
        | ApprovalError::Closed
        | ApprovalError::Gone => ProviderChangeError::Forbidden(error.to_string()),
        _ => ProviderChangeError::Runner(error.to_string()),
    }
}

/// What the Claude probe found, as an instance's health.
fn health_from(probed: &Probed) -> ProviderHealth {
    let status = &probed.status;
    let installed = match &status.state {
        ClaudeCliState::NotInstalled => false,
        ClaudeCliState::Error => status.binary_path.is_some() || status.version.is_some(),
        _ => true,
    };
    let auth = if status.logged_in {
        ProviderAuth::Authenticated
    } else if matches!(status.state, ClaudeCliState::InstalledNotLoggedIn) {
        ProviderAuth::Unauthenticated
    } else {
        ProviderAuth::Unknown
    };
    let auth_detail = if status.logged_in {
        status
            .subscription
            .clone()
            .or_else(|| status.auth_method.clone())
    } else if auth == ProviderAuth::Unauthenticated {
        status.detail.clone()
    } else {
        None
    };
    let error = match &status.state {
        ClaudeCliState::Error => Some(
            status
                .detail
                .clone()
                .unwrap_or_else(|| "The Claude Code check failed.".to_owned()),
        ),
        ClaudeCliState::NotInstalled => Some(
            status
                .detail
                .clone()
                .unwrap_or_else(|| "Claude Code isn't installed on the server.".to_owned()),
        ),
        _ => None,
    };
    ProviderHealth {
        installed,
        version: status.version.clone(),
        auth,
        auth_detail,
        checked_at: Some(timestamp_to_api(probed.at)),
        error,
    }
}

fn is_ollama_instance(instance: &ProviderInstance, driver: &DriverKind) -> bool {
    *driver == DriverKind::Http
        && matches!(
            instance.config.get("endpoint"),
            Some(ConfigValue::Text(endpoint)) if endpoint == "ollama"
        )
}

fn enrich_catalog_with(
    instance: &mut ProviderInstance,
    driver: &DriverKind,
    claude: &[String],
    acp_ids: &[String],
    policy: ModePolicy,
    models_down: Option<String>,
) {
    let described: Vec<ModelDescriptor> = match driver {
        DriverKind::Http if is_ollama_instance(instance, driver) => Vec::new(),
        DriverKind::Claude | DriverKind::Http => claude
            .iter()
            .enumerate()
            .map(|(at, id)| models::describe(driver, id, &[], at == 0))
            .collect(),
        DriverKind::Acp => models::acp_models(acp_ids)
            .iter()
            .enumerate()
            .map(|(at, (id, levels))| models::describe(driver, id, levels, at == 0))
            .collect(),
        DriverKind::Codex => configured_or_default_models(instance, driver, CODEX_DEFAULT_MODELS),
        DriverKind::OpenCode => {
            configured_or_default_models(instance, driver, OPENCODE_DEFAULT_MODELS)
        }
        DriverKind::Other(_) => Vec::new(),
    };
    let driver_modes: Vec<RuntimeMode> =
        descriptor(driver).map_or_else(Vec::new, |d| d.modes.to_vec());
    let instance_modes: Vec<RuntimeMode> = instance
        .modes
        .iter()
        .filter_map(|m| RuntimeMode::parse(m.as_str()))
        .collect();
    instance.mode_choices = driver_modes
        .iter()
        .map(|&mode| {
            let refused = policy
                .check(ModeScope::Room, mode, &driver_modes, &instance_modes)
                .err();
            ModeChoice {
                mode: AccessMode::from(mode.word()),
                label: mode.label().to_owned(),
                allowed: refused.is_none(),
                reason: refused.map(|why| why.to_string()),
            }
        })
        .collect();
    let no_models = described.is_empty() && instance.models.is_empty();
    let why = why_unavailable(instance, no_models, models_down);
    instance.available = Some(why.is_none());
    instance.why = why;
    if !described.is_empty() || instance.models.is_empty() {
        instance.models = described.iter().map(model_to_wire).collect();
    }
}

fn why_unavailable(
    instance: &ProviderInstance,
    no_models: bool,
    models_down: Option<String>,
) -> Option<String> {
    let health = &instance.health;
    if health.checked_at.is_some() && !health.installed {
        return Some(
            health
                .error
                .clone()
                .unwrap_or_else(|| format!("It isn't installed on {}.", instance.device)),
        );
    }
    if health.auth == ProviderAuth::Unauthenticated {
        return Some(health.auth_detail.as_ref().map_or_else(
            || "It isn't signed in.".to_owned(),
            |detail| format!("It isn't signed in: {detail}"),
        ));
    }
    if no_models {
        return Some("It offers no models yet.".to_owned());
    }
    models_down
}

fn model_to_wire(model: &ModelDescriptor) -> PickerModel {
    PickerModel {
        id: model.id.clone(),
        name: model.name.clone(),
        short_name: model.short_name.clone(),
        is_default: model.is_default,
        options: model.options.iter().map(option_to_wire).collect(),
    }
}

fn option_to_wire(option: &OptionDescriptor) -> ModelOptionSpec {
    match option {
        OptionDescriptor::Select {
            id,
            label,
            choices,
            default,
            role,
        } => ModelOptionSpec {
            kind: OptionKind::Select,
            id: id.clone(),
            label: label.clone(),
            role: role.map(|role| match role {
                models::OptionRole::Reasoning => OptionRole::Reasoning,
            }),
            choices: choices
                .iter()
                .map(|c| Choice {
                    value: c.value.clone(),
                    label: c.label.clone(),
                })
                .collect(),
            default: default.clone(),
        },
        OptionDescriptor::Boolean { id, label, default } => ModelOptionSpec {
            kind: OptionKind::Boolean,
            id: id.clone(),
            label: label.clone(),
            role: None,
            choices: Vec::new(),
            default: Some(default.to_string()),
        },
    }
}

fn configured_or_default_models(
    instance: &ProviderInstance,
    driver: &DriverKind,
    defaults: &[&str],
) -> Vec<ModelDescriptor> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(ConfigValue::List(listed)) = instance.config.get("models") {
        for id in listed {
            let trimmed = id.trim();
            if !trimmed.is_empty() && !ids.iter().any(|existing| existing == trimmed) {
                ids.push(trimmed.to_owned());
            }
        }
    }
    if ids.is_empty() {
        ids.extend(defaults.iter().map(|&id| id.to_owned()));
    }
    ids.iter()
        .enumerate()
        .map(|(at, id)| models::describe(driver, id, &[], at == 0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: ClaudeCliState, logged_in: bool) -> ClaudeCliStatus {
        ClaudeCliStatus {
            state,
            binary_path: Some("/usr/bin/claude".to_owned()),
            version: Some("2.1.341".to_owned()),
            logged_in,
            auth_method: Some("claude.ai".to_owned()),
            subscription: Some("Claude Max".to_owned()),
            email: Some("someone@example.com".to_owned()),
            org_name: None,
            config_dir: None,
            detail: Some("Run claude login.".to_owned()),
        }
    }

    fn probed(status: ClaudeCliStatus) -> Probed {
        Probed {
            status,
            at: "2026-12-10T10:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn acp_models_route_by_the_agent_s_list_then_the_family() {
        let extra = vec!["qwen-coder".to_owned()];
        assert!(runs_on_acp("gemini-pro-orchestrator-neon", &[]));
        assert!(runs_on_acp("gemini-4-neon-high", &[]));
        assert!(runs_on_acp("qwen-coder", &extra));
        assert!(!runs_on_acp("qwen-coder", &[]));
        assert!(!runs_on_acp("claude-opus-5-5[1m]", &extra));
        assert!(!runs_on_acp("a-model", &[]));
    }

    #[test]
    fn the_probe_s_findings_read_as_health_without_the_login_s_email() {
        let signed_in = health_from(&probed(status(ClaudeCliState::Ready, true)));
        assert!(signed_in.installed);
        assert_eq!(signed_in.auth, ProviderAuth::Authenticated);
        assert_eq!(signed_in.auth_detail.as_deref(), Some("Claude Max"));
        assert_eq!(signed_in.version.as_deref(), Some("2.1.341"));
        assert!(signed_in.checked_at.is_some() && signed_in.error.is_none());
        let wire = serde_json::to_string(&signed_in).unwrap();
        assert!(!wire.contains("example.com"), "{wire}");

        let out = health_from(&probed(status(ClaudeCliState::InstalledNotLoggedIn, false)));
        assert_eq!(out.auth, ProviderAuth::Unauthenticated);
        assert_eq!(out.auth_detail.as_deref(), Some("Run claude login."));

        let mut missing = status(ClaudeCliState::NotInstalled, false);
        missing.binary_path = None;
        missing.version = None;
        let missing = health_from(&probed(missing));
        assert!(!missing.installed);
        assert_eq!(missing.auth, ProviderAuth::Unknown);
        assert!(missing.error.is_some());
    }

    #[test]
    fn a_patch_that_breaks_the_runner_s_rules_is_refused_here() {
        let id = InstanceId::new("dev4").unwrap();
        let patch = |label: Option<&str>, accent: Option<&str>| ProviderPatch {
            enabled: Some(false),
            label: label.map(str::to_owned),
            accent: accent.map(str::to_owned),
            ..ProviderPatch::default()
        };
        let check = |p: ProviderPatch| {
            check_write(
                &id,
                &ProviderWrite {
                    enabled: p.enabled,
                    label: p.label,
                    accent: p.accent,
                    order: p.order,
                    groups: p.groups,
                    groups_only: p.groups_only,
                    opt_in: p.opt_in,
                    ..ProviderWrite::default()
                },
            )
        };
        assert!(check(patch(Some("Team Max 4"), Some("#C2410C"))).is_ok());
        assert!(check(patch(None, Some(""))).is_ok());
        assert!(matches!(
            check(patch(Some("   "), None)),
            Err(ProviderChangeError::Invalid(_))
        ));
        assert!(matches!(
            check(patch(None, Some("orange"))),
            Err(ProviderChangeError::Invalid(_))
        ));
    }

    #[test]
    fn a_write_with_a_denied_variable_or_an_unknown_mode_is_refused_here() {
        let id = InstanceId::new("dsh").unwrap();
        let env = |name: &str| ProviderWrite {
            env: Some(vec![opensecond_api::providers::EnvWrite {
                name: name.to_owned(),
                value: Some("x".to_owned()),
                sensitive: false,
            }]),
            ..ProviderWrite::default()
        };
        for denied in ["LD_PRELOAD", "path", "OPENSECOND_TOKEN", "1X"] {
            assert!(
                matches!(
                    check_write(&id, &env(denied)),
                    Err(ProviderChangeError::Invalid(_))
                ),
                "{denied}"
            );
        }
        assert!(check_write(&id, &env("OPENAI_API_KEY")).is_ok());
        let modes = ProviderWrite {
            modes: Some(vec![AccessMode::from("root")]),
            ..ProviderWrite::default()
        };
        assert!(matches!(
            check_write(&id, &modes),
            Err(ProviderChangeError::Invalid(_))
        ));
    }

    #[test]
    fn ids_are_made_from_labels_and_never_taken_twice() {
        let id = |label: &str, taken: &[&str]| derive_id(label, taken).map(|i| i.to_string());
        assert_eq!(id("Dev shell", &[]).as_deref(), Some("dev-shell"));
        assert_eq!(id("  Team (Max) 4! ", &[]).as_deref(), Some("team--max--4"));
        assert_eq!(
            id("Dev shell", &["dev-shell"]).as_deref(),
            Some("dev-shell_2")
        );
        assert_eq!(
            id("Dev shell", &["dev-shell", "dev-shell_2"]).as_deref(),
            Some("dev-shell_3")
        );
        assert_eq!(id("!!!", &[]), None);
        let long = "a".repeat(80);
        let made = id(&long, &[&"a".repeat(64)]).unwrap();
        assert_eq!(made.len(), 64);
        assert!(made.ends_with("_2"));
    }

    #[test]
    fn the_descriptors_are_the_core_s_drivers() {
        let listed = descriptors();
        assert_eq!(
            listed.iter().map(|d| d.driver.as_str()).collect::<Vec<_>>(),
            ["claude", "codex", "opencode", "acp", "http"]
        );
        assert_eq!(listed[3].model_prefixes, ["gemini-"]);
    }

    #[test]
    fn options_read_as_the_picker_renders_them() {
        let m = models::describe(&DriverKind::Claude, "claude-opus-5-5", &[], true);
        let wire = serde_json::to_value(model_to_wire(&m)).unwrap();
        assert_eq!(wire["shortName"], "Opus 5.5");
        assert_eq!(wire["isDefault"], true);
        assert_eq!(wire["options"][0]["id"], "effort");
        assert_eq!(wire["options"][0]["label"], "Effort");
        assert_eq!(wire["options"][0]["role"], "reasoning");
        assert_eq!(wire["options"][0]["default"], "high");
        assert_eq!(wire["options"][0]["choices"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn codex_and_opencode_models_fall_back_from_config() {
        let mut inst = ProviderInstance {
            id: "codex-work".to_owned(),
            driver: ProviderDriver::Codex,
            continuation_family: String::new(),
            device: "pc".to_owned(),
            label: "codex-work".to_owned(),
            initials: "CW".to_owned(),
            accent: None,
            enabled: true,
            order: None,
            groups: Vec::new(),
            groups_only: false,
            opt_in: false,
            used_5h: None,
            used_7d: None,
            limited_until: None,
            limited_why: None,
            health: ProviderHealth::default(),
            source: ProviderSource::Runner,
            config: BTreeMap::new(),
            secrets: BTreeMap::new(),
            env: Vec::new(),
            modes: Vec::new(),
            registry: None,
            models: Vec::new(),
            available: None,
            why: None,
            mode_choices: Vec::new(),
        };
        let codex_models =
            configured_or_default_models(&inst, &DriverKind::Codex, CODEX_DEFAULT_MODELS);
        let codex_ids: Vec<&str> = codex_models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(codex_ids, ["gpt-5.4", "gpt-5.4-mini", "o3"]);
        assert!(codex_models[0].is_default);
        assert!(
            codex_models[0].options.iter().any(
                |o| matches!(o, OptionDescriptor::Select { id, .. } if id == models::REASONING)
            )
        );

        inst.driver = ProviderDriver::OpenCode;
        let default_opencode =
            configured_or_default_models(&inst, &DriverKind::OpenCode, OPENCODE_DEFAULT_MODELS);
        assert_eq!(default_opencode.len(), 1);
        assert_eq!(default_opencode[0].id, "opencode/default");

        inst.config.insert(
            "models".to_owned(),
            ConfigValue::List(vec!["anthropic/claude-sonnet-4".to_owned()]),
        );
        let custom_models =
            configured_or_default_models(&inst, &DriverKind::OpenCode, OPENCODE_DEFAULT_MODELS);
        assert_eq!(custom_models.len(), 1);
        assert_eq!(custom_models[0].id, "anthropic/claude-sonnet-4");
    }

    #[test]
    fn runner_discovered_ollama_preserves_models_and_availability() {
        let mut config = BTreeMap::new();
        config.insert(
            "endpoint".to_owned(),
            ConfigValue::Text("ollama".to_owned()),
        );
        config.insert(
            "base_url".to_owned(),
            ConfigValue::Text("http://127.0.0.1:11434".to_owned()),
        );
        let mut inst = ProviderInstance {
            id: "ollama".to_owned(),
            driver: ProviderDriver::from("http"),
            continuation_family: String::new(),
            device: "pc".to_owned(),
            label: "Ollama".to_owned(),
            initials: "OL".to_owned(),
            accent: None,
            enabled: true,
            order: None,
            groups: Vec::new(),
            groups_only: false,
            opt_in: false,
            used_5h: None,
            used_7d: None,
            limited_until: None,
            limited_why: None,
            health: ProviderHealth {
                installed: true,
                version: None,
                auth: ProviderAuth::from("ok"),
                auth_detail: Some("Local Ollama".to_owned()),
                checked_at: Some(opensecond_api::time::Timestamp::new(
                    "2026-12-31T10:00:00.000Z".to_owned(),
                )),
                error: None,
            },
            source: ProviderSource::Runner,
            config,
            secrets: BTreeMap::new(),
            env: Vec::new(),
            modes: Vec::new(),
            registry: None,
            models: vec![PickerModel {
                id: "qwen2.5-coder:32b".to_owned(),
                name: "qwen2.5-coder:32b".to_owned(),
                short_name: "qwen2.5-coder:32b".to_owned(),
                is_default: true,
                options: Vec::new(),
            }],
            available: Some(true),
            why: None,
            mode_choices: Vec::new(),
        };

        let claude = vec!["claude-opus-5-5".to_owned()];
        enrich_catalog_with(
            &mut inst,
            &DriverKind::Http,
            &claude,
            &[],
            ModePolicy::default(),
            None,
        );

        assert_eq!(inst.available, Some(true));
        assert_eq!(inst.why, None);
        assert_eq!(inst.models.len(), 1);
        assert_eq!(inst.models[0].id, "qwen2.5-coder:32b");
    }
}
