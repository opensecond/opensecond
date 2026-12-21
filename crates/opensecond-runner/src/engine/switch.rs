//! The engines one runner runs sessions on, and which one a session's model takes: an ACP
//! agent's model (one its driver's families hold, or one an ACP instance lists) runs on that
//! ACP instance, any other on Claude Code ([`opensecond_core::providers::driver_for_model`] and
//! [`opensecond_core::providers::acp_instance_for_model`] over the runner's provider instances).
//! Both kinds run side by side in one runner; a session on an ACP agent takes no Claude account.
//!
//! Each start takes its instance's runtime configuration: an ACP instance's own program and
//! arguments (the imported `acp` instance, which names none, runs the configured agent), an
//! account's program and arguments, and the instance's environment, its secrets read from the
//! secret store at that moment. That environment is set after the runner's own scrubbing, and
//! a name the rules refuse is never set, whatever the file says.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use opensecond_api::compute::{ComputeDirectiveDto, DriverKindDto};
use opensecond_api::providers::{EngineInfo, ProviderDriver};
use opensecond_core::providers::{
    CompactionPolicy, DriverKind, InstanceId, ProviderRecord, SandboxMode, SecretStore as _,
    acp_instance_for_model, build_minimal_env, compaction, driver_for_model, instance_for_model,
};
use tokio::sync::mpsc;

use super::acp::AcpAgent;
use super::codex::{CodexEngine, prepare_codex_home};
use super::opencode::OpenCodeEngine;
use super::sandbox;
use super::{Agent, AgentOutput, Engine, EngineError, Launch};
use crate::providers::Health;
use crate::providers::store::{ACP_ID, ProviderStore};

/// Where a model runs, by the runner's provider instances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// On Claude Code, with an account.
    Claude,
    /// On the ACP agent.
    Acp,
    /// On the ACP agent, whose instance (by this label) is turned off.
    AcpOff(String),
    /// On `OpenAI` Codex CLI.
    Codex,
    /// On `OpenCode` HTTP server.
    OpenCode,
    /// On a non-Claude instance whose instance (by this label) is turned off.
    Disabled(String),
}

/// Where `model` runs, given the runner's `instances` and the models the settings say the ACP
/// agent runs (`configured`, which count with the `acp` instance's own).
#[must_use]
pub fn route(model: &str, instances: &[ProviderRecord], configured: &[String]) -> Route {
    if let Some(inst) = instance_for_model(model, instances, ACP_ID) {
        return match inst.driver {
            DriverKind::Codex => Route::Codex,
            DriverKind::OpenCode => Route::OpenCode,
            DriverKind::Acp => Route::Acp,
            DriverKind::Claude | DriverKind::Http | DriverKind::Other(_) => Route::Claude,
        };
    }
    // Its models route to a turned-off instance too, so the session is refused, not moved.
    let all_on: Vec<ProviderRecord> = instances
        .iter()
        .cloned()
        .map(|mut r| {
            r.enabled = true;
            r
        })
        .collect();
    if let Some(off) = acp_instance_for_model(model, &all_on, ACP_ID)
        && let Some(r) = instances.iter().find(|r| r.id == off.id)
        && !r.enabled
    {
        return Route::AcpOff(r.label.clone());
    }
    if let Some(off) = instance_for_model(model, &all_on, ACP_ID)
        && let Some(r) = instances.iter().find(|r| r.id == off.id)
        && !r.enabled
    {
        return match r.driver {
            DriverKind::Acp => Route::AcpOff(r.label.clone()),
            _ => Route::Disabled(r.label.clone()),
        };
    }
    // The configured agent: its families' models and the settings' when no instance takes them.
    let configured_agent = InstanceId::new(ACP_ID).ok().map(|id| {
        let mut r = ProviderRecord::new(id, DriverKind::Acp, "ACP agent");
        r.acp_models = configured.to_vec();
        r
    });
    match driver_for_model(model, configured_agent.iter()) {
        DriverKind::Acp => Route::Acp,
        DriverKind::Codex => Route::Codex,
        DriverKind::OpenCode => Route::OpenCode,
        DriverKind::Claude | DriverKind::Http | DriverKind::Other(_) => Route::Claude,
    }
}

/// An instance's environment as a start sets it: plain values, and secrets read from `secrets`
/// now. A name the rules refuse (a hand-edited file may hold one) and a secret that can't be
/// read are left out, and logged.
#[must_use]
pub fn instance_env(
    record: &ProviderRecord,
    secrets: &impl opensecond_core::providers::SecretStore,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in &record.env {
        if let Some(why) = opensecond_core::providers::secrets::env_refusal(&e.name) {
            tracing::warn!(instance = %record.id, "providers: not setting a variable: {why}");
            continue;
        }
        let value = match (&e.value, &e.secret) {
            (_, Some(key)) => match secrets.get(key) {
                Ok(Some(v)) => v,
                Ok(None) => {
                    tracing::warn!(instance = %record.id, variable = %e.name, "providers: its secret is not stored");
                    continue;
                }
                Err(err) => {
                    tracing::warn!(instance = %record.id, variable = %e.name, "providers: {err}");
                    continue;
                }
            },
            (Some(v), None) => v.clone(),
            (None, None) => String::new(),
        };
        out.push((e.name.clone(), value));
    }
    out
}

/// Sets `env` on `launch`, after its own: what it would have removed and these name is set.
fn set_env(launch: &mut Launch, env: Vec<(String, String)>) {
    launch
        .remove_env
        .retain(|k| !env.iter().any(|(name, _)| name == k));
    launch.set_env.extend(env);
}

/// Makes the engine of an ACP instance with its own program and arguments.
#[derive(Clone)]
pub struct AcpFactory(Arc<dyn Fn(PathBuf, Vec<String>) -> Arc<dyn Engine> + Send + Sync>);

impl AcpFactory {
    /// A factory of `make`.
    #[must_use]
    pub fn new(
        make: impl Fn(PathBuf, Vec<String>) -> Arc<dyn Engine> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(make))
    }
}

impl Default for AcpFactory {
    /// The agent at the program, over ACP on its stdio.
    fn default() -> Self {
        Self::new(|command, args| Arc::new(AcpAgent::new(command, args)))
    }
}

impl std::fmt::Debug for AcpFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AcpFactory")
    }
}

/// Makes the engine of a Codex instance with its own program and arguments.
#[derive(Clone)]
pub struct CodexFactory(Arc<dyn Fn(PathBuf, Vec<String>) -> Arc<dyn Engine> + Send + Sync>);

