//! Guided engine setup: when a device can't run a model because its engine is missing (Gemini's
//! command line, Claude Code) or not signed in, the owner asks for it to be set up from the
//! model picker and the server does it over the device's runner, with no terminal:
//!
//! 1. **Check** the device (`GET /engines/doctor` on its runner: system, tools, engines).
//! 2. **Install** the missing command line with a recipe from a fixed list. The built-in AI
//!    (Ember Lite by default, `X-Ember-Purpose: setup`, or the owner's own model) picks the recipe
//!    from the device's report and, after a failed try, the next one or none; with built-in AI
//!    off or local, or Ember Lite not signed in, the official installer is used. The model only
//!    ever picks a word from the list; the runner maps it to a fixed command.
//! 3. **Configure** and **verify**: the runner finds the binary, switches it on and checks its
//!    version; the server re-reads the device's engines so the model unlocks.
//! 4. **Sign in** when Claude Code or the Codex CLI needs it: the page to sign in on (and, for
//!    Codex's device sign-in, the one-time code) is handed to the apps.
//! 5. **Bind**: a Space selected before signing in gets every account of that engine on the
//!    device once it is ready (the same Space bindings `PATCH /api/connections/{id}` writes).
//!
//! A job that fails carries a typed [`EngineSetupErrorCode`] next to its plain sentence.
//!
//! Bounded throughout: two install tries at most, one job per device at a time, and a time
//! limit on every wait. Nothing secret is kept in a job: install output stays on the runner
//! and links' query strings are cut there.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use opensecond_api::engine_setup::{
    EngineSetupErrorCode, EngineSetupJob, EngineSetupState, EngineSetupStep, EngineSetupStepState,
    SetupEngine,
};
use opensecond_api::time::Timestamp;
use serde_json::{Value, json};

use crate::services::builtin_ai::BuiltinAi;
use crate::services::runner_api::{RunnerError, Verb};

/// Install tries at most.
const MAX_TRIES: usize = 2;
/// How long one runner job is followed before the server gives up on it.
const INSTALL_WAIT: Duration = Duration::from_mins(8);
/// How long a sign-in is waited for.
const SIGN_IN_WAIT: Duration = Duration::from_mins(10);
/// How often a runner job is read.
const POLL: Duration = Duration::from_millis(1500);
/// How long the built-in AI may think about a recipe.
const LITE_WAIT: Duration = Duration::from_secs(20);
/// Jobs kept for reading.
const KEPT: usize = 16;

/// The runner calls setup makes, and the engines refresh after it.
pub trait SetupRunner: Send + Sync + std::fmt::Debug {
    /// One request to `machine`'s runner.
    fn call<'a>(
        &'a self,
        machine: &'a str,
        verb: Verb,
        path: &'a str,
        body: Option<Value>,
    ) -> BoxFuture<'a, Result<Value, RunnerError>>;

    /// Re-reads `machine`'s engines and accounts.
    fn refresh<'a>(&'a self, machine: &'a str) -> BoxFuture<'a, ()>;
}

impl SetupRunner for crate::services::runners::RunnerService {
    fn call<'a>(
        &'a self,
        machine: &'a str,
        verb: Verb,
        path: &'a str,
        body: Option<Value>,
    ) -> BoxFuture<'a, Result<Value, RunnerError>> {
        Box::pin(self.runner_call(machine, verb, path, body))
    }

    fn refresh<'a>(&'a self, machine: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Err(error) = self.refresh_accounts(machine).await {
                tracing::warn!(%machine, %error, "re-reading a device's engines after setup");
            }
        })
    }
}

/// Binds the accounts a setup signed in to the Spaces selected before it started.
pub trait SpaceBinder: Send + Sync + std::fmt::Debug {
    /// Binds every account on `machine` whose provider driver is `driver` to `spaces`; how many.
    fn bind<'a>(
        &'a self,
        machine: &'a str,
        driver: &'a str,
        spaces: &'a [i64],
    ) -> BoxFuture<'a, Result<usize, String>>;
}

/// The server's own binder: the device's provider instances, bound through the connections'
/// Space bindings.
#[derive(Clone, Debug)]
pub struct AppSpaces(pub crate::app::AppState);

