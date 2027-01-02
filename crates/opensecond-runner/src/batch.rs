//! Crash-surviving detached batch command executor for `opensecond-runner`.
//!
//! Runs batch build/test commands in their own process group with file-backed `io/out` and atomic
//! `io/exit` markers so in-flight jobs survive `opensecond-runner` restarts and hot-swaps on the
//! same boot. Logs are incrementally scrubbed through [`crate::mask::SecretAutomaton`] before
//! leaving the runner, and optional `keep_globs` artifacts are bundled into a size-capped tarball.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::mask::{SecretAutomaton, SecretMasker, expand_secret_patterns, secrets_fingerprint};

/// Default hard timeout when a request omits `max_secs` (12 hours).
pub const DEFAULT_MAX_SECS: u64 = 12 * 3600;

/// Extra grace seconds added to the run's own self-enforcing watchdog beyond `max_secs`.
const WATCHDOG_GRACE_SECS: u64 = 300;

/// Maximum artifact tarball size in bytes (256 MiB).
const MAX_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;

/// Maximum bytes returned by one `read_log` request (1 MiB).
const MAX_LOG_READ_BYTES: usize = 1024 * 1024;

/// Default per-repo cache trim target (4 GiB).
pub const DEFAULT_CACHE_REPO_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Default total cache trim target across all repos (8 GiB).
pub const DEFAULT_CACHE_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// CPU threshold (in cores) below which a running job counts as near-idle.
const NEAR_IDLE_CORES: f64 = 0.05;

/// Lifecycle state of a batch run on this runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BatchRunState {
    /// Currently executing (or leader still alive).
    Running,
    /// Completed with exit code 0.
    Done,
    /// Completed with non-zero exit code (including watchdog timeout 124).
    Failed,
    /// Cancelled via `POST /batch/runs/{id}/cancel`.
    Cancelled,
    /// Leader vanished without exit status, secret set changed on restart, or host rebooted.
    Lost,
}

impl BatchRunState {
    /// Returns `true` if the run is no longer executing.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }
}

/// How the working directory is prepared for a batch run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum BatchSource {
    /// Clean detached checkout of an exact git commit from a bare mirror.
    CleanCommit {
        /// Repository URL or `owner/repo` slug.
        repo: String,
        /// Exact commit SHA to check out.
        commit_sha: String,
        /// Optional ref hint (branch/tag) to fetch if the SHA is not directly fetchable.
        #[serde(default)]
        ref_hint: Option<String>,
    },
    /// Run inside an existing local workspace directory (or a clean temporary worktree when a
    /// base64-encoded unified git patch is supplied).
    WorkspaceSnapshot {
        /// Absolute path to the workspace directory on this runner.
        workspace_path: String,
        /// Optional base64-encoded unified patch applied to a clean detached worktree copy.
        #[serde(default)]
        patch_base64: Option<String>,
    },
}

/// Request payload for `POST /batch/runs`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchStartRequest {
    /// Globally unique run identifier (idempotent retry key).
    pub run_id: String,
    /// How to prepare the working directory.
    pub source: BatchSource,
    /// Shell command executed via `sh -c`.
    pub command: String,
    /// Additional non-secret environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Vault-resolved secrets injected into the run environment AND registered in the log masker.
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
    /// Hard wall-time limit in seconds (`0` or `None` uses [`DEFAULT_MAX_SECS`]).
    #[serde(default)]
    pub max_secs: Option<u64>,
    /// Relative paths or simple globs to bundle into `artifacts.tar.gz` on completion.
    #[serde(default)]
    pub keep_globs: Vec<String>,
    /// Optional cache key protected from LRU trimming while this run is active.
    #[serde(default)]
    pub cache_key: Option<String>,
    /// Optional `JOBQ_GPU` flag (`true` -> `"1"`, `false` -> `"0"`).
    #[serde(default)]
    pub gpu_granted: bool,
}

/// Public wire status for one batch run (`GET /batch/runs` and `GET /batch/runs/{id}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRunStatus {
    /// Run identifier.
    pub run_id: String,
    /// Current lifecycle state.
    pub state: BatchRunState,
    /// Process exit code when finished.
    pub exit_code: Option<i32>,
    /// Human-readable outcome or failure reason.
    pub outcome_reason: Option<String>,
    /// Unix timestamp (ms) when the run started.
    pub started_at_ms: i64,
    /// Unix timestamp (ms) when the run reached a terminal state.
    pub ended_at_ms: Option<i64>,
    /// Total masked log bytes currently available.
    pub masked_log_bytes: u64,
    /// Latest measured CPU usage in cores.
    pub cpu_cores: f64,
    /// Peak observed CPU usage in cores across the run.
    pub peak_cores: f64,
    /// Unix timestamp (ms) since when the run has been continuously near-idle (`< 0.05` cores).
    pub idle_since_ms: Option<i64>,
    /// Longest continuous near-idle stretch observed (ms).
    pub max_idle_ms: i64,
    /// Whether an artifact archive is available for download.
    pub artifact_ready: bool,
}

/// Chunk returned by `GET /batch/runs/{id}/log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchLogChunk {
    /// Run identifier.
    pub run_id: String,
    /// Byte offset where `data` starts in the masked log.
    pub offset: u64,
    /// Next byte offset to request.
    pub next_offset: u64,
    /// UTF-8 lossy masked log text for this chunk.
    pub text: String,
    /// Whether the run is terminal and no further bytes will ever be appended.
    pub eof: bool,
}