impl CodexFactory {
    /// A factory of `make`.
    #[must_use]
    pub fn new(
        make: impl Fn(PathBuf, Vec<String>) -> Arc<dyn Engine> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(make))
    }
}

impl Default for CodexFactory {
    fn default() -> Self {
        Self::new(|command, args| Arc::new(CodexEngine::new(command, args)))
    }
}

impl std::fmt::Debug for CodexFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CodexFactory")
    }
}

type MakeOpenCodeEngine = Arc<
    dyn Fn(PathBuf, Vec<String>, Option<String>, Option<String>) -> Arc<dyn Engine> + Send + Sync,
>;

/// Makes the engine of an `OpenCode` instance with its program, args, external URL, and secret
/// server password.
#[derive(Clone)]
pub struct OpenCodeFactory(MakeOpenCodeEngine);

impl OpenCodeFactory {
    /// A factory of `make`.
    #[must_use]
    pub fn new(
        make: impl Fn(PathBuf, Vec<String>, Option<String>, Option<String>) -> Arc<dyn Engine>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Arc::new(make))
    }
}

impl Default for OpenCodeFactory {
    fn default() -> Self {
        Self::new(|command, args, url, pw| Arc::new(OpenCodeEngine::new(command, args, url, pw)))
    }
}

impl std::fmt::Debug for OpenCodeFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpenCodeFactory")
    }
}

/// The ACP agent and its command, switched on at start or by guided setup.
#[derive(Debug, Default)]
struct AcpSlot {
    engine: Option<Arc<dyn Engine>>,
    command: Option<String>,
}

/// The runner's engines: Claude Code, and the ACP agent when one is set up (guided setup may
/// switch one on while the runner runs; clones share it).
#[derive(Debug, Clone)]
pub struct Engines {
    claude: Arc<dyn Engine>,
    acp: Arc<RwLock<AcpSlot>>,
    /// Models the settings say the ACP agent runs besides its families' (its instance may list
    /// more).
    extra: Vec<String>,
    /// Claude Code's command and the user's home, to say whether it is installed.
    claude_command: Option<(PathBuf, PathBuf)>,
    /// Runner home directory (used for ACP registry homes/tools and default fallback paths).
    runner_home: Option<PathBuf>,
    /// The models the ACP agent said it has, at its last session's start.
    seen: Arc<Mutex<Vec<String>>>,
    /// The provider instances, read for each pick (none: only the configured models).
    providers: Option<ProviderStore>,
    /// The programs' versions.
    health: Arc<Health>,
    /// Makes an ACP instance's own engine.
    acp_factory: AcpFactory,
    /// Makes a Codex instance's own engine.
    codex_factory: CodexFactory,
    /// Makes an `OpenCode` instance's own engine.
    opencode_factory: OpenCodeFactory,
}

impl Engines {
    /// Claude Code as `claude`, and `acp` (started as `command`) for the models it runs.
    #[must_use]
    pub fn new(
        claude: Arc<dyn Engine>,
        acp: Option<Arc<dyn Engine>>,
        extra: Vec<String>,
        command: Option<String>,
    ) -> Self {
        Self {
            claude,
            acp: Arc::new(RwLock::new(AcpSlot {
                engine: acp,
                command,
            })),
            extra,
            claude_command: None,
            runner_home: None,
            seen: Arc::default(),
            providers: None,
            health: Arc::new(Health::new(false)),
            acp_factory: AcpFactory::default(),
            codex_factory: CodexFactory::default(),
            opencode_factory: OpenCodeFactory::default(),
        }
    }

    /// Sets the runner home directory for isolated agent homes and registry install roots.
    #[must_use]
    pub fn with_runner_home(mut self, home: PathBuf) -> Self {
        self.runner_home = Some(home);
        self
    }

    /// Makes ACP instances' own engines with `factory`.
    #[must_use]
    pub fn with_acp_factory(mut self, factory: AcpFactory) -> Self {
        self.acp_factory = factory;
        self
    }

    /// Makes Codex instances' own engines with `factory`.
    #[must_use]
    pub fn with_codex_factory(mut self, factory: CodexFactory) -> Self {
        self.codex_factory = factory;
        self
    }

    /// Makes `OpenCode` instances' own engines with `factory`.
    #[must_use]
    pub fn with_opencode_factory(mut self, factory: OpenCodeFactory) -> Self {
        self.opencode_factory = factory;
        self
    }

    /// Routes models by the instances in `providers` (each pick reads it again).
    #[must_use]
    pub fn with_providers(mut self, providers: ProviderStore) -> Self {
        self.providers = Some(providers);
        self
    }

    /// Keeps the programs' versions in `health`.
    #[must_use]
    pub fn with_health(mut self, health: Arc<Health>) -> Self {
        self.health = health;
        self
    }

    /// The programs' versions as last asked.
    #[must_use]
    pub fn health(&self) -> &Arc<Health> {
        &self.health
    }

    /// Asks Claude Code, the ACP agent, Codex, and `OpenCode` for their versions/health now
    /// (when asking is on).
    pub async fn check_versions(&self) {
        let acp = self.acp_command().map(PathBuf::from);
        let claude = self
            .claude_command
            .as_ref()
            .map_or_else(|| PathBuf::from("claude"), |(c, _)| c.clone());
        let user_home = self.user_home();
        let instances = self.instances();
        let secrets = self.providers.as_ref().map(ProviderStore::secrets);
        self.health
            .check_all(&claude, acp.as_deref(), &user_home, &instances, secrets)
            .await;
    }

    /// Starts [`Engines::check_versions`] on its own when the last answers are over 5 minutes
    /// old, without waiting for it.
    pub fn refresh_versions(&self) {
        if self.health.stale() {
            let me = self.clone();
            tokio::spawn(async move { me.check_versions().await });
        }
    }

    /// The ACP agent's command, as set up.
    #[must_use]
    pub fn acp_command(&self) -> Option<String> {
        self.acp
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .command
            .clone()
    }

    fn instances(&self) -> Vec<ProviderRecord> {
        self.providers.as_ref().map_or_else(Vec::new, |p| {
            p.read().unwrap_or_else(|e| {
                tracing::warn!("providers: {e}");
                Vec::new()
            })
        })
    }

