//! Outward steps (push, merge, PR, release, deploy, a service restart) of workers and ultra
//! runs' leads. One goes through when the owner's request for the task (or its parent) names
//! it, when their OK for the task's outward steps was given (relayed by the assistant, their
//! Go ahead on the outward card, or their yes on any card of the task whose words name the step:
//! one job, one OK), or when every repository it touches is one the installation
//! lets through ([`super::GuardConfig::always_merge`]). Otherwise the server asks the owner
//! itself; the lead is told to wait ([`opensecond_core::guard::outward::WAITS`]).
//!
//! A command the rules can't be sure of (inline code, a script, a command on another machine:
//! [`rules::Reading::Unsure`]) goes to the assistant first: its judge model reads the command
//! and the script files it runs ([`rules::READ_ONLY_RULES`], [`rules::shown_files`]), and one
//! it reads as only reading, or as local work writing only where it may, runs. Only what it doesn't
//! (or a judge that is off, fails or takes longer than [`JUDGE_WAIT`]) asks the owner. Its
//! last verdicts are kept in memory, so a command run again isn't read again.
//!
//! The OKs are kept in the settings (`outwardOks`: task to the
//! line it says) until the task is closed after them ([`Guard::outward_ended`]).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::PoisonError;
use std::time::Duration;

use opensecond_core::MessageId;
use opensecond_core::guard::outward::{self as rules, Remotes};
use opensecond_core::message::Author;
use opensecond_core::task::{Status, TaskId, Who};
use opensecond_db::{DbError, SettingKey};

use super::{Guard, GuardError};

pub(crate) const OKS: SettingKey<BTreeMap<String, String>> = SettingKey::new("outwardOks");

/// How long the assistant's judge may take over one command: the gate answers the worker's
/// hook well inside its own time limit.
pub const JUDGE_WAIT: Duration = Duration::from_secs(25);

/// How many of the judge's verdicts are kept.
const VERDICTS_KEPT: usize = 200;

/// A folder's git remotes, as `owner/name` where they are GitHub's.
pub trait RepoRemotes: fmt::Debug + Send + Sync {
    /// The remotes of the repository at `dir`; none when it isn't one, or they can't be read.
    fn remotes(&self, dir: &str) -> Option<Vec<String>>;

    /// Whether `name` is a tag in the repository at `dir`; none when that can't be told.
    fn tag(&self, _dir: &str, _name: &str) -> Option<bool> {
        None
    }

    /// The branch the pull request `pr` of the GitHub repository `repo` merges into, asked
    /// from `dir`; none when that can't be told.
    fn pr_base(&self, _dir: &str, _repo: &str, _pr: &str) -> Option<String> {
        None
    }
}

/// `git -C <dir> remote -v`, given five seconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct GitRemotes;

impl RepoRemotes for GitRemotes {
    fn remotes(&self, dir: &str) -> Option<Vec<String>> {
        let (ok, stdout) = git(dir, &["remote", "-v"])?;
        if !ok {
            return None;
        }
        let text = String::from_utf8_lossy(&stdout);
        let mut urls: Vec<String> = Vec::new();
        for line in text.lines() {
            if let Some(url) = line.split_whitespace().nth(1) {
                let name = rules::repo_name(url).unwrap_or_else(|| url.to_owned());
                if !urls.contains(&name) {
                    urls.push(name);
                }
            }
        }
        (!urls.is_empty()).then_some(urls)
    }

    fn tag(&self, dir: &str, name: &str) -> Option<bool> {
        let tag = format!("refs/tags/{name}");
        let (ok, stdout) = git(dir, &["rev-parse", "--verify", "--quiet", &tag])?;
        // Found prints the tag's id; not found prints nothing and fails.
        Some(ok && !stdout.is_empty())
    }

    fn pr_base(&self, dir: &str, repo: &str, pr: &str) -> Option<String> {
        let (ok, stdout) = run(
            "gh",
            dir,
            &[
                "pr",
                "view",
                pr,
                "--repo",
                repo,
                "--json",
                "baseRefName",
                "--jq",
                ".baseRefName",
            ],
            Duration::from_secs(10),
        )?;
        let base = String::from_utf8_lossy(&stdout).trim().to_owned();
        (ok && !base.is_empty()).then_some(base)
    }
}