/// Error returned by [`BatchManager`] operations.
#[derive(Debug, thiserror::Error)]
pub enum BatchError {
    /// Caller supplied invalid input.
    #[error("{0}")]
    Invalid(String),
    /// Requested run does not exist.
    #[error("unknown batch run: {0}")]
    NotFound(String),
    /// Filesystem or process failure.
    #[error("batch I/O error: {0}")]
    Io(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRun {
    run_id: String,
    state: BatchRunState,
    command: String,
    workdir: PathBuf,
    cleanup_worktree_repo: Option<PathBuf>,
    cleanup_workdir: bool,
    run_dir: PathBuf,
    leader_pid: Option<u32>,
    leader_pgid: Option<i32>,
    started_at_ms: i64,
    ended_at_ms: Option<i64>,
    exit_code: Option<i32>,
    outcome_reason: Option<String>,
    max_secs: u64,
    keep_globs: Vec<String>,
    secrets_fingerprint: String,
    secrets_unreadable: bool,
    raw_offset: u64,
    masked_len: u64,
    peak_cores: f64,
    last_cores: f64,
    idle_since_ms: Option<i64>,
    max_idle_ms: i64,
    artifact_ready: bool,
    cache_key: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct BatchStateFile {
    boot_id: String,
    runs: BTreeMap<String, StoredRun>,
}

#[derive(Debug)]
struct ActiveMasker {
    masker: SecretMasker,
    raw_offset: u64,
}

#[derive(Debug)]
struct Inner {
    state: BatchStateFile,
    /// In-memory maskers for active runs (raw secret values are NEVER persisted to `state.json`).
    maskers: BTreeMap<String, ActiveMasker>,
    /// Previous Linux CPU jiffies sample per run for instantaneous core usage computation.
    prev_cpu: BTreeMap<String, (u64, i64)>,
}

/// Manages detached batch runs, secret-redacted log spooling, restart recovery, and LRU cache
/// trimming under `<runner_home>/batch`.
#[derive(Debug, Clone)]
pub struct BatchManager {
    root: PathBuf,
    runner_token_key: String,
    cache_repo_bytes: u64,
    cache_total_bytes: u64,
    inner: Arc<Mutex<Inner>>,
}

impl BatchManager {
    /// Opens or initializes `<runner_home>/batch`, recovering any still-running or newly-finished
    /// detached runs from the same OS boot.
    ///
    /// # Errors
    ///
    /// Returns [`BatchError::Io`] if the batch directory cannot be created.
    pub fn open(
        runner_home: &Path,
        runner_token_key: impl Into<String>,
    ) -> Result<Self, BatchError> {
        let root = runner_home.join("batch");
        create_private_dir(&root)?;
        create_private_dir(&root.join("runs"))?;
        create_private_dir(&root.join("repos"))?;
        create_private_dir(&root.join("caches"))?;

        let boot_id = current_boot_id();
        let state_path = root.join("state.json");
        let (mut state, unread_corrupt) = load_state_file(&state_path, &boot_id);
        let same_boot = state.boot_id == boot_id;
        state.boot_id = boot_id;

        let token_key = runner_token_key.into();
        let default_fp = secrets_fingerprint(
            &token_key,
            &expand_secret_patterns(std::slice::from_ref(&token_key)),
        );

        // Recover each persisted run.
        let now = now_ms();
        let mut maskers = BTreeMap::new();
        for run in state.runs.values_mut() {
            if run.state != BatchRunState::Running {
                continue;
            }
            if !same_boot {
                run.state = BatchRunState::Lost;
                run.ended_at_ms = Some(now);
                run.outcome_reason = Some("machine rebooted while run was active".to_owned());
                continue;
            }
            // If this run carried extra secrets beyond the runner token, we do not have their
            // plaintext after a restart, so do NOT re-read raw `io/out` past what was already
            // masked before restart.
            if run.secrets_fingerprint == default_fp {
                let auto = SecretAutomaton::from_raw_secrets(std::slice::from_ref(&token_key));
                maskers.insert(
                    run.run_id.clone(),
                    ActiveMasker {
                        masker: SecretMasker::new(auto),
                        raw_offset: run.raw_offset,
                    },
                );
            } else {
                run.secrets_unreadable = true;
            }

            if let Some(code) = read_exit_code(&run.run_dir.join("io/exit")) {
                if !run.secrets_unreadable {
                    drop(flush_masked_log(run, maskers.get_mut(&run.run_id), true));
                }
                finalize_run_with_exit(run, code, now);
            } else if run.leader_pid.is_some_and(is_pid_alive) {
                // Re-attach seamlessly on same boot!
                if !run.secrets_unreadable {
                    drop(flush_masked_log(run, maskers.get_mut(&run.run_id), false));
                }
            } else {
                if let Some(pgid) = run.leader_pgid {
                    terminate_process_group(pgid);
                }
                run.state = BatchRunState::Lost;
                run.ended_at_ms = Some(now);
                run.outcome_reason = Some("leader exited without status".to_owned());
            }
        }

        // Clean orphan run folders only when state.json was readable.
        if !unread_corrupt {
            let known: BTreeSet<String> = state.runs.keys().cloned().collect();
            if let Ok(entries) = fs::read_dir(root.join("runs")) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !known.contains(&name) {
                        drop(fs::remove_dir_all(entry.path()));
                    }
                }
            }
        }

        let manager = Self {
            root,
            runner_token_key: token_key,
            cache_repo_bytes: DEFAULT_CACHE_REPO_BYTES,
            cache_total_bytes: DEFAULT_CACHE_TOTAL_BYTES,
            inner: Arc::new(Mutex::new(Inner {
                state,
                maskers,
                prev_cpu: BTreeMap::new(),
            })),
        };
        drop(manager.save_state());
        Ok(manager)
    }

    /// Overrides the LRU cache byte targets (intended for tests or host configuration).
    #[must_use]
    pub const fn with_cache_limits(mut self, repo_bytes: u64, total_bytes: u64) -> Self {
        self.cache_repo_bytes = repo_bytes;
        self.cache_total_bytes = total_bytes;
        self
    }

    /// Starts a detached batch run (idempotent on `req.run_id`).
    ///
    /// # Errors
    ///
    /// Returns [`BatchError`] if input validation, checkout, or process launch fails.
    pub async fn start_run(&self, req: BatchStartRequest) -> Result<BatchRunStatus, BatchError> {
        validate_run_id(&req.run_id)?;
        if req.command.trim().is_empty() {
            return Err(BatchError::Invalid("command must not be empty".to_owned()));
        }

        // Idempotency check: if `run_id` already exists, return its current status.
        if let Some(existing) = self.get_run(&req.run_id) {
            return Ok(existing);
        }

        let run_dir = self.root.join("runs").join(&req.run_id);
        let io_dir = run_dir.join("io");
        create_private_dir(&run_dir)?;
        create_private_dir(&io_dir)?;

        let (workdir, cleanup_worktree_repo, cleanup_workdir) =
            self.prepare_workdir(&req.source, &run_dir).await?;

        // Build secret masker (runner token + vault secrets).
        let mut raw_secrets: Vec<String> = req.secrets.values().cloned().collect();
        if !self.runner_token_key.is_empty() {
            raw_secrets.push(self.runner_token_key.clone());
        }
        let patterns = expand_secret_patterns(&raw_secrets);
        let fp = secrets_fingerprint(&self.runner_token_key, &patterns);
        let automaton = SecretAutomaton::from_patterns(&patterns);

        let max_secs = req.max_secs.filter(|&s| s > 0).unwrap_or(DEFAULT_MAX_SECS);
        let watchdog_secs = max_secs.saturating_add(WATCHDOG_GRACE_SECS);

        // Pre-create empty output & masked log files with 0600 permissions.
        touch_private_file(&io_dir.join("out"))?;
        touch_private_file(&io_dir.join("masked.log"))?;

        let (leader_pid, proc_group_id) = spawn_detached_leader(
            &io_dir,
            &workdir,
            &req.command,
            watchdog_secs,
            &req.env,
            &req.secrets,
            req.gpu_granted,
        )?;

        let started_at_ms = now_ms();
        let stored = StoredRun {
            run_id: req.run_id.clone(),
            state: BatchRunState::Running,
            command: req.command,
            workdir,
            cleanup_worktree_repo,
            cleanup_workdir,
            run_dir,
            leader_pid: Some(leader_pid),
            leader_pgid: proc_group_id,
            started_at_ms,
            ended_at_ms: None,
            exit_code: None,
            outcome_reason: None,
            max_secs,
            keep_globs: req.keep_globs,
            secrets_fingerprint: fp,
            secrets_unreadable: false,
            raw_offset: 0,
            masked_len: 0,
            peak_cores: 0.0,
            last_cores: 0.0,
            idle_since_ms: None,
            max_idle_ms: 0,
            artifact_ready: false,
            cache_key: req.cache_key,
        };
        let status = to_status(&stored);

        {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| BatchError::Io("batch state lock poisoned".to_owned()))?;
            guard.state.runs.insert(req.run_id.clone(), stored);
            guard.maskers.insert(
                req.run_id,
                ActiveMasker {
                    masker: SecretMasker::new(automaton),
                    raw_offset: 0,
                },
            );
        }
        self.save_state()?;
        Ok(status)
    }