    /// The ACP instance's models, then the settings' it doesn't list.
    fn configured_models(&self, instances: &[ProviderRecord]) -> Vec<String> {
        let mut models = instances
            .iter()
            .find(|r| r.driver == DriverKind::Acp)
            .map_or_else(Vec::new, |r| r.acp_models.clone());
        for m in &self.extra {
            if !models.contains(m) {
                models.push(m.clone());
            }
        }
        models
    }

    /// Where `model` runs.
    #[must_use]
    pub fn route(&self, model: &str) -> Route {
        route(model, &self.instances(), &self.extra)
    }

    /// Resolves an authoritative [`ComputeDirectiveDto`] directly onto an engine [`Route`]
    /// without heuristic model fallback.
    ///
    /// # Errors
    ///
    /// Returns [`crate::wire::Refused`] when `strict_directive` is set and the requested target
    /// instance or driver is missing, disabled, or mismatched on this runner.
    pub fn route_directive(
        &self,
        directive: &ComputeDirectiveDto,
    ) -> Result<Route, crate::wire::Refused> {
        let instances = self.instances();
        let explicit = instances
            .iter()
            .find(|r| r.id.as_str() == directive.target.instance_id);
        match directive.target.driver {
            DriverKindDto::Acp => {
                if let Some(rec) = explicit {
                    if !rec.enabled {
                        return Err(crate::wire::Refused::conflict(format!(
                            "{} is turned off on this runner",
                            rec.label
                        )));
                    }
                    if rec.driver != DriverKind::Acp {
                        return Err(crate::wire::Refused::conflict(format!(
                            "{} uses driver `{}`, not `acp`",
                            rec.label,
                            rec.driver.as_str()
                        )));
                    }
                    if !self.has_acp() && rec.command.is_none() && rec.registry.is_none() {
                        return Err(crate::wire::Refused::conflict(format!(
                            "{} runs on an ACP agent, and none is configured here",
                            rec.label
                        )));
                    }
                } else if directive.strict_directive && !self.has_acp() {
                    return Err(crate::wire::Refused::conflict(format!(
                        "ACP target `{}` is unavailable on this runner",
                        directive.target.instance_id
                    )));
                }
                Ok(Route::Acp)
            }
            DriverKindDto::Codex => {
                self.validate_strict_instance(
                    explicit,
                    &directive.target.instance_id,
                    &DriverKind::Codex,
                    directive.strict_directive,
                )?;
                Ok(Route::Codex)
            }
            DriverKindDto::OpenCode => {
                self.validate_strict_instance(
                    explicit,
                    &directive.target.instance_id,
                    &DriverKind::OpenCode,
                    directive.strict_directive,
                )?;
                Ok(Route::OpenCode)
            }
            DriverKindDto::Claude | DriverKindDto::Http => {
                if let Some(rec) = explicit {
                    if !rec.enabled {
                        return Err(crate::wire::Refused::conflict(format!(
                            "{} is turned off on this runner",
                            rec.label
                        )));
                    }
                    if !rec.driver.is_account() {
                        return Err(crate::wire::Refused::conflict(format!(
                            "{} uses driver `{}`, not Claude/HTTP",
                            rec.label,
                            rec.driver.as_str()
                        )));
                    }
                } else if directive.strict_directive {
                    return Err(crate::wire::Refused::conflict(format!(
                        "Compute target `{}` was not found on this runner",
                        directive.target.instance_id
                    )));
                }
                Ok(Route::Claude)
            }
        }
    }

    fn validate_strict_instance(
        &self,
        explicit: Option<&ProviderRecord>,
        instance_id: &str,
        expected: &DriverKind,
        strict: bool,
    ) -> Result<(), crate::wire::Refused> {
        let _ = self;
        match explicit {
            Some(rec) if !rec.enabled => Err(crate::wire::Refused::conflict(format!(
                "{} is turned off on this runner",
                rec.label
            ))),
            Some(rec) if &rec.driver != expected => Err(crate::wire::Refused::conflict(format!(
                "{} uses driver `{}`, not `{}`",
                rec.label,
                rec.driver.as_str(),
                expected.as_str()
            ))),
            None if strict => Err(crate::wire::Refused::conflict(format!(
                "Compute target `{instance_id}` ({}) was not found on this runner",
                expected.as_str()
            ))),
            _ => Ok(()),
        }
    }

    /// The ACP instance's label when `model` is an ACP agent's and that instance is turned off.
    #[must_use]
    pub fn acp_off(&self, model: Option<&str>) -> Option<String> {
        match self.route(model?) {
            Route::AcpOff(label) => Some(label),
            _ => None,
        }
    }

    /// Says whether Claude Code is installed by looking for `command` (with `user`'s folders).
    #[must_use]
    pub fn with_claude_command(mut self, command: PathBuf, user: PathBuf) -> Self {
        self.claude_command = Some((command, user));
        self
    }

    /// Switches the ACP agent on (guided setup installed it), started as `command`, and gives it
    /// an instance in the providers file when it has none.
    pub fn enable_acp(&self, engine: Arc<dyn Engine>, command: String) {
        if let Some(store) = &self.providers
            && let Err(e) = store.change(|list| {
                if list
                    .iter()
                    .any(|r| r.driver == DriverKind::Acp || r.id.as_str() == ACP_ID)
                {
                    return Ok((false, false));
                }
                let record = crate::providers::store::acp_record(&crate::config::AcpSetup {
                    command: PathBuf::from(&command),
                    args: Vec::new(),
                    models: self.extra.clone(),
                });
                let added = record.is_some();
                list.extend(record);
                Ok::<_, crate::providers::ProvidersError>((added, added))
            })
        {
            tracing::warn!("providers: the ACP agent's instance: {e}");
        }
        let mut slot = self.acp.write().unwrap_or_else(PoisonError::into_inner);
        slot.engine = Some(engine);
        slot.command = Some(command);
    }

    fn acp_engine(&self) -> Option<Arc<dyn Engine>> {
        self.acp
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .engine
            .clone()
    }

    /// Only Claude Code.
    #[must_use]
    pub fn claude_only(claude: Arc<dyn Engine>) -> Self {
        Self::new(claude, None, Vec::new(), None)
    }

    /// Claude Code's engine.
    #[must_use]
    pub fn claude(&self) -> Arc<dyn Engine> {
        Arc::clone(&self.claude)
    }

    /// Whether an ACP agent is set up here.
    #[must_use]
    pub fn has_acp(&self) -> bool {
        self.acp
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .engine
            .is_some()
    }