impl SpaceBinder for AppSpaces {
    fn bind<'a>(
        &'a self,
        machine: &'a str,
        driver: &'a str,
        spaces: &'a [i64],
    ) -> BoxFuture<'a, Result<usize, String>> {
        Box::pin(async move {
            let app = &self.0;
            let spaces: Vec<opensecond_core::SpaceId> = spaces
                .iter()
                .copied()
                .map(opensecond_core::SpaceId::new)
                .collect();
            let mut bound = 0;
            for instance in app.providers().page().await.instances {
                if instance.device != machine || instance.driver.as_str() != driver {
                    continue;
                }
                let source = crate::services::connections::catalog::Source::Provider {
                    device: instance.device.clone(),
                    instance: instance.id.clone(),
                };
                let Some(connections) = app.connections() else {
                    return Err("Connections service unavailable.".to_owned());
                };
                connections
                    .bind_spaces(&source, &spaces)
                    .await
                    .map_err(|e| e.to_string())?;
                bound += 1;
            }
            Ok(bound)
        })
    }
}

/// Why a setup can't start.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    /// No such device, or no such job.
    #[error("{0}")]
    NotFound(String),
    /// A setup runs on the device already.
    #[error("A setup is already running on {0}")]
    Busy(String),
}

/// The server's setup jobs.
#[derive(Clone)]
pub struct EngineSetupService {
    runner: Arc<dyn SetupRunner>,
    ai: BuiltinAi,
    jobs: Arc<Mutex<Vec<Arc<Mutex<EngineSetupJob>>>>>,
    poll: Duration,
}

impl std::fmt::Debug for EngineSetupService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineSetupService").finish_non_exhaustive()
    }
}

impl EngineSetupService {
    /// Setup over `runner`, asking the built-in AI setting `ai`.
    #[must_use]
    pub fn new(runner: Arc<dyn SetupRunner>, ai: BuiltinAi) -> Self {
        Self {
            runner,
            ai,
            jobs: Arc::default(),
            poll: POLL,
        }
    }

    /// The same, reading runner jobs every `poll` (tests).
    #[must_use]
    pub fn polling(mut self, poll: Duration) -> Self {
        self.poll = poll;
        self
    }

    /// Starts setting up `engine` on `machine` (named `label` for people); its job. Once it is
    /// ready, `binder` binds the engine's accounts there to `spaces` (checked by the caller).
    ///
    /// # Errors
    ///
    /// [`SetupError::Busy`] while one runs there.
    pub fn start(
        &self,
        machine: &str,
        label: &str,
        engine: SetupEngine,
        spaces: Vec<i64>,
        binder: Option<Arc<dyn SpaceBinder>>,
    ) -> Result<EngineSetupJob, SetupError> {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if jobs.iter().any(|j| {
            let j = j.lock().unwrap_or_else(PoisonError::into_inner);
            j.machine.as_str() == machine
                && matches!(
                    j.state,
                    EngineSetupState::Running | EngineSetupState::SignIn
                )
        }) {
            return Err(SetupError::Busy(label.to_owned()));
        }
        let job = EngineSetupJob {
            job_id: new_id(),
            machine: machine.to_owned().into(),
            device_label: label.to_owned(),
            engine,
            state: EngineSetupState::Running,
            steps: first_steps(label, engine),
            sign_in_url: None,
            sign_in_code: None,
            message: None,
            error_code: None,
            spaces,
            started_at: now(),
            finished_at: None,
        };
        let shared = Arc::new(Mutex::new(job.clone()));
        jobs.push(Arc::clone(&shared));
        let excess = jobs.len().saturating_sub(KEPT);
        jobs.drain(..excess);
        drop(jobs);
        let this = self.clone();
        tokio::spawn(async move { this.run(shared, binder).await });
        Ok(job)
    }