    /// Polls all active runs (refreshing exit state, CPU cores, idle streaks, masked logs, and
    /// artifacts) and returns the full list of known runs.
    #[must_use]
    pub fn list_runs(&self) -> Vec<BatchRunStatus> {
        self.refresh_all();
        let Ok(guard) = self.inner.lock() else {
            return Vec::new();
        };
        guard.state.runs.values().map(to_status).collect()
    }

    /// Refreshes and returns the status of one run, if found.
    #[must_use]
    pub fn get_run(&self, run_id: &str) -> Option<BatchRunStatus> {
        self.refresh_one(run_id);
        let guard = self.inner.lock().ok()?;
        guard.state.runs.get(run_id).map(to_status)
    }

    /// Reads masked log bytes for `run_id` starting at `offset` (up to `limit` bytes).
    ///
    /// # Errors
    ///
    /// Returns [`BatchError::NotFound`] or [`BatchError::Io`].
    pub fn read_log(
        &self,
        run_id: &str,
        offset: u64,
        limit: usize,
    ) -> Result<BatchLogChunk, BatchError> {
        self.refresh_one(run_id);
        let (masked_path, terminal) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| BatchError::Io("batch state lock poisoned".to_owned()))?;
            let run = guard
                .state
                .runs
                .get(run_id)
                .ok_or_else(|| BatchError::NotFound(run_id.to_owned()))?;
            (run.run_dir.join("io/masked.log"), run.state.is_terminal())
        };

        let clamped_limit = limit.clamp(1, MAX_LOG_READ_BYTES);
        let mut file = File::open(&masked_path)
            .map_err(|e| BatchError::Io(format!("open masked log: {e}")))?;
        let file_len = file
            .metadata()
            .map_err(|e| BatchError::Io(format!("stat masked log: {e}")))?
            .len();

        let start = offset.min(file_len);
        file.seek(SeekFrom::Start(start))
            .map_err(|e| BatchError::Io(format!("seek masked log: {e}")))?;

        let to_read = usize::try_from(file_len.saturating_sub(start))
            .unwrap_or(clamped_limit)
            .min(clamped_limit);
        let mut buf = vec![0u8; to_read];
        file.read_exact(&mut buf)
            .map_err(|e| BatchError::Io(format!("read masked log: {e}")))?;

        let next_offset = start.saturating_add(u64::try_from(buf.len()).unwrap_or(0));
        let eof = terminal && next_offset >= file_len;

        Ok(BatchLogChunk {
            run_id: run_id.to_owned(),
            offset: start,
            next_offset,
            text: String::from_utf8_lossy(&buf).into_owned(),
            eof,
        })
    }

    /// Cancels a running batch job (`SIGTERM` to process group, then `SIGKILL`).
    ///
    /// # Errors
    ///
    /// Returns [`BatchError::NotFound`] if the run does not exist.
    pub fn cancel_run(&self, run_id: &str) -> Result<BatchRunStatus, BatchError> {
        let now = now_ms();
        let (proc_group, leader_pid) = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| BatchError::Io("batch state lock poisoned".to_owned()))?;
            let run = guard
                .state
                .runs
                .get(run_id)
                .ok_or_else(|| BatchError::NotFound(run_id.to_owned()))?;
            if run.state.is_terminal() {
                return Ok(to_status(run));
            }
            (run.leader_pgid, run.leader_pid)
        };

        if let Some(pg) = proc_group {
            terminate_process_group(pg);
        } else if let Some(p) = leader_pid {
            terminate_pid(p);
        }

        let status = {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| BatchError::Io("batch state lock poisoned".to_owned()))?;
            let mut masker = guard.maskers.remove(run_id);
            let run = guard
                .state
                .runs
                .get_mut(run_id)
                .ok_or_else(|| BatchError::NotFound(run_id.to_owned()))?;
            if !run.secrets_unreadable {
                drop(flush_masked_log(run, masker.as_mut(), true));
            }
            run.state = BatchRunState::Cancelled;
            run.ended_at_ms = Some(now);
            run.outcome_reason = Some("cancelled".to_owned());
            cleanup_run_workdir(run);
            to_status(run)
        };
        drop(self.save_state());
        Ok(status)
    }

    /// Reads the artifact tarball bytes for a finished run, if `keep_globs` produced one.
    ///
    /// # Errors
    ///
    /// Returns [`BatchError::NotFound`] or [`BatchError::Io`].
    pub fn read_artifacts(&self, run_id: &str) -> Result<Option<Vec<u8>>, BatchError> {
        self.refresh_one(run_id);
        let path = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| BatchError::Io("batch state lock poisoned".to_owned()))?;
            let run = guard
                .state
                .runs
                .get(run_id)
                .ok_or_else(|| BatchError::NotFound(run_id.to_owned()))?;
            if !run.artifact_ready {
                return Ok(None);
            }
            run.run_dir.join("artifacts.tar.gz")
        };
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = fs::read(&path).map_err(|e| BatchError::Io(format!("read artifacts: {e}")))?;
        Ok(Some(bytes))
    }

    /// Removes a terminal run's local folder and state record after the server has persisted its
    /// final logs and artifacts, then runs LRU cache trimming.
    ///
    /// # Errors
    ///
    /// Returns [`BatchError::Invalid`] if the run is still active or [`BatchError::NotFound`].
    pub fn ack_delete(&self, run_id: &str) -> Result<(), BatchError> {
        self.refresh_one(run_id);
        let run_dir = {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| BatchError::Io("batch state lock poisoned".to_owned()))?;
            let Some(run) = guard.state.runs.get(run_id) else {
                return Err(BatchError::NotFound(run_id.to_owned()));
            };
            if !run.state.is_terminal() {
                return Err(BatchError::Invalid(format!(
                    "cannot delete active run {run_id}"
                )));
            }
            let dir = run.run_dir.clone();
            guard.state.runs.remove(run_id);
            guard.maskers.remove(run_id);
            guard.prev_cpu.remove(run_id);
            dir
        };
        drop(fs::remove_dir_all(&run_dir));
        drop(self.save_state());
        drop(self.trim_caches());
        Ok(())
    }

    /// Trims idle LRU cache directories under `<runner_home>/batch/caches/` respecting per-repo
    /// and global byte limits, excluding any cache keys currently held by running jobs.
    ///
    /// # Errors
    ///
    /// Returns [`BatchError::Io`] if the caches root cannot be scanned.
    pub fn trim_caches(&self) -> Result<usize, BatchError> {
        let busy_keys: BTreeSet<String> = self.inner.lock().map_or_default(|g| {
            g.state
                .runs
                .values()
                .filter(|r| !r.state.is_terminal())
                .filter_map(|r| r.cache_key.clone())
                .collect()
        });

        let caches_root = self.root.join("caches");
        trim_caches_in(
            &caches_root,
            &busy_keys,
            self.cache_repo_bytes,
            self.cache_total_bytes,
        )
    }

    fn refresh_all(&self) {
        let ids: Vec<String> = self
            .inner
            .lock()
            .map_or_default(|g| g.state.runs.keys().cloned().collect());
        for id in ids {
            self.refresh_one(&id);
        }
    }

    fn refresh_one(&self, run_id: &str) {
        let now = now_ms();
        let mut changed = false;
        {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            let Inner {
                state,
                maskers,
                prev_cpu,
            } = &mut *guard;
            let Some(run) = state.runs.get_mut(run_id) else {
                return;
            };
            if run.state != BatchRunState::Running {
                return;
            }

            // Sample CPU cores & update idle streak.
            if let Some(pid) = run.leader_pid
                && let Some(cores) = sample_run_cores(pid, run.leader_pgid, prev_cpu, run_id, now)
            {
                run.last_cores = cores;
                if cores > run.peak_cores {
                    run.peak_cores = cores;
                }
                if cores < NEAR_IDLE_CORES {
                    let since = *run.idle_since_ms.get_or_insert(now);
                    let stretch = now.saturating_sub(since);
                    if stretch > run.max_idle_ms {
                        run.max_idle_ms = stretch;
                    }
                } else {
                    run.idle_since_ms = None;
                }
            }

            // Check exit marker first (leader writes exit right before terminating).
            let exit_path = run.run_dir.join("io/exit");
            if let Some(code) = read_exit_code(&exit_path) {
                if !run.secrets_unreadable {
                    drop(flush_masked_log(run, maskers.get_mut(run_id), true));
                }
                finalize_run_with_exit(run, code, now);
                maskers.remove(run_id);
                prev_cpu.remove(run_id);
                changed = true;
            } else if run.leader_pid.is_some_and(is_pid_alive) {
                // Enforce server-side max timeout cleanly while runner is live.
                let elapsed_secs =
                    u64::try_from(now.saturating_sub(run.started_at_ms).max(0)).unwrap_or(0) / 1000;
                if elapsed_secs >= run.max_secs {
                    if let Some(pg) = run.leader_pgid {
                        terminate_process_group(pg);
                    } else if let Some(pid) = run.leader_pid {
                        terminate_pid(pid);
                    }
                    if !run.secrets_unreadable {
                        drop(flush_masked_log(run, maskers.get_mut(run_id), true));
                    }
                    run.state = BatchRunState::Failed;
                    run.exit_code = Some(124);
                    run.ended_at_ms = Some(now);
                    run.outcome_reason = Some(format!("past its max ({} s)", run.max_secs));
                    cleanup_run_workdir(run);
                    maskers.remove(run_id);
                    prev_cpu.remove(run_id);
                    changed = true;
                } else if !run.secrets_unreadable {
                    let before = run.masked_len;
                    drop(flush_masked_log(run, maskers.get_mut(run_id), false));
                    if run.masked_len != before {
                        changed = true;
                    }
                }
            } else {
                // Leader disappeared without writing exit.
                if let Some(pg) = run.leader_pgid {
                    terminate_process_group(pg);
                }
                if !run.secrets_unreadable {
                    drop(flush_masked_log(run, maskers.get_mut(run_id), true));
                }
                run.state = BatchRunState::Lost;
                run.ended_at_ms = Some(now);
                run.outcome_reason = Some("leader exited without status".to_owned());
                cleanup_run_workdir(run);
                maskers.remove(run_id);
                prev_cpu.remove(run_id);
                changed = true;
            }
        }
        if changed {
            drop(self.save_state());
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "handles clean-commit and workspace-snapshot checkout modes"
    )]
    async fn prepare_workdir(
        &self,
        source: &BatchSource,
        run_dir: &Path,
    ) -> Result<(PathBuf, Option<PathBuf>, bool), BatchError> {
        match source {
            BatchSource::CleanCommit {
                repo,
                commit_sha,
                ref_hint,
            } => {
                if repo.trim().is_empty() || commit_sha.trim().is_empty() {
                    return Err(BatchError::Invalid(
                        "clean_commit requires non-empty repo and commit_sha".to_owned(),
                    ));
                }
                let bare_dir = self
                    .root
                    .join("repos")
                    .join(format!("{}.git", sanitize_repo_slug(repo)));
                if !bare_dir.exists() {
                    let url = normalize_repo_url(repo);
                    run_git(
                        None,
                        &[
                            "clone",
                            "--bare",
                            "--filter=blob:none",
                            &url,
                            &bare_dir.display().to_string(),
                        ],
                    )
                    .await
                    .or_else(|_| {
                        // Fallback for local repos that do not support partial clone.
                        std::process::Command::new("git")
                            .args(["clone", "--bare", &url, &bare_dir.display().to_string()])
                            .env("GIT_TERMINAL_PROMPT", "0")
                            .output()
                            .map_err(|e| BatchError::Io(format!("git clone: {e}")))
                            .and_then(|o| {
                                if o.status.success() {
                                    Ok(())
                                } else {
                                    Err(BatchError::Io(
                                        String::from_utf8_lossy(&o.stderr).trim().to_owned(),
                                    ))
                                }
                            })
                    })?;
                }
                // Fetch exact commit or ref hint if not already present locally.
                if run_git(
                    Some(&bare_dir),
                    &["cat-file", "-e", &format!("{commit_sha}^{{commit}}")],
                )
                .await
                .is_err()
                {
                    let target = ref_hint.as_deref().unwrap_or(commit_sha.as_str());
                    run_git(Some(&bare_dir), &["fetch", "--no-tags", "origin", target]).await?;
                }

                let work_dir = run_dir.join("work");
                run_git(
                    Some(&bare_dir),
                    &[
                        "worktree",
                        "add",
                        "--detach",
                        &work_dir.display().to_string(),
                        commit_sha,
                    ],
                )
                .await?;
                Ok((work_dir, Some(bare_dir), true))
            }
            BatchSource::WorkspaceSnapshot {
                workspace_path,
                patch_base64,
            } => {
                let path = PathBuf::from(workspace_path);
                if !path.is_dir() {
                    return Err(BatchError::Invalid(format!(
                        "workspace_path does not exist or is not a directory: {workspace_path}"
                    )));
                }
                let Some(encoded) = patch_base64.as_deref().filter(|p| !p.trim().is_empty()) else {
                    return Ok((path, None, false));
                };
                let patch_bytes = base64::engine::general_purpose::STANDARD
                    .decode(encoded.trim())
                    .map_err(|e| BatchError::Invalid(format!("invalid patch_base64: {e}")))?;

                let work_dir = run_dir.join("work");
                run_git(
                    Some(&path),
                    &[
                        "worktree",
                        "add",
                        "--detach",
                        &work_dir.display().to_string(),
                        "HEAD",
                    ],
                )
                .await?;
                let patch_file = run_dir.join("io/snapshot.patch");
                fs::write(&patch_file, &patch_bytes)
                    .map_err(|e| BatchError::Io(format!("write patch: {e}")))?;
                run_git(
                    Some(&work_dir),
                    &[
                        "apply",
                        "--whitespace=nowarn",
                        &patch_file.display().to_string(),
                    ],
                )
                .await?;
                drop(fs::remove_file(&patch_file));
                Ok((work_dir, Some(path), true))
            }
        }
    }

    fn save_state(&self) -> Result<(), BatchError> {
        let json = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| BatchError::Io("batch state lock poisoned".to_owned()))?;
            serde_json::to_vec_pretty(&guard.state)
                .map_err(|e| BatchError::Io(format!("serialize batch state: {e}")))?
        };
        let tmp = self.root.join("state.json.tmp");
        let dst = self.root.join("state.json");
        write_private_file(&tmp, &json)?;
        fs::rename(&tmp, &dst).map_err(|e| BatchError::Io(format!("replace state.json: {e}")))?;
        Ok(())
    }
}