    /// Whether an ACP agent can run `model` here: the configured one is set up, or the
    /// instance that takes the model names a program of its own.
    #[must_use]
    pub fn can_run_acp(&self, model: Option<&str>) -> bool {
        self.has_acp()
            || model.is_some_and(|m| {
                acp_instance_for_model(m, &self.instances(), ACP_ID)
                    .is_some_and(|r| r.command.is_some())
            })
    }

    /// The program an instance names, found as the runner finds its own (`~`, bare names on
    /// the `PATH`).
    fn program(&self, raw: &str) -> PathBuf {
        match &self.claude_command {
            Some((_, user)) => {
                let env = |key: &str| std::env::var(key).ok();
                crate::config::resolve_command(raw, user, &env)
            }
            None => PathBuf::from(raw),
        }
    }

    /// Resolves the provider record for `(instance_id, model)`, if one matches.
    #[must_use]
    pub fn record_for(
        &self,
        instance_id: Option<&str>,
        model: Option<&str>,
    ) -> Option<ProviderRecord> {
        let instances = self.instances();
        if let Some(id) = instance_id
            && let Some(rec) = instances.iter().find(|r| r.id.as_str() == id)
            && (!rec.driver.is_account()
                || model.is_none_or(|m| route(m, &instances, &self.extra) == Route::Claude))
        {
            return Some(rec.clone());
        }
        model
            .and_then(|m| instance_for_model(m, &instances, ACP_ID))
            .cloned()
    }

    /// Returns the configured [`CompactionPolicy`] for `(instance_id, model)`, if any.
    #[must_use]
    pub fn compaction_policy(
        &self,
        instance_id: Option<&str>,
        model: Option<&str>,
    ) -> Option<CompactionPolicy> {
        self.record_for(instance_id, model)
            .and_then(|r| r.compaction)
    }

    fn user_home(&self) -> PathBuf {
        self.claude_command
            .as_ref()
            .map(|(_, u)| u.clone())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .or_else(|| self.runner_home.clone())
            .unwrap_or_else(std::env::temp_dir)
    }

    fn effective_runner_home(&self, fallback: &Path) -> PathBuf {
        self.runner_home
            .clone()
            .or_else(|| {
                self.providers
                    .as_ref()
                    .and_then(|p| p.file().parent().map(Path::to_path_buf))
            })
            .unwrap_or_else(|| fallback.to_path_buf())
    }

    /// `launch` as `record` runs it: its program and arguments (an account's, or an ACP
    /// instance's) and its environment.
    fn as_instance(&self, launch: &Launch, record: &ProviderRecord) -> Launch {
        let mut launch = launch.clone();
        if let Some(store) = &self.providers {
            set_env(&mut launch, instance_env(record, store.secrets()));
        }
        if record.driver.is_account() {
            launch.program = record.command.as_deref().map(|c| self.program(c));
            launch.program_args.clone_from(&record.args);
            if let Some(window) = record
                .compaction
                .as_ref()
                .and_then(|c| c.auto_compact_window)
            {
                let window = window.clamp(
                    compaction::MIN_AUTO_COMPACT_WINDOW,
                    compaction::MAX_AUTO_COMPACT_WINDOW,
                );
                launch.auto_compact_window = Some(window);
                set_env(
                    &mut launch,
                    vec![(
                        "CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_owned(),
                        window.to_string(),
                    )],
                );
            }
        }
        launch
    }

    fn apply_registry_isolation(&self, launch: &mut Launch, record: &ProviderRecord) {
        let Some(pin) = record.registry.as_ref() else {
            return;
        };
        let home_base = self.effective_runner_home(&launch.cwd);
        let isolated_home = home_base
            .join("acp-registry")
            .join("homes")
            .join(record.id.as_str());
        if let Err(e) = create_private_dir(&isolated_home) {
            tracing::warn!(
                instance = %record.id,
                path = %isolated_home.display(),
                "failed creating isolated ACP home: {e}"
            );
        }
        let version_dir = home_base
            .join("acp-registry")
            .join("tools")
            .join(&pin.agent_id)
            .join(&pin.version);
        let install_dir = if version_dir.exists() {
            Some(version_dir)
        } else {
            record
                .command
                .as_deref()
                .and_then(|c| Path::new(c).parent().map(Path::to_path_buf))
        };

        let uses_bwrap = matches!(pin.sandbox, SandboxMode::Bwrap)
            || (pin.sandbox == SandboxMode::Auto
                && sandbox::detect_available() == Some(SandboxMode::Bwrap));
        let home_in_env = if uses_bwrap {
            sandbox::BWRAP_SANDBOX_HOME.to_owned()
        } else {
            isolated_home.display().to_string()
        };

        let host_env: Vec<(String, String)> = std::env::vars().collect();
        let inst_env = self
            .providers
            .as_ref()
            .map_or_else(Vec::new, |store| instance_env(record, store.secrets()));
        let mut runner_env = launch.set_env.clone();
        runner_env.push(("HOME".to_owned(), home_in_env.clone()));
        runner_env.push((
            "XDG_CONFIG_HOME".to_owned(),
            format!("{home_in_env}/.config"),
        ));
        runner_env.push((
            "XDG_DATA_HOME".to_owned(),
            format!("{home_in_env}/.local/share"),
        ));
        runner_env.push(("XDG_CACHE_HOME".to_owned(), format!("{home_in_env}/.cache")));

        launch.set_env = build_minimal_env(&host_env, &[], &inst_env, &runner_env);
        launch.remove_env.clear();
        launch.clear_env = true;
        launch.sandbox = Some(pin.sandbox);
        launch.sandbox_install_dir = install_dir;
        launch.sandbox_home = Some(isolated_home);
    }

    /// Starts `launch` on the ACP instance that matches `explicit` or `launch.model`: its own
    /// program, or the configured agent.
    fn start_acp_with(
        &self,
        launch: &Launch,
        explicit: Option<&ProviderRecord>,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        let instances = self.instances();
        let owned_record = explicit.cloned().or_else(|| {
            launch
                .model
                .as_deref()
                .and_then(|m| acp_instance_for_model(m, &instances, ACP_ID).cloned())
        });
        let record = owned_record.as_ref();
        let mut launch = record.map_or_else(|| launch.clone(), |r| self.as_instance(launch, r));
        if launch.known_models.is_empty() {
            launch.known_models = self.seen_models();
        }
        if let Some(r) = record {
            self.apply_registry_isolation(&mut launch, r);
        }
        if let Some(r) =
            record.filter(|r| r.command.is_some() || !r.args.is_empty() || r.registry.is_some())
        {
            let command = r
                .command
                .as_deref()
                .map(|c| self.program(c))
                .or_else(|| self.acp_command().map(PathBuf::from));
            if let Some(command) = command {
                return (self.acp_factory.0)(command, r.args.clone()).start(&launch);
            }
        }
        let Some(acp) = self.acp_engine() else {
            return Err(EngineError::Start {
                command: "an ACP agent".to_owned(),
                source: std::io::Error::other("no ACP agent is set up on this runner"),
            });
        };
        acp.start(&launch)
    }