    /// The job `id` on `machine`.
    ///
    /// # Errors
    ///
    /// [`SetupError::NotFound`].
    pub fn job(&self, machine: &str, id: &str) -> Result<EngineSetupJob, SetupError> {
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|j| j.lock().unwrap_or_else(PoisonError::into_inner).clone())
            .find(|j| j.job_id == id && j.machine.as_str() == machine)
            .ok_or_else(|| SetupError::NotFound("No such setup".to_owned()))
    }

    async fn run(&self, job: Arc<Mutex<EngineSetupJob>>, binder: Option<Arc<dyn SpaceBinder>>) {
        let (machine, engine, label, spaces) = {
            let j = job.lock().unwrap_or_else(PoisonError::into_inner);
            (
                j.machine.as_str().to_owned(),
                j.engine,
                j.device_label.clone(),
                j.spaces.clone(),
            )
        };
        let outcome = self.drive(&job, &machine, engine, &label).await;
        self.runner.refresh(&machine).await;
        if outcome.is_ok()
            && !spaces.is_empty()
            && let Some(binder) = binder
        {
            // The accounts it signed in go to the Spaces selected before it started.
            if let Err(error) = binder.bind(&machine, engine.runner_engine(), &spaces).await {
                tracing::warn!(%machine, %error, "binding a set-up engine's accounts to their Spaces");
            }
        }
        let mut j = job.lock().unwrap_or_else(PoisonError::into_inner);
        match outcome {
            Ok(()) => {
                j.state = EngineSetupState::Ready;
                for step in &mut j.steps {
                    if matches!(
                        step.state,
                        EngineSetupStepState::Todo | EngineSetupStepState::Doing
                    ) {
                        step.state = EngineSetupStepState::Done;
                    }
                }
                if let Some(finish) = j.steps.iter_mut().find(|s| s.id == "finish") {
                    "Ready".clone_into(&mut finish.title);
                }
                j.sign_in_url = None;
                j.sign_in_code = None;
                j.message = Some(format!("{} is ready on {label}.", engine.product()));
            }
            Err(Stopped { code, why }) => {
                j.state = EngineSetupState::Failed;
                for step in &mut j.steps {
                    if step.state == EngineSetupStepState::Doing {
                        step.state = EngineSetupStepState::Failed;
                    }
                }
                j.message = Some(why);
                j.error_code = code;
            }
        }
        j.finished_at = Some(now());
    }

    async fn drive(
        &self,
        job: &Mutex<EngineSetupJob>,
        machine: &str,
        engine: SetupEngine,
        label: &str,
    ) -> Result<(), Stopped> {
        step(job, "check", EngineSetupStepState::Doing, None);
        let doctor = self
            .runner
            .call(machine, Verb::Get, "/engines/doctor", None)
            .await
            .map_err(|e| {
                Stopped::coded(
                    EngineSetupErrorCode::RunnerUnreachable,
                    format!("Couldn't reach {label}: {e}"),
                )
            })?;
        let report = Report::of(&doctor, engine);
        step(
            job,
            "check",
            EngineSetupStepState::Done,
            Some(format!("{} · {}", pretty_os(&report.os), report.arch)),
        );

        let mut tried: Vec<(String, String)> = Vec::new();
        let mut recipe = if report.installed {
            step(
                job,
                "install",
                EngineSetupStepState::Skipped,
                Some("Already installed".to_owned()),
            );
            "none".to_owned()
        } else {
            step(job, "install", EngineSetupStepState::Doing, None);
            self.pick(&report, &tried, job)
                .await
                .map_err(|why| Stopped::coded(EngineSetupErrorCode::InstallFailed, why))?
        };
        loop {
            let started = self
                .runner
                .call(
                    machine,
                    Verb::Post,
                    "/engines/setup",
                    Some(json!({ "engine": engine.runner_engine(), "recipe": recipe })),
                )
                .await
                .map_err(|e| {
                    Stopped::coded(
                        EngineSetupErrorCode::RunnerUnreachable,
                        format!("{label} couldn't start the setup: {e}"),
                    )
                })?;
            let id = started
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| Stopped {
                    code: None,
                    why: format!("{label} didn't start the setup"),
                })?
                .to_owned();
            match self.follow(job, machine, &id).await {
                Ok(()) => return Ok(()),
                Err(Followed::Failed { phase, error, code }) if phase == "installing" => {
                    let code = code.or(Some(EngineSetupErrorCode::InstallFailed));
                    tried.push((recipe.clone(), error.clone()));
                    if tried.len() >= MAX_TRIES {
                        return Err(Stopped {
                            code,
                            why: self.explain(engine, label, &error).await,
                        });
                    }
                    match self.pick(&report, &tried, job).await {
                        Ok(next) => recipe = next,
                        Err(_) => {
                            return Err(Stopped {
                                code,
                                why: self.explain(engine, label, &error).await,
                            });
                        }
                    }
                }
                Err(Followed::Failed { error, code, .. }) => {
                    return Err(Stopped {
                        code,
                        why: self.explain(engine, label, &error).await,
                    });
                }
                Err(Followed::Gone(stopped)) => return Err(stopped),
            }
        }
    }

    /// The recipe to try next: the built-in AI's pick among those that fit the device and weren't
    /// tried, or the first of them.
    async fn pick(
        &self,
        report: &Report,
        tried: &[(String, String)],
        job: &Mutex<EngineSetupJob>,
    ) -> Result<String, String> {
        let left: Vec<&str> = report
            .recipes()
            .into_iter()
            .filter(|r| !tried.iter().any(|(t, _)| t == r))
            .collect();
        let Some(first) = left.first().copied() else {
            return Err("There's no other way to install it on this device".to_owned());
        };
        let asked = json!({
            "engine": report.tool,
            "os": report.os,
            "arch": report.arch,
            "tools": report.tools,
            "allowed": left,
            "tried": tried.iter().map(|(r, e)| json!({ "recipe": r, "error": e })).collect::<Vec<_>>(),
        });
        let messages = json!([
            { "role": "system", "content": SETUP_PROMPT },
            { "role": "user", "content": asked.to_string() },
        ]);
        let answer = self
            .ai
            .complete("setup", messages, 200, true, LITE_WAIT)
            .await
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(text.trim()).ok());
        let picked = answer
            .as_ref()
            .and_then(|a| a.get("recipe"))
            .and_then(Value::as_str)
            .filter(|r| left.contains(r));
        if answer
            .as_ref()
            .and_then(|a| a.get("recipe"))
            .and_then(Value::as_str)
            == Some("stop")
            && !tried.is_empty()
        {
            return Err("Ember stopped: no other install fits this device".to_owned());
        }
        if let Some(say) = answer
            .as_ref()
            .and_then(|a| a.get("say"))
            .and_then(Value::as_str)
            .map(|s| s.chars().take(160).collect::<String>())
            .filter(|s| !s.trim().is_empty())
        {
            step(job, "install", EngineSetupStepState::Doing, Some(say));
        }
        Ok(picked.unwrap_or(first).to_owned())
    }

    /// `error` in one plain sentence (the built-in AI's, when it can).
    async fn explain(&self, engine: SetupEngine, label: &str, error: &str) -> String {
        let plain = format!("{} couldn't be set up on {label}: {error}", engine.tool());
        let messages = json!([
            { "role": "system", "content": EXPLAIN_PROMPT },
            { "role": "user", "content": json!({ "tool": engine.tool(), "device": label, "error": error }).to_string() },
        ]);
        match self
            .ai
            .complete("setup", messages, 120, false, LITE_WAIT)
            .await
        {
            Ok(text) if !text.trim().is_empty() => text.trim().chars().take(240).collect(),
            _ => plain,
        }
    }

    /// Follows the runner's job `id` until it is done, failed, or out of time.
    async fn follow(
        &self,
        job: &Mutex<EngineSetupJob>,
        machine: &str,
        id: &str,
    ) -> Result<(), Followed> {
        let started = Instant::now();
        let mut signing_since: Option<Instant> = None;
        loop {
            tokio::time::sleep(self.poll).await;
            let view = self
                .runner
                .call(machine, Verb::Get, &format!("/engines/setup/{id}"), None)
                .await
                .map_err(|e| {
                    Followed::Gone(Stopped::coded(
                        EngineSetupErrorCode::RunnerUnreachable,
                        format!("Lost touch with the device: {e}"),
                    ))
                })?;
            let phase = view.get("phase").and_then(Value::as_str).unwrap_or("");
            apply_phase(job, phase, &view);
            match phase {
                "done" => return Ok(()),
                "failed" => {
                    let error = view
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("it stopped")
                        .to_owned();
                    let failed_phase = {
                        let j = job.lock().unwrap_or_else(PoisonError::into_inner);
                        if j.steps
                            .iter()
                            .any(|s| s.id == "install" && s.state == EngineSetupStepState::Doing)
                        {
                            "installing"
                        } else {
                            "after"
                        }
                    };
                    let code = view
                        .get("errorCode")
                        .and_then(Value::as_str)
                        .and_then(EngineSetupErrorCode::parse);
                    return Err(Followed::Failed {
                        phase: failed_phase.to_owned(),
                        error,
                        code,
                    });
                }
                "signing_in" => {
                    let since = *signing_since.get_or_insert_with(Instant::now);
                    if since.elapsed() > SIGN_IN_WAIT {
                        return Err(Followed::Gone(Stopped::coded(
                            EngineSetupErrorCode::LoginTimeout,
                            "The sign-in wasn't finished in time; try again when you're ready",
                        )));
                    }
                }
                _ => {
                    if started.elapsed() > INSTALL_WAIT {
                        return Err(Followed::Gone(Stopped::coded(
                            EngineSetupErrorCode::InstallFailed,
                            "The setup took too long and was stopped",
                        )));
                    }
                }
            }
        }
    }
}