/// `git -C <dir> <args>`, given five seconds: whether it succeeded, and what it printed. None
/// when `dir` isn't a folder, git doesn't start or doesn't finish in time.
fn git(dir: &str, args: &[&str]) -> Option<(bool, Vec<u8>)> {
    let mut all = vec!["-C", dir];
    all.extend_from_slice(args);
    run("git", dir, &all, Duration::from_secs(5))
}

/// `program <args>` run in `dir`, given `wait`: whether it succeeded, and what it printed.
/// None when `dir` isn't a folder, the program doesn't start or doesn't finish in time.
fn run(program: &str, dir: &str, args: &[&str], wait: Duration) -> Option<(bool, Vec<u8>)> {
    if !std::path::Path::new(dir).is_dir() {
        return None;
    }
    let mut child = std::process::Command::new(program)
        .current_dir(dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Err(_) => return None,
            Ok(None) if std::time::Instant::now() > deadline => {
                if let Err(error) = child.kill() {
                    tracing::debug!(%error, program, "a lookup didn't stop");
                }
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let output = child.wait_with_output().ok()?;
    Some((output.status.success(), output.stdout))
}

/// [`Remotes`] for the rules: the home folder and a [`RepoRemotes`].
pub(super) struct Reader<'a> {
    pub(super) home: String,
    pub(super) remotes: &'a dyn RepoRemotes,
}

impl Remotes for Reader<'_> {
    fn home(&self) -> &str {
        &self.home
    }

    fn remotes(&self, dir: &str) -> Option<Vec<String>> {
        self.remotes.remotes(dir)
    }

    fn tag(&self, dir: &str, name: &str) -> Option<bool> {
        self.remotes.tag(dir, name)
    }

    fn pr_base(&self, dir: &str, repo: &str, pr: &str) -> Option<String> {
        self.remotes.pr_base(dir, repo, pr)
    }

    fn read_file(&self, path: &str) -> Option<String> {
        use std::io::Read as _;
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > 64 * 1024 {
            return None;
        }
        let mut buf = String::new();
        let read = file.take(64 * 1024 + 1).read_to_string(&mut buf).ok()?;
        (read <= 64 * 1024).then_some(buf)
    }
}

