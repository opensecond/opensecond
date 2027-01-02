//! Domain-agnostic fleet batch execution port (`FleetBatchPort`) for OpenSecond microkernel
//! plugins (`ADR 0042`).
//!
//! Exposes paired machine health, auto-probed capabilities, memory-pressure holds, and detached
//! batch command execution on runners without leaking server internals or raw vault secrets into
//! plugin storage.

use std::collections::BTreeMap;
use std::fmt;

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::error::PluginError;

/// Auto-probed host capability entry exposed to fleet scheduling plugins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetCapabilityProbe {
    /// Whether the capability check currently succeeds on this machine.
    pub ok: bool,
    /// Human-readable diagnostic reason.
    pub why: String,
    /// Unix timestamp (ms) when the probe ran.
    pub checked_at_ms: u64,
    /// Unix timestamp (ms) when a previously healthy capability flipped to unhealthy.
    #[serde(default)]
    pub lost_since_ms: Option<u64>,
}

/// Read-only point-in-time health, telemetry, and capability view of one paired machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetMachineInfo {
    /// Canonical runner identifier.
    pub machine: String,
    /// Human-readable display label for the machine.
    pub place: String,
    /// Whether the runner is currently reachable / reporting fresh heartbeats.
    pub online: bool,
    /// Unix timestamp (ms) of the latest heartbeat sample, if any.
    pub last_seen_ms: Option<i64>,
    /// Reported OS tag (`"linux"`, `"macos"`, `"windows"`).
    pub os: Option<String>,
    /// Reported CPU architecture (`"x86_64"`, `"aarch64"`).
    pub arch: Option<String>,
    /// Logical CPU core count.
    pub cpu_cores: Option<u32>,
    /// Latest 1-minute load average (real busy threads proxy).
    pub load1: Option<f64>,
    /// Latest CPU utilization share in `[0.0, 1.0]`.
    pub cpu_usage: Option<f64>,
    /// Whether OS memory-pressure cooldown currently blocks new work starts.
    pub memory_pressure_blocked: bool,
    /// Earliest Unix timestamp (ms) when the memory-pressure hold clears.
    pub memory_pressure_until_ms: Option<i64>,
    /// Human-readable memory-pressure reason.
    pub memory_pressure_reason: Option<String>,
    /// Immediately allocatable system RAM in bytes.
    pub ram_available_bytes: Option<u64>,
    /// Total system RAM in bytes.
    pub ram_total_bytes: Option<u64>,
    /// Free disk space on the primary volume in bytes.
    pub disk_free_bytes: Option<u64>,
    /// Auto-probed capabilities keyed by lowercase tag.
    pub capabilities: BTreeMap<String, FleetCapabilityProbe>,
    /// Number of active interactive agent sessions currently running on this machine.
    pub active_sessions: u32,
}

/// How the target runner prepares the working directory for a batch run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum FleetBatchSource {
    /// Clean detached checkout of an exact git commit.
    CleanCommit {
        /// Repository URL or `owner/repo` slug.
        repo: String,
        /// Exact commit SHA to check out.
        commit_sha: String,
        /// Optional ref hint to fetch if the SHA is not directly fetchable.
        #[serde(default)]
        ref_hint: Option<String>,
    },
    /// Run inside a local workspace directory (or a clean temporary worktree with a patch applied).
    WorkspaceSnapshot {
        /// Absolute path to the workspace directory on the target runner.
        workspace_path: String,
        /// Optional base64-encoded unified git patch.
        #[serde(default)]
        patch_base64: Option<String>,
    },
}

/// Request to start a detached batch run on a paired machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetBatchStartRequest {
    /// Globally unique run identifier (idempotent retry key).
    pub run_id: String,
    /// Working directory preparation mode.
    pub source: FleetBatchSource,
    /// Shell command executed on the runner.
    pub command: String,
    /// Non-secret environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Named vault secret keys resolved just-in-time by the server host (never stored in plugin DB).
    #[serde(default)]
    pub secret_refs: Vec<String>,
    /// Hard wall-time limit in seconds (`None` uses runner default).
    #[serde(default)]
    pub max_secs: Option<u64>,
    /// Relative paths/globs bundled into an artifact tarball on completion.
    #[serde(default)]
    pub keep_globs: Vec<String>,
    /// Optional cache key protected from LRU trimming while active.
    #[serde(default)]
    pub cache_key: Option<String>,
    /// Whether this run was granted GPU pages (`JOBQ_GPU=1`).
    #[serde(default)]
    pub gpu_granted: bool,
}