enum Followed {
    Failed {
        phase: String,
        error: String,
        code: Option<EngineSetupErrorCode>,
    },
    Gone(Stopped),
}

/// Why a job stopped: its typed code, when known, and its plain sentence.
#[derive(Debug)]
struct Stopped {
    code: Option<EngineSetupErrorCode>,
    why: String,
}

impl Stopped {
    fn coded(code: EngineSetupErrorCode, why: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            why: why.into(),
        }
    }
}

/// What the built-in AI is told when it picks a recipe.
const SETUP_PROMPT: &str = r#"You help set up a coding tool on the owner's computer, with no terminal for them. You get a JSON report: the tool, the computer's system and architecture, which helper programs it has, the install recipes allowed, and any recipes already tried with their errors. Answer with exactly one JSON object and nothing else:
{"recipe": one id from "allowed", or "stop" when none fits, "say": one short, friendly sentence for the owner saying what you're doing, with no technical words}
Prefer "official_script". After a failure, pick a different allowed recipe only if the report suggests it will work."#;

/// What the built-in AI is told when it explains a failure.
const EXPLAIN_PROMPT: &str = "Explain in one short, plain sentence for a non-technical person why installing the tool on their device failed and what they could do next. No jargon, no commands, no file paths.";

/// The device as setup reads its report.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Report {
    os: String,
    arch: String,
    tools: Value,
    installed: bool,
    tool: &'static str,
    engine: SetupEngine,
}