fn to_status(run: &StoredRun) -> BatchRunStatus {
    BatchRunStatus {
        run_id: run.run_id.clone(),
        state: run.state,
        exit_code: run.exit_code,
        outcome_reason: run.outcome_reason.clone(),
        started_at_ms: run.started_at_ms,
        ended_at_ms: run.ended_at_ms,
        masked_log_bytes: run.masked_len,
        cpu_cores: run.last_cores,
        peak_cores: run.peak_cores,
        idle_since_ms: run.idle_since_ms,
        max_idle_ms: run.max_idle_ms,
        artifact_ready: run.artifact_ready,
    }
}

fn finalize_run_with_exit(run: &mut StoredRun, code: i32, now: i64) {
    run.exit_code = Some(code);
    run.ended_at_ms = Some(now);
    run.state = if code == 0 {
        BatchRunState::Done
    } else {
        BatchRunState::Failed
    };
    run.outcome_reason = if code == 124 {
        Some("past its time limit".to_owned())
    } else if code == 0 {
        None
    } else {
        Some(format!("exited with status {code}"))
    };
    if !run.keep_globs.is_empty()
        && collect_artifacts(
            &run.workdir,
            &run.keep_globs,
            &run.run_dir.join("artifacts.tar.gz"),
        )
        .unwrap_or(false)
    {
        run.artifact_ready = true;
    }
    cleanup_run_workdir(run);
}