/// Lifecycle state of a runner-managed batch run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FleetBatchRunState {
    /// Currently executing.
    Running,
    /// Completed with exit code 0.
    Done,
    /// Completed with non-zero exit code.
    Failed,
    /// Cancelled on request.
    Cancelled,
    /// Lost due to runner reboot, missing leader, or secret fingerprint mismatch.
    Lost,
}

impl FleetBatchRunState {
    /// Returns `true` when the run is finished and will no longer execute.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }
}

/// Status of a detached batch run reported by a paired runner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetBatchRunStatus {
    /// Run identifier.
    pub run_id: String,
    /// Current lifecycle state.
    pub state: FleetBatchRunState,
    /// Exit code once terminal.
    pub exit_code: Option<i32>,
    /// Concise failure/cancel/lost reason.
    pub outcome_reason: Option<String>,
    /// Unix timestamp (ms) when started.
    pub started_at_ms: i64,
    /// Unix timestamp (ms) when terminal.
    pub ended_at_ms: Option<i64>,
    /// Total masked log bytes available.
    pub masked_log_bytes: u64,
    /// Latest measured CPU usage in cores.
    pub cpu_cores: f64,
    /// Peak observed CPU usage in cores.
    pub peak_cores: f64,
    /// Unix timestamp (ms) since continuous near-idle behavior began.
    pub idle_since_ms: Option<i64>,
    /// Longest continuous near-idle stretch observed (ms).
    pub max_idle_ms: i64,
    /// Whether an artifact tarball is ready to fetch.
    pub artifact_ready: bool,
}

/// Incremental chunk of secret-redacted batch log output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetBatchLogChunk {
    /// Run identifier.
    pub run_id: String,
    /// Starting byte offset of `text`.
    pub offset: u64,
    /// Next byte offset to fetch.
    pub next_offset: u64,
    /// Masked log text.
    pub text: String,
    /// Whether the run is terminal and all output has been read.
    pub eof: bool,
}

/// Capability-gated host port bridging microkernel plugins to paired runners for batch execution.
pub trait FleetBatchPort: Send + Sync + fmt::Debug + 'static {
    /// Lists all known paired/configured machines with current telemetry and auto-probed
    /// capabilities.
    fn list_machines(&self) -> BoxFuture<'_, Result<Vec<FleetMachineInfo>, PluginError>>;

    /// Starts a detached batch run on `machine` (resolving `req.secret_refs` just-in-time).
    fn start_batch_run<'a>(
        &'a self,
        machine: &'a str,
        req: FleetBatchStartRequest,
    ) -> BoxFuture<'a, Result<FleetBatchRunStatus, PluginError>>;

    /// Lists all active and unacknowledged terminal batch runs on `machine`.
    fn list_batch_runs<'a>(
        &'a self,
        machine: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FleetBatchRunStatus>, PluginError>>;

    /// Reads an incremental chunk of secret-redacted log output from `machine`.
    fn read_batch_log<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
        offset: u64,
        limit: usize,
    ) -> BoxFuture<'a, Result<FleetBatchLogChunk, PluginError>>;

    /// Cancels an active batch run on `machine`.
    fn cancel_batch_run<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<FleetBatchRunStatus, PluginError>>;

    /// Downloads the gzip-compressed artifact tarball for `run_id`, if one was produced.
    fn fetch_batch_artifact<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, PluginError>>;

    /// Acknowledges persistence of a terminal run so the runner can reclaim its run folder and
    /// trigger LRU cache trimming.
    fn ack_batch_run<'a>(
        &'a self,
        machine: &'a str,
        run_id: &'a str,
    ) -> BoxFuture<'a, Result<(), PluginError>>;

    /// Returns whether a named secret exists in the host vault without revealing its value.
    fn has_secret<'a>(&'a self, secret_name: &'a str) -> BoxFuture<'a, bool>;
}