impl Guard {
    /// The owner's request for the task or one of its parents, when it names an outward step:
    /// the line that says it covers it.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn request_names(&self, task: TaskId) -> Result<Option<String>, DbError> {
        let mut id = Some(task);
        for _ in 0..8 {
            let Some(at) = id else { break };
            let Some(t) = self.task(at).await? else { break };
            if let Some(r) = self.requested(at).await?
                && let Some(msg) = r.msg
                && let Some(said) = self.inner.messages.get(MessageId::new(msg)).await?
                && said.author == Author::User
                && let Some(words) = rules::named(&said.text)
            {
                return Ok(Some(format!(
                    "their request for {} at {} (\"{words}\")",
                    at.key(),
                    self.hhmm(said.created_at)
                )));
            }
            id = t.parent;
        }
        Ok(None)
    }

    /// Keeps the owner's OK for the task's outward steps, `how` it was given.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn outward_ok(&self, task: TaskId, how: &str) -> Result<(), DbError> {
        let how = how.to_owned();
        self.inner
            .settings
            .update(&OKS, BTreeMap::new(), |all| {
                all.insert(task.get().to_string(), how);
            })
            .await
    }

    /// The task was closed (done or canceled, by the owner or its worker): the owner's OK for
    /// its outward steps ends with that job, and a reopened task asks again.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn outward_ended(&self, task: TaskId) -> Result<(), GuardError> {
        let removed = self
            .inner
            .settings
            .update(&OKS, BTreeMap::new(), |all| {
                all.remove(&task.get().to_string()).is_some()
            })
            .await?;
        if removed {
            self.inner
                .tasks
                .note(
                    task,
                    Who::Assistant,
                    "The owner's OK for its push, merge and deploy steps ended with the task; reopened, it asks again",
                    false,
                )
                .await?;
        }
        Ok(())
    }

    /// What covers the task's outward steps in the owner's own words, or none: their OK on the
    /// task or a parent (held until that task is closed after it), else their request naming
    /// it while the job has its grant. A canceled task holds none.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn covered_by(&self, task: TaskId) -> Result<Option<String>, GuardError> {
        // A configured agent's task (or no one's): no OK of the owner's covers it, so its
        // workers always have the gate and its policies decide each step.
        if self.not_the_owners(task).await? {
            return Ok(None);
        }
        match self.task(task).await? {
            None => return Ok(None),
            Some(t) if t.status == Status::Canceled => return Ok(None),
            Some(_) => {}
        }
        let oks = self.inner.settings.get_or(&OKS, BTreeMap::new()).await?;
        let mut id = Some(task);
        for _ in 0..8 {
            let Some(at) = id else { break };
            if let Some(ok) = oks.get(&at.get().to_string()) {
                return Ok(Some(ok.clone()));
            }
            id = self.task(at).await?.and_then(|t| t.parent);
        }
        if self.job_grant(task).await?.is_some() {
            return Ok(self.request_names(task).await?);
        }
        Ok(None)
    }

    /// Whether `repo` is one the installation always lets through.
    fn always(&self, repo: &str) -> bool {
        let repo = repo.to_lowercase();
        self.inner.config.always_merge.iter().any(|allowed| {
            let allowed = allowed.trim().to_lowercase();
            match allowed.strip_prefix("*/") {
                Some(name) => repo.rsplit('/').next() == Some(name),
                None => repo == allowed,
            }
        })
    }

    /// Whether `command` has an outward step at all.
    #[must_use]
    pub fn is_outward(&self, command: &str) -> bool {
        rules::is_outward(command, &self.home())
    }

    /// Whether every outward step of `command`, run in `cwd`, is in a repository always let
    /// through. Reads the folders' git remotes, off the async threads.
    pub async fn always_ok(&self, command: &str, cwd: &str) -> bool {
        if self.inner.config.always_merge.is_empty() {
            return false;
        }
        let guard = self.clone();
        let (command, cwd) = (command.to_owned(), cwd.to_owned());
        tokio::task::spawn_blocking(move || {
            let reader = Reader {
                home: guard.home(),
                remotes: guard.inner.remotes.as_ref(),
            };
            rules::always_ok(&command, &cwd, &reader, &|repo| guard.always(repo))
        })
        .await
        .unwrap_or(false)
    }

    /// Reads `command` (run in `cwd`) against the outward rules, inspecting local git
    /// remotes and small sourced env files off the async runtime.
    pub(super) async fn read_outward(&self, command: &str, cwd: &str) -> rules::Reading {
        let guard = self.clone();
        let (command, cwd) = (command.to_owned(), cwd.to_owned());
        let saved_command = command.clone();
        let saved_dir = cwd.clone();
        tokio::task::spawn_blocking(move || {
            let reader = Reader {
                home: guard.home(),
                remotes: guard.inner.remotes.as_ref(),
            };
            rules::reading_in(&command, Some(&cwd), &reader)
        })
        .await
        .unwrap_or_else(|error| {
            tracing::error!(%error, "an outward command couldn't be read");
            rules::Reading::Unsure(vec![rules::Step {
                what: rules::unsure::UNREAD.to_owned(),
                argv: vec![saved_command],
                dir: Some(saved_dir),
                repos: None,
            }])
        })
    }

    /// `steps` less an agent's internal ones: those that only take work to a work branch
    /// ([`rules::is_branch_work`]), staging previews ([`rules::is_staging_preview`]) and staging
    /// checks ([`rules::is_staging_check`]), read
    /// off the async threads (a tag is looked up in its repository).
    pub(super) async fn past_internal_work(&self, steps: Vec<rules::Step>) -> Vec<rules::Step> {
        let guard = self.clone();
        let kept = steps.clone();
        tokio::task::spawn_blocking(move || {
            let reader = Reader {
                home: guard.home(),
                remotes: guard.inner.remotes.as_ref(),
            };
            steps
                .into_iter()
                .filter(|step| {
                    !rules::is_branch_work(step, &reader)
                        && !rules::is_staging_preview(step)
                        && !rules::is_staging_check(step, &reader)
                })
                .collect()
        })
        .await
        .unwrap_or(kept)
    }

    /// The targets of `steps` when every one of them is exempt for `agent`
    /// ([`opensecond_core::approvals::exemption::exempt`], each step's kind and targets as the
    /// rules read them); none otherwise. Read off the async threads (a pull request's base is
    /// asked from GitHub).
    pub(super) async fn exempt_steps(
        &self,
        agent: &opensecond_core::agents::AgentId,
        exemptions: Vec<opensecond_core::approvals::Exemption>,
        steps: &[rules::Step],
    ) -> Option<Vec<String>> {
        if exemptions.is_empty() || steps.is_empty() {
            return None;
        }
        let guard = self.clone();
        let (agent, steps) = (agent.clone(), steps.to_vec());
        tokio::task::spawn_blocking(move || {
            let reader = Reader {
                home: guard.home(),
                remotes: guard.inner.remotes.as_ref(),
            };
            let mut all = Vec::new();
            for step in &steps {
                let kind = opensecond_core::approvals::steps::outward(Some(&[step.what.as_str()]));
                let targets = rules::step_targets(step, &reader);
                if !opensecond_core::approvals::exemption::exempt(
                    &agent,
                    &exemptions,
                    kind,
                    &targets,
                ) {
                    return None;
                }
                all.extend(targets);
            }
            Some(all)
        })
        .await
        .ok()
        .flatten()
    }

    /// A lead's shell command before it runs: none lets it through; otherwise what the lead is
    /// told, and the owner is asked (once, while that card is open) by `ask`. A command it
    /// can't be sure of is read by the assistant first ([`Self::assistant_reads_only`]).
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn hold_outward(
        &self,
        task: TaskId,
        command: &str,
        cwd: &str,
    ) -> Result<Option<&'static str>, GuardError> {
        let unsure = match self.read_outward(command, cwd).await {
            rules::Reading::Clear => return Ok(None),
            rules::Reading::Unsure(steps) => Some(steps),
            rules::Reading::Outward(_) => None,
        };
        if self.covered_by(task).await?.is_some() || self.always_ok(command, cwd).await {
            return Ok(None);
        }
        if let Some(steps) = unsure
            && self.assistant_reads_only(command, cwd, &steps, &[]).await
        {
            tracing::info!(
                task = %task.key(),
                command = %opensecond_core::guard::key_mask::mask(
                    &command.chars().take(160).collect::<String>(),
                    &[],
                    None
                ),
                "the assistant read a command the rules couldn't as only reading"
            );
            return Ok(None);
        }
        Ok(Some(rules::WAITS))
    }

    /// Whether the assistant's judge reads `command` (run in `cwd`, held as `held`) as only
    /// reading, or as local work that writes only in `cwd`, `own` (a task's work folder) or
    /// /tmp. It is shown the script files the command runs ([`rules::shown_files`]). No judge,
    /// no answer within [`JUDGE_WAIT`] or an answer that isn't a clear yes: no. Its verdicts
    /// are kept, so the same command over the same scripts isn't read twice.
    pub async fn assistant_reads_only(
        &self,
        command: &str,
        cwd: &str,
        held: &[rules::Step],
        own: &[String],
    ) -> bool {
        if !self.inner.judge.on() {
            return false;
        }
        let shown = {
            let guard = self.clone();
            let (held, cwd) = (held.to_vec(), cwd.to_owned());
            tokio::task::spawn_blocking(move || {
                let reader = Reader {
                    home: guard.home(),
                    remotes: guard.inner.remotes.as_ref(),
                };
                rules::shown_files(&held, &cwd, &reader)
            })
            .await
            .unwrap_or_default()
        };
        let key = rules::verdict_key(command, cwd, own, &shown);
        if let Some(seen) = self
            .inner
            .read_only
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, verdict)| *verdict)
        {
            return seen;
        }
        let prompt = rules::read_only_prompt(command, cwd, held, own, &shown);
        let said = tokio::time::timeout(
            JUDGE_WAIT,
            self.inner.judge.judge(rules::READ_ONLY_RULES, &prompt),
        )
        .await;
        let verdict = match said {
            Ok(Some(text)) => rules::read_verdict(&text),
            // No answer (or none in time) isn't kept: the next try asks again.
            Ok(None) | Err(_) => return false,
        };
        let mut kept = self
            .inner
            .read_only
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        kept.push((key, verdict));
        let extra = kept.len().saturating_sub(VERDICTS_KEPT);
        kept.drain(..extra);
        verdict
    }
}