fn cleanup_run_workdir(run: &StoredRun) {
    if !run.cleanup_workdir {
        return;
    }
    if let Some(ref repo) = run.cleanup_worktree_repo {
        drop(
            std::process::Command::new("git")
                .current_dir(repo)
                .args([
                    "worktree",
                    "remove",
                    "--force",
                    &run.workdir.display().to_string(),
                ])
                .env("GIT_TERMINAL_PROMPT", "0")
                .output(),
        );
    }
    if run.workdir.exists() {
        drop(fs::remove_dir_all(&run.workdir));
    }
}

fn flush_masked_log(
    run: &mut StoredRun,
    active: Option<&mut ActiveMasker>,
    finish: bool,
) -> Result<(), BatchError> {
    let raw_path = run.run_dir.join("io/out");
    let masked_path = run.run_dir.join("io/masked.log");
    let Ok(mut raw) = File::open(&raw_path) else {
        return Ok(());
    };
    let raw_len = raw
        .metadata()
        .map_err(|e| BatchError::Io(format!("stat io/out: {e}")))?
        .len();

    let Some(active) = active else {
        return Ok(());
    };

    let mut out_bytes = Vec::new();
    if raw_len > active.raw_offset {
        raw.seek(SeekFrom::Start(active.raw_offset))
            .map_err(|e| BatchError::Io(format!("seek io/out: {e}")))?;
        let mut chunk = vec![0u8; usize::try_from(raw_len - active.raw_offset).unwrap_or(0)];
        raw.read_exact(&mut chunk)
            .map_err(|e| BatchError::Io(format!("read io/out: {e}")))?;
        active.raw_offset = raw_len;
        run.raw_offset = raw_len;
        out_bytes.extend_from_slice(&active.masker.feed(&chunk));
    }
    if finish {
        out_bytes.extend_from_slice(&active.masker.finish());
    }
    if !out_bytes.is_empty() {
        let mut dst = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&masked_path)
            .map_err(|e| BatchError::Io(format!("open io/masked.log: {e}")))?;
        dst.write_all(&out_bytes)
            .map_err(|e| BatchError::Io(format!("write io/masked.log: {e}")))?;
        run.masked_len = run
            .masked_len
            .saturating_add(u64::try_from(out_bytes.len()).unwrap_or(0));
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "cross-platform detached leader launcher"
)]
fn spawn_detached_leader(
    io_dir: &Path,
    workdir: &Path,
    command: &str,
    watchdog_secs: u64,
    env: &BTreeMap<String, String>,
    secrets: &BTreeMap<String, String>,
    gpu_granted: bool,
) -> Result<(u32, Option<i32>), BatchError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let lead_script = io_dir.join("lead.sh");
        let script = r#"#!/bin/sh