    fn start_codex(
        &self,
        launch: &Launch,
        record: &ProviderRecord,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        let user_home = self.user_home();
        let shared_home = record.codex_home.as_deref().map_or_else(
            || user_home.join(".codex"),
            |p| crate::config::untilde(p, &user_home),
        );
        let effective_home = if let Some(sh) = record.shadow_home.as_deref() {
            let shadow = crate::config::untilde(sh, &user_home);
            prepare_codex_home(&shared_home, &shadow).map_err(|source| EngineError::Start {
                command: record.label.clone(),
                source,
            })?;
            shadow
        } else {
            shared_home
        };

        let mut launch = self.as_instance(launch, record);
        launch.program_args.clone_from(&record.args);
        set_env(
            &mut launch,
            vec![(
                "CODEX_HOME".to_owned(),
                effective_home.display().to_string(),
            )],
        );
        let command = record
            .command
            .as_deref()
            .map_or_else(|| self.program("codex"), |c| self.program(c));
        launch.program = Some(command.clone());
        (self.codex_factory.0)(command, record.args.clone()).start(&launch)
    }

    fn start_opencode(
        &self,
        launch: &Launch,
        record: &ProviderRecord,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        let mut launch = self.as_instance(launch, record);
        launch.program_args.clone_from(&record.args);
        let password = record
            .server_password_key
            .as_deref()
            .and_then(|key| self.providers.as_ref()?.secrets().get(key).ok().flatten());
        let command = record
            .command
            .as_deref()
            .map_or_else(|| self.program("opencode"), |c| self.program(c));
        launch.program = Some(command.clone());
        (self.opencode_factory.0)(
            command,
            record.args.clone(),
            record.server_url.clone(),
            password,
        )
        .start(&launch)
    }

    /// Whether `model` is an ACP agent's (whether or not one is set up or turned on here).
    #[must_use]
    pub fn wants_acp(&self, model: Option<&str>) -> bool {
        model.is_some_and(|m| matches!(self.route(m), Route::Acp | Route::AcpOff(_)))
    }

    /// Whether a non-Claude engine (`acp`, `codex`, or `opencode`) handles `(instance, model)`.
    #[must_use]
    pub fn wants_non_claude(&self, instance_id: Option<&str>, model: Option<&str>) -> bool {
        if let Some(rec) = self.record_for(instance_id, model) {
            return !rec.driver.is_account();
        }
        model.is_some_and(|m| self.route(m) != Route::Claude)
    }

    /// The ACP agent's models as it last listed them.
    pub fn saw_models(&self, models: Vec<String>) {
        if models.is_empty() {
            return;
        }
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = models;
    }