impl Report {
    fn of(doctor: &Value, engine: SetupEngine) -> Self {
        let text = |p: &str| {
            doctor
                .pointer(p)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let yes = |p: &str| doctor.pointer(p).and_then(Value::as_bool).unwrap_or(false);
        let installed = match engine {
            SetupEngine::Claude => yes("/engines/claude/installed"),
            SetupEngine::Acp | SetupEngine::Antigravity => yes("/engines/acp/found/installed"),
            SetupEngine::Codex => yes("/engines/codex/installed"),
        };
        Self {
            os: text("/os"),
            arch: text("/arch"),
            tools: doctor.get("tools").cloned().unwrap_or_else(|| json!({})),
            installed,
            tool: engine.tool(),
            engine,
        }
    }

    /// The recipes that fit the device, best first.
    fn recipes(&self) -> Vec<&'static str> {
        let has = |tool: &str| {
            self.tools
                .get(tool)
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let windows = self.os == "windows";
        let unknown = self.tools.as_object().is_none_or(serde_json::Map::is_empty);
        let mut out = Vec::new();
        // The Codex CLI has no official install script: npm only.
        if self.engine != SetupEngine::Codex
            && ((windows && has("powershell"))
                || (!windows && has("curl") && has("bash"))
                || unknown)
        {
            out.push("official_script");
        }
        if matches!(self.engine, SetupEngine::Claude | SetupEngine::Codex)
            && (has("npm") || (self.engine == SetupEngine::Codex && unknown))
        {
            out.push("npm_global");
        }
        out
    }
}

fn pretty_os(os: &str) -> String {
    match os {
        "macos" => "macOS".to_owned(),
        "linux" => "Linux".to_owned(),
        "windows" => "Windows".to_owned(),
        other => other.to_owned(),
    }
}

fn first_steps(label: &str, engine: SetupEngine) -> Vec<EngineSetupStep> {
    [
        ("check", format!("Checking {label}")),
        ("install", format!("Installing {}", engine.tool())),
        ("configure", "Configuring device".to_owned()),
        ("verify", "Verifying".to_owned()),
        ("finish", "Ready".to_owned()),
    ]
    .into_iter()
    .map(|(id, title)| EngineSetupStep {
        id: id.to_owned(),
        title,
        state: EngineSetupStepState::Todo,
        detail: None,
    })
    .collect()
}

fn step(
    job: &Mutex<EngineSetupJob>,
    id: &str,
    state: EngineSetupStepState,
    detail: Option<String>,
) {
    let mut j = job.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(s) = j.steps.iter_mut().find(|s| s.id == id) {
        s.state = state;
        if detail.is_some() {
            s.detail = detail;
        }
    }
}

/// The steps as the runner's `phase` puts them.
fn apply_phase(job: &Mutex<EngineSetupJob>, phase: &str, view: &Value) {
    let order = ["install", "configure", "verify", "finish"];
    let at = match phase {
        "installing" => 0,
        "configuring" => 1,
        "verifying" => 2,
        "signing_in" | "done" => 3,
        _ => return,
    };
    let mut j = job.lock().unwrap_or_else(PoisonError::into_inner);
    for (i, id) in order.iter().enumerate() {
        if let Some(s) = j.steps.iter_mut().find(|s| s.id == *id) {
            if s.state == EngineSetupStepState::Skipped {
                continue;
            }
            s.state = match i.cmp(&at) {
                std::cmp::Ordering::Less => EngineSetupStepState::Done,
                std::cmp::Ordering::Equal => EngineSetupStepState::Doing,
                std::cmp::Ordering::Greater => EngineSetupStepState::Todo,
            };
        }
    }
    if let Some(version) = view.get("version").and_then(Value::as_str)
        && let Some(s) = j.steps.iter_mut().find(|s| s.id == "verify")
    {
        s.detail = Some(version.to_owned());
    }
    if phase == "signing_in" {
        j.state = EngineSetupState::SignIn;
        if let Some(finish) = j.steps.iter_mut().find(|s| s.id == "finish") {
            "Sign in to finish".clone_into(&mut finish.title);
        }
        j.sign_in_url = view
            .get("signInUrl")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned);
        j.sign_in_code = view
            .get("signInCode")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty() && c.len() <= 32)
            .map(str::to_owned);
        j.message = Some(format!(
            "Sign in to {} to finish setting it up on {}.",
            j.engine.product(),
            j.device_label
        ));
    } else if j.state == EngineSetupState::SignIn {
        j.state = EngineSetupState::Running;
    }
}