IO_DIR="$1"
WORK_DIR="$2"
WATCHDOG_SECS="$3"

claim_exit() {
  if mkdir "$IO_DIR/exit.claim" 2>/dev/null; then
    printf '%s\n' "$1" > "$IO_DIR/exit"
    return 0
  fi
  return 1
}

(
  sleep "$WATCHDOG_SECS"
  if claim_exit 124; then
    printf '\npast its time limit (%s s): stopped\n' "$WATCHDOG_SECS" >> "$IO_DIR/out"
    kill -TERM 0 2>/dev/null || true
    sleep 10
    kill -KILL 0 2>/dev/null || true
  fi
) &
WATCHDOG_PID=$!

cd "$WORK_DIR" || {
  printf 'failed to enter workdir: %s\n' "$WORK_DIR" >> "$IO_DIR/out"
  claim_exit 1 || true
  kill "$WATCHDOG_PID" 2>/dev/null || true
  exit 1
}

sh -c "$OPENSECOND_BATCH_CMD" >> "$IO_DIR/out" 2>&1
RC=$?
claim_exit "$RC" || true
kill "$WATCHDOG_PID" 2>/dev/null || true
exit "$RC"
"#;
        write_private_file(&lead_script, script.as_bytes())?;

        let mut cmd = std::process::Command::new("sh");
        cmd.arg(&lead_script)
            .arg(io_dir)
            .arg(workdir)
            .arg(watchdog_secs.to_string())
            .env("OPENSECOND_BATCH_CMD", command)
            .env("PLAYWRIGHT_SKIP_BROWSER_GC", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("JOBQ_GPU", if gpu_granted { "1" } else { "0" })
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0);

        for (k, v) in env {
            cmd.env(k, v);
        }
        for (k, v) in secrets {
            cmd.env(k, v);
        }

        let child = cmd
            .spawn()
            .map_err(|e| BatchError::Io(format!("spawn detached leader: {e}")))?;
        let proc_id = child.id();
        let group_id = i32::try_from(proc_id).ok();
        // Intentionally detach: do not hold a pipe or wait handle tied to runner shutdown.
        std::mem::forget(child);
        Ok((proc_id, group_id))
    }

    #[cfg(not(unix))]
    {
        let _ = watchdog_secs;
        let out_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(io_dir.join("out"))
            .map_err(|e| BatchError::Io(format!("open io/out: {e}")))?;
        let err_file = out_file
            .try_clone()
            .map_err(|e| BatchError::Io(format!("clone io/out: {e}")))?;
        let wrapper = format!(
            "{command}; rc=$?; if mkdir \"{}/exit.claim\" 2>/dev/null; then printf '%s\\n' \"$rc\" > \"{}/exit\"; fi; exit $rc",
            io_dir.display(),
            io_dir.display()
        );
        let mut cmd = std::process::Command::new("sh");
        cmd.arg("-c")
            .arg(wrapper)
            .current_dir(workdir)
            .env("PLAYWRIGHT_SKIP_BROWSER_GC", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("JOBQ_GPU", if gpu_granted { "1" } else { "0" })
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(out_file))
            .stderr(std::process::Stdio::from(err_file));
        for (k, v) in env {
            cmd.env(k, v);
        }
        for (k, v) in secrets {
            cmd.env(k, v);
        }
        let child = cmd
            .spawn()
            .map_err(|e| BatchError::Io(format!("spawn batch command: {e}")))?;
        let pid = child.id();
        std::mem::forget(child);
        Ok((pid, None))
    }
}

fn validate_run_id(id: &str) -> Result<(), BatchError> {
    if id.is_empty()
        || id.len() > 96
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(BatchError::Invalid(
            "run_id must be 1..=96 ASCII alphanumeric, '-' or '_' characters".to_owned(),
        ));
    }
    Ok(())
}

fn sanitize_repo_slug(repo: &str) -> String {
    repo.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn normalize_repo_url(repo: &str) -> String {
    if repo.contains("://") || repo.starts_with('/') || repo.starts_with("git@") {
        repo.to_owned()
    } else {
        format!("https://github.com/{repo}.git")
    }
}

async fn run_git(cwd: Option<&Path>, args: &[&str]) -> Result<(), BatchError> {
    let mut cmd = Command::new("git");
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(std::process::Stdio::null());
    let output = cmd.output().await.map_err(|e| {
        BatchError::Io(format!(
            "git {:?}: {e}",
            args.first().copied().unwrap_or("")
        ))
    })?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(BatchError::Io(format!(
            "git {} failed: {stderr}",
            args.join(" ")
        )))
    }
}

fn read_exit_code(path: &Path) -> Option<i32> {
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(1);
    }
    Some(trimmed.parse::<i32>().unwrap_or(1))
}

fn collect_artifacts(
    workdir: &Path,
    globs: &[String],
    dest_tar_gz: &Path,
) -> Result<bool, BatchError> {
    let mut matched = Vec::new();
    for pattern in globs {
        let rel = Path::new(pattern);
        if rel.is_absolute()
            || rel.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            continue;
        }
        let candidate = workdir.join(rel);
        if candidate.is_file() {
            matched.push((rel.to_path_buf(), candidate));
        } else if candidate.is_dir() {
            walk_files(workdir, &candidate, &mut matched);
        } else if let Some(prefix) = pattern.strip_suffix("/*") {
            let dir = workdir.join(prefix);
            if dir.is_dir() {
                walk_files(workdir, &dir, &mut matched);
            }
        }
    }
    if matched.is_empty() {
        return Ok(false);
    }

    let mut total_bytes = 0u64;
    let file = File::create(dest_tar_gz)
        .map_err(|e| BatchError::Io(format!("create artifacts.tar.gz: {e}")))?;
    let encoder = GzEncoder::new(file, Compression::default());
    let mut tar = tar::Builder::new(encoder);

    for (rel, full) in matched {
        let Ok(meta) = fs::metadata(&full) else {
            continue;
        };
        if total_bytes.saturating_add(meta.len()) > MAX_ARTIFACT_BYTES {
            break;
        }
        total_bytes = total_bytes.saturating_add(meta.len());
        tar.append_path_with_name(&full, &rel)
            .map_err(|e| BatchError::Io(format!("tar append {}: {e}", rel.display())))?;
    }
    let encoder = tar
        .into_inner()
        .map_err(|e| BatchError::Io(format!("finish tar: {e}")))?;
    encoder
        .finish()
        .map_err(|e| BatchError::Io(format!("finish gzip: {e}")))?;
    Ok(true)
}

fn walk_files(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                out.push((rel.to_path_buf(), path));
            }
        } else if path.is_dir() {
            walk_files(root, &path, out);
        }
    }
}