    /// Returns a snapshot of the model ids last advertised by the ACP agent.
    #[must_use]
    pub fn seen_models(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The engines as the runner's info and accounts say them: each kind, whether it is set up,
    /// its program's version, and the ACP agent's command and models (what it said it has and
    /// what it is configured to run).
    #[must_use]
    pub fn summary(&self) -> Vec<EngineInfo> {
        let mut models = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for m in self.configured_models(&self.instances()) {
            if !models.contains(&m) {
                models.push(m);
            }
        }
        let (available, command) = {
            let slot = self.acp.read().unwrap_or_else(PoisonError::into_inner);
            (slot.engine.is_some(), slot.command.clone())
        };
        let instances = self.instances();
        let claude_installed = self.claude_command.as_ref().map(|(command, user)| {
            let env = |key: &str| std::env::var(key).ok();
            crate::config::resolve_existing_command(command, user, &env).is_some()
        });
        let acp = self.health.acp();
        vec![
            EngineInfo {
                kind: ProviderDriver::Claude,
                available: true,
                installed: claude_installed,
                version: self.health.claude().and_then(|h| h.version),
                command: None,
                models: Vec::new(),
            },
            EngineInfo {
                kind: ProviderDriver::Acp,
                available,
                installed: acp.as_ref().map(|h| h.installed),
                version: acp.and_then(|h| h.version),
                command,
                models,
            },
            self.non_claude_summary(
                &instances,
                &DriverKind::Codex,
                ProviderDriver::Codex,
                "codex",
                self.health.codex(),
                false,
            ),
            self.non_claude_summary(
                &instances,
                &DriverKind::OpenCode,
                ProviderDriver::OpenCode,
                "opencode",
                self.health.opencode(),
                true,
            ),
        ]
    }

    fn non_claude_summary(
        &self,
        instances: &[ProviderRecord],
        driver: &DriverKind,
        wire_kind: ProviderDriver,
        default_bin: &str,
        probed: Option<crate::providers::health::ProgramHealth>,
        allows_remote_url: bool,
    ) -> EngineInfo {
        let matching: Vec<&ProviderRecord> = instances
            .iter()
            .filter(|r| &r.driver == driver && r.enabled)
            .collect();
        let models = matching
            .iter()
            .flat_map(|r| r.acp_models.iter().cloned())
            .collect();
        let cmd_str = matching
            .first()
            .and_then(|r| r.command.clone())
            .unwrap_or_else(|| default_bin.to_owned());
        let installed = probed.as_ref().map(|h| h.installed).or_else(|| {
            let user = self.user_home();
            let env = |key: &str| std::env::var(key).ok();
            Some(
                crate::config::resolve_existing_command(Path::new(&cmd_str), &user, &env).is_some(),
            )
        });
        let available = !matching.is_empty()
            && (installed != Some(false)
                || (allows_remote_url && matching.iter().any(|r| r.server_url.is_some())));
        EngineInfo {
            kind: wire_kind,
            available,
            installed,
            version: probed.and_then(|h| h.version),
            command: matching
                .first()
                .and_then(|r| r.command.clone())
                .or_else(|| available.then(|| default_bin.to_owned())),
            models,
        }
    }
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

impl Engine for Engines {
    /// Starts the launch's instance or model's engine: explicit non-Claude instance or model
    /// route first, else Claude Code.
    fn start(
        &self,
        launch: &Launch,
    ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
        let instances = self.instances();
        let explicit = launch
            .instance
            .as_deref()
            .and_then(|id| instances.iter().find(|r| r.id.as_str() == id));

        if let Some(rec) = explicit
            && !rec.driver.is_account()
        {
            if !rec.enabled {
                return Err(EngineError::Start {
                    command: rec.label.clone(),
                    source: std::io::Error::other(format!(
                        "{} is turned off on this runner",
                        rec.label
                    )),
                });
            }
            return match rec.driver {
                DriverKind::Acp => self.start_acp_with(launch, Some(rec)),
                DriverKind::Codex => self.start_codex(launch, rec),
                DriverKind::OpenCode => self.start_opencode(launch, rec),
                DriverKind::Other(ref other) => Err(EngineError::Start {
                    command: rec.label.clone(),
                    source: std::io::Error::other(format!("unsupported provider driver {other}")),
                }),
                DriverKind::Claude | DriverKind::Http => {
                    self.claude.start(&self.as_instance(launch, rec))
                }
            };
        }

        let picked_route = launch
            .model
            .as_deref()
            .map_or(Route::Claude, |m| route(m, &instances, &self.extra));
        match picked_route {
            Route::AcpOff(label) | Route::Disabled(label) => Err(EngineError::Start {
                command: label.clone(),
                source: std::io::Error::other(format!("{label} is turned off on this runner")),
            }),
            Route::Acp => self.start_acp_with(launch, None),
            Route::Codex => {
                let rec = launch
                    .model
                    .as_deref()
                    .and_then(|m| instance_for_model(m, &instances, ACP_ID))
                    .filter(|r| r.driver == DriverKind::Codex && r.enabled)
                    .or_else(|| {
                        instances
                            .iter()
                            .find(|r| r.driver == DriverKind::Codex && r.enabled)
                    });
                let Some(rec) = rec else {
                    return Err(EngineError::Start {
                        command: "codex".to_owned(),
                        source: std::io::Error::other(
                            "no Codex instance is enabled on this runner",
                        ),
                    });
                };
                self.start_codex(launch, rec)
            }
            Route::OpenCode => {
                let rec = launch
                    .model
                    .as_deref()
                    .and_then(|m| instance_for_model(m, &instances, ACP_ID))
                    .filter(|r| r.driver == DriverKind::OpenCode && r.enabled)
                    .or_else(|| {
                        instances
                            .iter()
                            .find(|r| r.driver == DriverKind::OpenCode && r.enabled)
                    });
                let Some(rec) = rec else {
                    return Err(EngineError::Start {
                        command: "opencode".to_owned(),
                        source: std::io::Error::other(
                            "no OpenCode instance is enabled on this runner",
                        ),
                    });
                };
                self.start_opencode(launch, rec)
            }
            Route::Claude => match explicit.filter(|r| r.driver.is_account()) {
                Some(r) => self.claude.start(&self.as_instance(launch, r)),
                None => self.claude.start(launch),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::providers::{
        CompactionPolicy, EnvEntry, IdleCompactionMode, RegistryDistributionKind, RegistryPin,
        SandboxMode,
    };

    use super::*;

    /// The programs and arguments an ACP factory was asked for.
    type Made = Mutex<Vec<(PathBuf, Vec<String>)>>;

    /// An engine that notes each launch and starts nothing.
    #[derive(Debug, Default)]
    struct Noted(Mutex<Vec<Launch>>);

    impl Engine for Noted {
        fn start(
            &self,
            launch: &Launch,
        ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(launch.clone());
            Err(EngineError::Ended)
        }
    }

    impl Noted {
        fn last(&self) -> Launch {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .last()
                .cloned()
                .unwrap()
        }
    }

    fn env(name: &str, value: Option<&str>, secret: Option<&str>) -> EnvEntry {
        EnvEntry {
            name: name.to_owned(),
            value: value.map(str::to_owned),
            secret: secret.map(str::to_owned),
        }
    }

    /// A runner home with these instances, the imported `acp` one first.
    fn store(dir: &Path, instances: Vec<ProviderRecord>) -> ProviderStore {
        let store = ProviderStore::at(dir.join("providers.json"), dir.join("accounts.json"), None);
        let mut acp = ProviderRecord::new(InstanceId::new(ACP_ID).unwrap(), DriverKind::Acp, "agy");
        acp.env = vec![env("GEMINI_MODE", Some("plain"), None)];
        let mut all = vec![acp];
        all.extend(instances);
        store.write(&all).unwrap();
        store
    }

    #[test]
    fn an_account_starts_with_its_program_arguments_and_environment() {
        let d = tempfile::tempdir().unwrap();
        let mut dev =
            ProviderRecord::new(InstanceId::new("dev").unwrap(), DriverKind::Claude, "Dev");
        dev.command = Some("/opt/claude-next/bin/claude".to_owned());
        dev.args = vec!["--chrome".to_owned()];
        dev.env = vec![
            env("PLAIN", Some("1"), None),
            env(
                "OPENAI_API_KEY",
                None,
                Some("provider.dev.env.OPENAI_API_KEY"),
            ),
            env("MISSING", None, Some("provider.dev.env.MISSING")),
            // A hand-edited file: never set, whatever it says.
            env("LD_PRELOAD", Some("/tmp/evil.so"), None),
            env("ANTHROPIC_API_KEY", Some("its-own"), None),
        ];
        let store = store(d.path(), vec![dev]);
        store
            .secrets()
            .put("provider.dev.env.OPENAI_API_KEY", "sk-secret-value")
            .unwrap();
        let claude = Arc::new(Noted::default());
        let engines = Engines::claude_only(claude.clone()).with_providers(store);
        let launch = Launch {
            instance: Some("dev".to_owned()),
            set_env: vec![("CLAUDE_CONFIG_DIR".to_owned(), "/x".to_owned())],
            remove_env: vec!["ANTHROPIC_API_KEY".to_owned(), "CLAUDECODE".to_owned()],
            ..Launch::default()
        };
        assert!(engines.start(&launch).is_err());
        let got = claude.last();
        assert_eq!(
            got.program.as_deref(),
            Some(Path::new("/opt/claude-next/bin/claude"))
        );
        assert_eq!(got.program_args, ["--chrome"]);
        let set: Vec<(&str, &str)> = got
            .set_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            set,
            [
                ("CLAUDE_CONFIG_DIR", "/x"),
                ("PLAIN", "1"),
                ("OPENAI_API_KEY", "sk-secret-value"),
                ("ANTHROPIC_API_KEY", "its-own"),
            ],
            "after the runner's own, without a refused name or a missing secret"
        );
        assert_eq!(
            got.remove_env,
            ["CLAUDECODE"],
            "what the instance sets is no longer removed"
        );
        let args = crate::engine::claude::ClaudeCode::args(&got);
        assert_eq!(
            args[..2],
            ["--chrome", "-p"],
            "its arguments before the runner's own"
        );

        // A start with no instance, or one of another, is as it was.
        let plain = Launch::default();
        drop(engines.start(&plain));
        assert!(claude.last().set_env.is_empty() && claude.last().program.is_none());
    }

    #[test]
    fn each_acp_instance_starts_its_own_program_and_the_imported_one_the_configured_agent() {
        let d = tempfile::tempdir().unwrap();
        let mut dsh = ProviderRecord::new(
            InstanceId::new("dsh").unwrap(),
            DriverKind::Acp,
            "Dev shell",
        );
        dsh.command = Some("/usr/local/bin/dsh".to_owned());
        dsh.args = vec!["acp".to_owned(), "--fast".to_owned()];
        dsh.acp_models = vec!["qwen-coder".to_owned()];
        dsh.env = vec![env("DSH_KEY", None, Some("provider.dsh.env.DSH_KEY"))];
        let store = store(d.path(), vec![dsh]);
        store
            .secrets()
            .put("provider.dsh.env.DSH_KEY", "dsh-secret")
            .unwrap();
        let configured = Arc::new(Noted::default());
        let own = Arc::new(Noted::default());
        let made: Arc<Made> = Arc::default();
        let factory = {
            let (own, made) = (Arc::clone(&own), Arc::clone(&made));
            AcpFactory::new(move |command, args| {
                made.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((command, args));
                let engine: Arc<dyn Engine> = own.clone();
                engine
            })
        };
        let engines = Engines::new(
            Arc::new(Noted::default()),
            Some(configured.clone() as Arc<dyn Engine>),
            Vec::new(),
            Some("agy".to_owned()),
        )
        .with_providers(store)
        .with_acp_factory(factory);

        let on = |model: &str| Launch {
            model: Some(model.to_owned()),
            ..Launch::default()
        };
        drop(engines.start(&on("qwen-coder")));
        assert_eq!(
            made.lock().unwrap_or_else(PoisonError::into_inner).clone(),
            [(
                PathBuf::from("/usr/local/bin/dsh"),
                vec!["acp".to_owned(), "--fast".to_owned()]
            )]
        );
        assert_eq!(
            own.last().set_env,
            [("DSH_KEY".to_owned(), "dsh-secret".to_owned())]
        );
        assert!(engines.can_run_acp(Some("qwen-coder")));

        // A family model goes to the imported instance, which runs the configured agent.
        drop(engines.start(&on("gemini-4-neon")));
        assert_eq!(
            configured.last().set_env,
            [("GEMINI_MODE".to_owned(), "plain".to_owned())]
        );
        assert_eq!(made.lock().unwrap_or_else(PoisonError::into_inner).len(), 1);
    }

    #[test]
    fn gemini_and_configured_models_are_the_acp_agents() {
        assert_eq!(route("gemini-4-neon", &[], &[]), Route::Acp);
        assert_eq!(route("gemini-pro-orchestrator-neon", &[], &[]), Route::Acp);
        assert_eq!(route("claude-opus-5-5[1m]", &[], &[]), Route::Claude);
        assert_eq!(
            route("qwen-coder", &[], &["qwen-coder".to_owned()]),
            Route::Acp
        );
    }

    #[test]
    fn the_acp_instance_lists_its_models_and_refuses_them_when_off() {
        let mut acp = ProviderRecord::new(InstanceId::new("acp").unwrap(), DriverKind::Acp, "agy");
        acp.acp_models = vec!["qwen-coder".to_owned()];
        let claude = ProviderRecord::new(
            InstanceId::new("personal").unwrap(),
            DriverKind::Claude,
            "Personal",
        );
        let mut list = vec![claude, acp];
        // The instance's list counts, and the settings' with it.
        assert_eq!(route("qwen-coder", &list, &[]), Route::Acp);
        assert_eq!(route("other", &list, &["other".to_owned()]), Route::Acp);
        assert_eq!(route("other", &list, &[]), Route::Claude);
        list[1].enabled = false;
        assert_eq!(
            route("gemini-4-neon", &list, &[]),
            Route::AcpOff("agy".to_owned())
        );
        assert_eq!(
            route("qwen-coder", &list, &[]),
            Route::AcpOff("agy".to_owned())
        );
        assert_eq!(route("opus", &list, &[]), Route::Claude);
    }

    #[test]
    fn the_engines_say_their_kind_and_models_in_the_old_keys() {
        #[derive(Debug)]
        struct Nothing;
        impl Engine for Nothing {
            fn start(
                &self,
                _: &Launch,
            ) -> Result<(Agent, mpsc::UnboundedReceiver<AgentOutput>), EngineError> {
                Err(EngineError::Ended)
            }
        }
        let e = Engines::new(
            Arc::new(Nothing),
            Some(Arc::new(Nothing)),
            vec!["qwen-coder".to_owned()],
            Some("agy".to_owned()),
        );
        e.saw_models(vec!["gemini-4-neon-high".to_owned()]);
        let json = serde_json::to_value(e.summary()).unwrap();
        assert_eq!(json[0]["kind"], "claude");
        assert_eq!(json[0]["available"], true);
        assert_eq!(json[1]["kind"], "acp");
        assert_eq!(json[1]["command"], "agy");
        assert_eq!(
            json[1]["models"],
            serde_json::json!(["gemini-4-neon-high", "qwen-coder"])
        );
        assert!(json[1].get("extra").is_none());
    }

    #[expect(
        clippy::too_many_lines,
        reason = "verifies registry isolation, Codex shadow home, OpenCode secret, and Claude compaction dispatch"
    )]
    #[test]
    fn registry_acp_isolation_codex_shadow_home_opencode_secret_and_claude_compaction() {
        let d = tempfile::tempdir().unwrap();
        let shared_codex = d.path().join("shared-codex");
        let shadow_codex = d.path().join("shadow-codex");
        std::fs::create_dir_all(&shared_codex).unwrap();
        std::fs::write(shared_codex.join("config.toml"), "model = \"gpt-5.4\"\n").unwrap();
        std::fs::write(shared_codex.join("auth.json"), "{\"shared\":true}").unwrap();

        let mut codex_rec = ProviderRecord::new(
            InstanceId::new("cdx-work").unwrap(),
            DriverKind::Codex,
            "Codex",
        );
        codex_rec.codex_home = Some(shared_codex.display().to_string());
        codex_rec.shadow_home = Some(shadow_codex.display().to_string());
        codex_rec.acp_models = vec!["gpt-5.4".to_owned()];

        let mut oc_rec = ProviderRecord::new(
            InstanceId::new("oc-local").unwrap(),
            DriverKind::OpenCode,
            "OpenCode",
        );
        oc_rec.server_url = Some("http://127.0.0.1:4096".to_owned());
        oc_rec.server_password_key = Some("provider.oc-local.serverPassword".to_owned());
        oc_rec.acp_models = vec!["deepseek-r1".to_owned()];

        let mut reg_rec = ProviderRecord::new(
            InstanceId::new("reg-acp").unwrap(),
            DriverKind::Acp,
            "Registry Agent",
        );
        let install_bin = d
            .path()
            .join("acp-registry")
            .join("tools")
            .join("amp")
            .join("1.0.0")
            .join("binary")
            .join("amp");
        std::fs::create_dir_all(install_bin.parent().unwrap()).unwrap();
        std::fs::write(&install_bin, "#!/bin/sh\n").unwrap();
        reg_rec.command = Some(install_bin.display().to_string());
        reg_rec.acp_models = vec!["amp-1".to_owned()];
        reg_rec.env = vec![env(
            "AMP_TOKEN",
            None,
            Some("provider.reg-acp.env.AMP_TOKEN"),
        )];
        reg_rec.registry = Some(RegistryPin {
            agent_id: "amp".to_owned(),
            version: "1.0.0".to_owned(),
            distribution: RegistryDistributionKind::Binary,
            sha256: Some("aa".repeat(32)),
            icon: None,
            sandbox: SandboxMode::Auto,
            installed_at: None,
        });

        let mut claude_rec = ProviderRecord::new(
            InstanceId::new("c-work").unwrap(),
            DriverKind::Claude,
            "Claude Work",
        );
        claude_rec.compaction = Some(CompactionPolicy {
            idle_timeout_minutes: Some(30),
            auto_compact_window: Some(450_000),
            idle_compaction: Some(IdleCompactionMode::BeforeCacheExpires),
        });

        let store = store(d.path(), vec![codex_rec, oc_rec, reg_rec, claude_rec]);
        store
            .secrets()
            .put("provider.oc-local.serverPassword", "oc-pw-99")
            .unwrap();
        store
            .secrets()
            .put("provider.reg-acp.env.AMP_TOKEN", "amp-secret")
            .unwrap();

        let claude = Arc::new(Noted::default());
        let acp_noted = Arc::new(Noted::default());
        let codex_noted = Arc::new(Noted::default());
        let oc_noted = Arc::new(Noted::default());
        let oc_seen_pw = Arc::new(Mutex::new(None::<Option<String>>));

        let acp_noted_c = Arc::clone(&acp_noted);
        let codex_noted_c = Arc::clone(&codex_noted);
        let oc_noted_c = Arc::clone(&oc_noted);
        let oc_seen_pw_c = Arc::clone(&oc_seen_pw);

        let engines = Engines::new(claude.clone(), None, Vec::new(), None)
            .with_runner_home(d.path().to_path_buf())
            .with_providers(store)
            .with_acp_factory(AcpFactory::new(move |_, _| acp_noted_c.clone()))
            .with_codex_factory(CodexFactory::new(move |_, _| codex_noted_c.clone()))
            .with_opencode_factory(OpenCodeFactory::new(move |_, _, _, pw| {
                *oc_seen_pw_c.lock().unwrap_or_else(PoisonError::into_inner) = Some(pw);
                oc_noted_c.clone()
            }));

        // Codex shadow home preparation & CODEX_HOME override.
        drop(engines.start(&Launch {
            instance: Some("cdx-work".to_owned()),
            ..Launch::default()
        }));
        let cdx_launch = codex_noted.last();
        assert!(
            cdx_launch
                .set_env
                .contains(&("CODEX_HOME".to_owned(), shadow_codex.display().to_string()))
        );
        assert!(shadow_codex.join("config.toml").exists());
        assert!(!shadow_codex.join("auth.json").exists());

        // OpenCode password fetched from secret store, not args.
        drop(engines.start(&Launch {
            instance: Some("oc-local".to_owned()),
            ..Launch::default()
        }));
        assert_eq!(
            *oc_seen_pw.lock().unwrap_or_else(PoisonError::into_inner),
            Some(Some("oc-pw-99".to_owned()))
        );

        // Registry ACP isolation: clear_env, isolated HOME, minimal env, sandbox fields.
        drop(engines.start(&Launch {
            instance: Some("reg-acp".to_owned()),
            set_env: vec![("OPENSECOND_SESSION".to_owned(), "r-001".to_owned())],
            remove_env: vec!["SHOULD_BE_CLEARED".to_owned()],
            ..Launch::default()
        }));
        let reg_launch = acp_noted.last();
        assert!(reg_launch.clear_env);
        assert_eq!(reg_launch.remove_env, Vec::<String>::new());
        assert_eq!(reg_launch.sandbox, Some(SandboxMode::Auto));
        assert!(
            reg_launch
                .sandbox_home
                .as_ref()
                .is_some_and(|p| p.ends_with("homes/reg-acp"))
        );
        assert!(
            reg_launch
                .sandbox_install_dir
                .as_ref()
                .is_some_and(|p| p.ends_with("tools/amp/1.0.0"))
        );
        assert!(
            reg_launch
                .set_env
                .contains(&("AMP_TOKEN".to_owned(), "amp-secret".to_owned()))
        );
        assert!(
            reg_launch
                .set_env
                .contains(&("OPENSECOND_SESSION".to_owned(), "r-001".to_owned()))
        );
        assert!(reg_launch.set_env.iter().any(|(k, _)| k == "HOME"));

        // Claude auto_compact_window propagated to Launch & env.
        drop(engines.start(&Launch {
            instance: Some("c-work".to_owned()),
            ..Launch::default()
        }));
        let claude_launch = claude.last();
        assert_eq!(claude_launch.auto_compact_window, Some(450_000));
        assert!(claude_launch.set_env.contains(&(
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_owned(),
            "450000".to_owned()
        )));
    }
}