fn now() -> Timestamp {
    Timestamp::new(jiff::Timestamp::now().to_string())
}

fn new_id() -> String {
    use opensecond_core::RandomSource as _;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut b = [0u8; 8];
    if opensecond_core::OsRandom.fill(&mut b).is_err() {
        let nanos = jiff::Timestamp::now().subsec_nanosecond();
        b[..4].copy_from_slice(&nanos.to_le_bytes());
    }
    let mut id = String::from("es-");
    for x in b {
        id.push(char::from(HEX[usize::from(x >> 4)]));
        id.push(char::from(HEX[usize::from(x & 0x0f)]));
    }
    id
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    /// A runner whose install fails `fails` times, then works; Claude then asks for sign-in
    /// once before it is done.
    #[derive(Debug, Default)]
    struct FakeRunner {
        fails: usize,
        installed: bool,
        sign_in: bool,
        /// With `sign_in`, the runner says `signing_in` until the test lets it finish.
        release_sign_in: AtomicBool,
        starts: Mutex<Vec<Value>>,
        reads: AtomicUsize,
        refreshed: AtomicUsize,
    }

    impl SetupRunner for FakeRunner {
        fn call<'a>(
            &'a self,
            _machine: &'a str,
            verb: Verb,
            path: &'a str,
            body: Option<Value>,
        ) -> BoxFuture<'a, Result<Value, RunnerError>> {
            Box::pin(async move {
                match (verb, path) {
                    (Verb::Get, "/engines/doctor") => Ok(json!({
                        "os": "linux", "arch": "x86_64",
                        "tools": { "curl": true, "bash": true, "npm": true },
                        "engines": {
                            "claude": { "installed": self.installed },
                            "codex": { "installed": self.installed },
                            "acp": { "enabled": false, "found": { "installed": self.installed } },
                        },
                    })),
                    (Verb::Post, "/engines/setup") => {
                        let mut starts = self.starts.lock().unwrap();
                        starts.push(body.unwrap());
                        Ok(json!({ "id": format!("s-{}", starts.len()) }))
                    }
                    (Verb::Get, p) => {
                        let tries = self.starts.lock().unwrap().len();
                        let n = self.reads.fetch_add(1, Ordering::SeqCst);
                        if tries <= self.fails {
                            return Ok(
                                json!({ "phase": "failed", "error": "download failed", "errorCode": "install_failed" }),
                            );
                        }
                        let _ = p;
                        Ok(if !self.sign_in {
                            json!({ "phase": "done", "version": "2.1.0" })
                        } else if n == 0 {
                            json!({ "phase": "verifying", "version": "2.1.0" })
                        } else if !self.release_sign_in.load(Ordering::SeqCst) {
                            json!({ "phase": "signing_in", "signInUrl": "https://example.com/sign-in", "signInCode": "ABCD-1234" })
                        } else {
                            json!({ "phase": "done", "version": "2.1.0" })
                        })
                    }
                    _ => Err(RunnerError::Refused("not found".to_owned())),
                }
            })
        }

        fn refresh<'a>(&'a self, _machine: &'a str) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                self.refreshed.fetch_add(1, Ordering::SeqCst);
            })
        }
    }

    async fn finished(service: &EngineSetupService, id: &str) -> EngineSetupJob {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let job = service.job("workstation", id).unwrap();
                if matches!(
                    job.state,
                    EngineSetupState::Ready | EngineSetupState::Failed
                ) {
                    return job;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the job never finished")
    }

    fn service(runner: Arc<FakeRunner>) -> EngineSetupService {
        let ai = BuiltinAi::new(
            &crate::config::FocusExtractorConfig::default(),
            std::path::Path::new("no-secrets-here"),
            &reqwest::Client::new(),
            crate::services::ember_lite::EmberLite::default(),
        );
        EngineSetupService::new(runner, ai).polling(Duration::from_millis(1))
    }

    #[tokio::test]
    async fn installs_with_the_official_script_without_a_sign_in() {
        let runner = Arc::new(FakeRunner::default());
        let service = service(Arc::clone(&runner));
        let job = service
            .start(
                "workstation",
                "Workstation",
                SetupEngine::Acp,
                Vec::new(),
                None,
            )
            .unwrap();
        assert_eq!(job.steps[0].title, "Checking Workstation");
        assert_eq!(job.steps[1].title, "Installing Gemini CLI");
        assert!(matches!(
            service.start(
                "workstation",
                "Workstation",
                SetupEngine::Acp,
                Vec::new(),
                None
            ),
            Err(SetupError::Busy(_))
        ));
        let done = finished(&service, &job.job_id).await;
        assert_eq!(done.state, EngineSetupState::Ready, "{done:?}");
        assert_eq!(
            done.message.as_deref(),
            Some("Gemini is ready on Workstation.")
        );
        assert!(
            done.steps
                .iter()
                .all(|s| s.state == EngineSetupStepState::Done)
        );
        assert_eq!(
            runner.starts.lock().unwrap()[0],
            json!({ "engine": "acp", "recipe": "official_script" })
        );
        assert_eq!(runner.refreshed.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_failed_install_tries_the_next_recipe_then_stops() {
        let runner = Arc::new(FakeRunner {
            fails: 5,
            ..FakeRunner::default()
        });
        let service = service(Arc::clone(&runner));
        let job = service
            .start(
                "workstation",
                "Workstation",
                SetupEngine::Claude,
                Vec::new(),
                None,
            )
            .unwrap();
        let done = finished(&service, &job.job_id).await;
        assert_eq!(done.state, EngineSetupState::Failed);
        let recipes: Vec<Value> = runner
            .starts
            .lock()
            .unwrap()
            .iter()
            .map(|s| s["recipe"].clone())
            .collect();
        assert_eq!(recipes, vec![json!("official_script"), json!("npm_global")]);
        assert!(done.message.unwrap().contains("download failed"));
        assert!(
            done.steps
                .iter()
                .any(|s| s.state == EngineSetupStepState::Failed)
        );
    }

    #[tokio::test]
    async fn an_installed_claude_skips_install_and_hands_back_the_sign_in() {
        let runner = Arc::new(FakeRunner {
            installed: true,
            sign_in: true,
            ..FakeRunner::default()
        });
        let service = service(Arc::clone(&runner));
        let job = service
            .start(
                "workstation",
                "Workstation",
                SetupEngine::Claude,
                Vec::new(),
                None,
            )
            .unwrap();
        // The runner stays on its sign-in until released, so the job waits there for us.
        let signing = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let now = service.job("workstation", &job.job_id).unwrap();
                if now.state == EngineSetupState::SignIn {
                    return now;
                }
                assert_ne!(now.state, EngineSetupState::Failed, "{now:?}");
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("the job never asked for a sign-in");
        assert_eq!(
            signing.sign_in_url.as_deref(),
            Some("https://example.com/sign-in")
        );
        assert!(signing.steps.iter().any(|s| s.title == "Sign in to finish"));
        runner.release_sign_in.store(true, Ordering::SeqCst);
        let done = finished(&service, &job.job_id).await;
        assert_eq!(done.state, EngineSetupState::Ready);
        assert_eq!(done.sign_in_url, None);
        assert_eq!(done.steps[1].state, EngineSetupStepState::Skipped);
        assert_eq!(runner.starts.lock().unwrap()[0]["recipe"], "none");
    }

    #[test]
    fn recipes_fit_the_device() {
        let doctor = json!({ "os": "windows", "tools": { "powershell": true, "npm": false } });
        assert_eq!(
            Report::of(&doctor, SetupEngine::Acp).recipes(),
            vec!["official_script"]
        );
        let bare = json!({ "os": "linux", "tools": { "curl": false, "bash": true, "npm": true } });
        assert_eq!(
            Report::of(&bare, SetupEngine::Claude).recipes(),
            vec!["npm_global"]
        );
        assert_eq!(
            Report::of(&bare, SetupEngine::Acp).recipes(),
            Vec::<&str>::new()
        );
    }

    /// Records what it was asked to bind.
    #[derive(Debug, Default)]
    struct FakeBinder {
        calls: Mutex<Vec<(String, String, Vec<i64>)>>,
    }

    impl SpaceBinder for FakeBinder {
        fn bind<'a>(
            &'a self,
            machine: &'a str,
            driver: &'a str,
            spaces: &'a [i64],
        ) -> BoxFuture<'a, Result<usize, String>> {
            Box::pin(async move {
                self.calls.lock().unwrap().push((
                    machine.to_owned(),
                    driver.to_owned(),
                    spaces.to_vec(),
                ));
                Ok(1)
            })
        }
    }

    #[tokio::test]
    async fn codex_hands_back_its_code_and_binds_its_accounts_once_ready() {
        let runner = Arc::new(FakeRunner {
            sign_in: true,
            ..FakeRunner::default()
        });
        let binder = Arc::new(FakeBinder::default());
        let service = service(Arc::clone(&runner));
        let job = service
            .start(
                "workstation",
                "Workstation",
                SetupEngine::Codex,
                vec![2],
                Some(Arc::clone(&binder) as Arc<dyn SpaceBinder>),
            )
            .unwrap();
        assert_eq!(job.steps[1].title, "Installing Codex CLI");
        assert_eq!(job.spaces, vec![2]);
        let signing = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let now = service.job("workstation", &job.job_id).unwrap();
                if now.state == EngineSetupState::SignIn {
                    return now;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("the job never asked for a sign-in");
        assert_eq!(signing.sign_in_code.as_deref(), Some("ABCD-1234"));
        assert_eq!(
            *binder.calls.lock().unwrap(),
            Vec::new(),
            "bound before ready"
        );
        runner.release_sign_in.store(true, Ordering::SeqCst);
        let done = finished(&service, &job.job_id).await;
        assert_eq!(done.state, EngineSetupState::Ready);
        assert_eq!(done.sign_in_code, None);
        assert_eq!(
            done.message.as_deref(),
            Some("Codex is ready on Workstation.")
        );
        assert_eq!(
            runner.starts.lock().unwrap()[0],
            json!({ "engine": "codex", "recipe": "npm_global" })
        );
        assert_eq!(
            *binder.calls.lock().unwrap(),
            vec![("workstation".to_owned(), "codex".to_owned(), vec![2])]
        );
    }

    #[tokio::test]
    async fn antigravity_is_the_runners_agy_engine() {
        let runner = Arc::new(FakeRunner::default());
        let binder = Arc::new(FakeBinder::default());
        let service = service(Arc::clone(&runner));
        let job = service
            .start(
                "workstation",
                "Workstation",
                SetupEngine::Antigravity,
                vec![3, 4],
                Some(Arc::clone(&binder) as Arc<dyn SpaceBinder>),
            )
            .unwrap();
        assert_eq!(job.steps[1].title, "Installing Antigravity CLI (agy)");
        let done = finished(&service, &job.job_id).await;
        assert_eq!(done.state, EngineSetupState::Ready, "{done:?}");
        assert_eq!(runner.starts.lock().unwrap()[0]["engine"], "acp");
        assert_eq!(
            *binder.calls.lock().unwrap(),
            vec![("workstation".to_owned(), "acp".to_owned(), vec![3, 4])]
        );
    }

    #[tokio::test]
    async fn a_failed_setup_says_why_in_a_code_and_binds_nothing() {
        let runner = Arc::new(FakeRunner {
            fails: 5,
            ..FakeRunner::default()
        });
        let binder = Arc::new(FakeBinder::default());
        let service = service(Arc::clone(&runner));
        let job = service
            .start(
                "workstation",
                "Workstation",
                SetupEngine::Codex,
                vec![2],
                Some(Arc::clone(&binder) as Arc<dyn SpaceBinder>),
            )
            .unwrap();
        let done = finished(&service, &job.job_id).await;
        assert_eq!(done.state, EngineSetupState::Failed);
        assert_eq!(done.error_code, Some(EngineSetupErrorCode::InstallFailed));
        assert_eq!(*binder.calls.lock().unwrap(), Vec::new());
    }

    #[test]
    fn codex_installs_from_npm_only() {
        let doctor = json!({ "os": "linux", "tools": { "curl": true, "bash": true, "npm": true } });
        assert_eq!(
            Report::of(&doctor, SetupEngine::Codex).recipes(),
            vec!["npm_global"]
        );
        let no_npm = json!({ "os": "linux", "tools": { "curl": true, "bash": true } });
        assert_eq!(
            Report::of(&no_npm, SetupEngine::Codex).recipes(),
            Vec::<&str>::new()
        );
        assert_eq!(
            Report::of(&no_npm, SetupEngine::Antigravity).recipes(),
            vec!["official_script"]
        );
        let installed = json!({ "engines": { "codex": { "installed": true } } });
        assert!(Report::of(&installed, SetupEngine::Codex).installed);
        assert!(!Report::of(&installed, SetupEngine::Antigravity).installed);
    }

    #[test]
    fn unknown_jobs_are_not_found() {
        let service = service(Arc::new(FakeRunner::default()));
        assert!(matches!(
            service.job("workstation", "nope"),
            Err(SetupError::NotFound(_))
        ));
    }
}