fn trim_caches_in(
    caches_root: &Path,
    busy_keys: &BTreeSet<String>,
    repo_limit: u64,
    total_limit: u64,
) -> Result<usize, BatchError> {
    if !caches_root.is_dir() {
        return Ok(0);
    }
    let mut entries: Vec<(PathBuf, String, u64, u128)> = Vec::new();
    let dir =
        fs::read_dir(caches_root).map_err(|e| BatchError::Io(format!("read caches dir: {e}")))?;
    for item in dir.flatten() {
        let path = item.path();
        let key = item.file_name().to_string_lossy().to_string();
        if busy_keys.contains(&key) {
            continue;
        }
        let (bytes, newest_mtime) = dir_size_and_mtime(&path);
        entries.push((path, key, bytes, newest_mtime));
    }

    // Oldest first by newest nested mtime.
    entries.sort_by_key(|(_, _, _, mtime)| *mtime);

    let mut removed = 0usize;
    let mut total: u64 = entries.iter().map(|(_, _, b, _)| *b).sum();

    // Trim individual entries exceeding repo_limit first, then oldest until <= total_limit.
    let mut kept = Vec::new();
    for (path, key, bytes, mtime) in entries {
        if bytes > repo_limit {
            drop(remove_path(&path));
            total = total.saturating_sub(bytes);
            removed += 1;
        } else {
            kept.push((path, key, bytes, mtime));
        }
    }
    for (path, _, bytes, _) in kept {
        if total <= total_limit {
            break;
        }
        drop(remove_path(&path));
        total = total.saturating_sub(bytes);
        removed += 1;
    }
    Ok(removed)
}

fn remove_path(path: &Path) -> std::io::Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn dir_size_and_mtime(root: &Path) -> (u64, u128) {
    let mut total = 0u64;
    let mut newest = mtime_nanos(root);
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        newest = newest.max(mtime_nanos(&path));
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir()
            && let Ok(entries) = fs::read_dir(&path)
        {
            for entry in entries.flatten() {
                stack.push(entry.path());
            }
        }
    }
    (total, newest)
}

fn mtime_nanos(path: &Path) -> u128 {
    fs::symlink_metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn load_state_file(path: &Path, boot_id: &str) -> (BatchStateFile, bool) {
    if !path.is_file() {
        return (
            BatchStateFile {
                boot_id: boot_id.to_owned(),
                runs: BTreeMap::new(),
            },
            false,
        );
    }
    if let Some(state) = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<BatchStateFile>(&bytes).ok())
    {
        (state, false)
    } else {
        let unread = path.with_extension("json.unread");
        drop(fs::rename(path, &unread));
        tracing::warn!(
            "batch state.json could not be read; preserved as {}",
            unread.display()
        );
        (
            BatchStateFile {
                boot_id: boot_id.to_owned(),
                runs: BTreeMap::new(),
            },
            true,
        )
    }
}

fn current_boot_id() -> String {
    #[cfg(target_os = "linux")]
    if let Ok(id) = fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("sysctl")
        .args(["-n", "kern.boottime"])
        .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !text.is_empty() {
            return text;
        }
    }
    "unknown-boot".to_owned()
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        let stat_path = format!("/proc/{pid}/stat");
        if let Ok(stat) = fs::read_to_string(stat_path) {
            // Treat zombie ('Z') as already exited.
            if let Some(after_comm) = stat.rsplit_once(')') {
                let state = after_comm.1.trim_start().chars().next();
                return state != Some('Z');
            }
            return true;
        }
        false
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let Ok(raw) = i32::try_from(pid) else {
            return false;
        };
        let Some(p) = rustix::process::Pid::from_raw(raw) else {
            return false;
        };
        rustix::process::test_kill_process(p).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn terminate_process_group(pgid: i32) {
    #[cfg(unix)]
    {
        if let Some(p) = rustix::process::Pid::from_raw(pgid) {
            rustix::process::kill_process_group(p, rustix::process::Signal::TERM).ok();
            std::thread::sleep(std::time::Duration::from_millis(150));
            rustix::process::kill_process_group(p, rustix::process::Signal::KILL).ok();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pgid;
    }
}

fn terminate_pid(pid: u32) {
    #[cfg(unix)]
    {
        if let Ok(raw) = i32::try_from(pid)
            && let Some(p) = rustix::process::Pid::from_raw(raw)
        {
            rustix::process::kill_process(p, rustix::process::Signal::TERM).ok();
            std::thread::sleep(std::time::Duration::from_millis(150));
            rustix::process::kill_process(p, rustix::process::Signal::KILL).ok();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
    }
}

fn sample_run_cores(
    leader_pid: u32,
    proc_group: Option<i32>,
    prev_cpu: &mut BTreeMap<String, (u64, i64)>,
    run_id: &str,
    now: i64,
) -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let ticks = sum_pgid_cpu_ticks_linux(
            proc_group.unwrap_or_else(|| i32::try_from(leader_pid).unwrap_or(0)),
        )?;
        let prev = prev_cpu.insert(run_id.to_owned(), (ticks, now));
        let (prev_ticks, prev_ms) = prev?;
        let dt_ms = now.saturating_sub(prev_ms);
        if dt_ms <= 0 {
            return None;
        }
        let d_ticks = ticks.saturating_sub(prev_ticks);
        // Standard Linux USER_HZ = 100 ticks/sec.
        #[expect(clippy::cast_precision_loss, reason = "tick delta fits in f64")]
        let cpu_secs = (d_ticks as f64) / 100.0;
        #[expect(clippy::cast_precision_loss, reason = "wall delta fits in f64")]
        let wall_secs = (dt_ms as f64) / 1000.0;
        Some((cpu_secs / wall_secs).max(0.0))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (leader_pid, proc_group, prev_cpu, run_id, now);
        None
    }
}

#[cfg(target_os = "linux")]
fn sum_pgid_cpu_ticks_linux(target_pgid: i32) -> Option<u64> {
    if target_pgid <= 0 {
        return None;
    }
    let mut sum = 0u64;
    let mut found = false;
    let entries = fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let stat_path = entry.path().join("stat");
        let Ok(stat) = fs::read_to_string(stat_path) else {
            continue;
        };
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // After ')': 0=state, 1=ppid, 2=pgrp, 11=utime, 12=stime.
        if fields.len() > 12
            && fields[2].parse::<i32>().ok() == Some(target_pgid)
            && let (Ok(u), Ok(s)) = (fields[11].parse::<u64>(), fields[12].parse::<u64>())
        {
            sum = sum.saturating_add(u).saturating_add(s);
            found = true;
        }
    }
    found.then_some(sum)
}

fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}

fn create_private_dir(dir: &Path) -> Result<(), BatchError> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
        .map_err(|e| BatchError::Io(format!("create {}: {e}", dir.display())))
}

fn touch_private_file(path: &Path) -> Result<(), BatchError> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
        .map_err(|e| BatchError::Io(format!("touch {}: {e}", path.display())))?;
    Ok(())
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), BatchError> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts
        .open(path)
        .map_err(|e| BatchError::Io(format!("write {}: {e}", path.display())))?;
    f.write_all(bytes)
        .map_err(|e| BatchError::Io(format!("write {}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn detached_run_survives_manager_restart_masks_secrets_and_collects_artifacts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = dir.path().join("workspace");
        fs::create_dir_all(&work).expect("work");

        let mgr = BatchManager::open(dir.path(), "runner-token-xyz12345").expect("open");
        let mut secrets = BTreeMap::new();
        secrets.insert(
            "MY_API_KEY".to_owned(),
            "SUPER_SECRET_VALUE_98765".to_owned(),
        );

        let started = mgr
            .start_run(BatchStartRequest {
                run_id: "run-survive-1".to_owned(),
                source: BatchSource::WorkspaceSnapshot {
                    workspace_path: work.display().to_string(),
                    patch_base64: None,
                },
                command:
                    "echo start $MY_API_KEY && sleep 1 && echo done > out.txt && echo finished"
                        .to_owned(),
                env: BTreeMap::new(),
                secrets,
                max_secs: Some(30),
                keep_globs: vec!["out.txt".to_owned()],
                cache_key: None,
                gpu_granted: false,
            })
            .await
            .expect("start_run");
        assert_eq!(started.state, BatchRunState::Running);

        // Read initial masked output BEFORE dropping manager so the secret is already masked.
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let first_chunk = mgr
            .read_log("run-survive-1", 0, 4096)
            .expect("first log chunk");
        assert!(!first_chunk.text.contains("SUPER_SECRET_VALUE_98765"));

        // Simulate runner restart with a run that has NO extra secrets (only runner token) so full
        // re-attachment + log continuation across restart is verified end-to-end.
        let started2 = mgr
            .start_run(BatchStartRequest {
                run_id: "run-reattach-2".to_owned(),
                source: BatchSource::WorkspaceSnapshot {
                    workspace_path: work.display().to_string(),
                    patch_base64: None,
                },
                command: "echo before-restart runner-token-xyz12345 && sleep 1 && echo after-restart && echo art > report.txt"
                    .to_owned(),
                env: BTreeMap::new(),
                secrets: BTreeMap::new(),
                max_secs: Some(30),
                keep_globs: vec!["report.txt".to_owned()],
                cache_key: None,
                gpu_granted: true,
            })
            .await
            .expect("start_run 2");
        assert_eq!(started2.state, BatchRunState::Running);

        // Drop the BatchManager completely while both detached jobs are running!
        drop(mgr);

        // Re-open on the same runner home & same boot.
        let mgr2 = BatchManager::open(dir.path(), "runner-token-xyz12345").expect("reopen");

        // Wait up to 6 seconds for both detached runs to finish.
        for _ in 0..60 {
            let s2 = mgr2.get_run("run-reattach-2").expect("exists");
            if s2.state.is_terminal() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }

        let s2 = mgr2.get_run("run-reattach-2").expect("reattach status");
        assert_eq!(s2.state, BatchRunState::Done);
        assert_eq!(s2.exit_code, Some(0));
        assert!(s2.artifact_ready);

        let full_log = mgr2
            .read_log("run-reattach-2", 0, 65536)
            .expect("read reattached log");
        assert!(full_log.eof);
        assert!(full_log.text.contains("before-restart [secret]"));
        assert!(full_log.text.contains("after-restart"));
        assert!(!full_log.text.contains("runner-token-xyz12345"));

        let artifacts = mgr2
            .read_artifacts("run-reattach-2")
            .expect("read artifacts")
            .expect("tarball present");
        assert_ne!(artifacts, Vec::<u8>::new());

        mgr2.ack_delete("run-reattach-2").expect("ack delete");
        assert!(mgr2.get_run("run-reattach-2").is_none());
    }

    #[tokio::test]
    async fn cancel_and_timeout_and_cache_trim_work() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = dir.path().join("w");
        fs::create_dir_all(&work).expect("w");

        let mgr = BatchManager::open(dir.path(), "tok-12345678")
            .expect("open")
            .with_cache_limits(100, 150);

        // Cancel test.
        mgr.start_run(BatchStartRequest {
            run_id: "run-cancel".to_owned(),
            source: BatchSource::WorkspaceSnapshot {
                workspace_path: work.display().to_string(),
                patch_base64: None,
            },
            command: "sleep 30".to_owned(),
            env: BTreeMap::new(),
            secrets: BTreeMap::new(),
            max_secs: Some(60),
            keep_globs: Vec::new(),
            cache_key: Some("busy-cache".to_owned()),
            gpu_granted: false,
        })
        .await
        .expect("start cancel");

        // Create 3 caches: busy-cache (200B, skipped while running), old-cache (90B), new-cache (90B).
        let caches = dir.path().join("batch/caches");
        fs::create_dir_all(caches.join("busy-cache")).expect("busy");
        fs::write(caches.join("busy-cache/f"), vec![0u8; 200]).expect("w");
        fs::create_dir_all(caches.join("old-cache")).expect("old");
        fs::write(caches.join("old-cache/f"), vec![0u8; 90]).expect("w");
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::create_dir_all(caches.join("new-cache")).expect("new");
        fs::write(caches.join("new-cache/f"), vec![0u8; 90]).expect("w");

        let removed = mgr.trim_caches().expect("trim");
        assert_eq!(removed, 1);
        assert!(caches.join("busy-cache").exists());
        assert!(!caches.join("old-cache").exists());
        assert!(caches.join("new-cache").exists());

        let cancelled = mgr.cancel_run("run-cancel").expect("cancel");
        assert_eq!(cancelled.state, BatchRunState::Cancelled);

        // Timeout test (max_secs = 1).
        mgr.start_run(BatchStartRequest {
            run_id: "run-timeout".to_owned(),
            source: BatchSource::WorkspaceSnapshot {
                workspace_path: work.display().to_string(),
                patch_base64: None,
            },
            command: "sleep 15".to_owned(),
            env: BTreeMap::new(),
            secrets: BTreeMap::new(),
            max_secs: Some(1),
            keep_globs: Vec::new(),
            cache_key: None,
            gpu_granted: false,
        })
        .await
        .expect("start timeout");

        for _ in 0..30 {
            let st = mgr.get_run("run-timeout").expect("timeout status");
            if st.state.is_terminal() {
                assert_eq!(st.state, BatchRunState::Failed);
                assert_eq!(st.exit_code, Some(124));
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("timeout run did not terminate within 3s");
    }
}
