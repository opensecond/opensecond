//! Zero-I/O fleet health, admission control, and capability-aware placement bridge onto
//! [`opensecond_fleet`].
//!
//! This module stays strictly zero-I/O and preserves backwards compatibility with OpenSecond's
//! existing `/api/machines` wire contract while supplying:
//! - Hayashibara et al. (2004) Phi Accrual liveness tracking across runner heartbeat intervals.
//! - EWMA smoothing (including [`asymmetric_ewma_step`]) paired with dual-band Schmitt-trigger
//!   admission hysteresis.
//! - A 7-state Kubernetes-style node lifecycle FSM separating sticky operator intent (`Cordoned`,
//!   `Draining`) from transient resource pressure and network liveness.
//! - Deterministic capability-matched workload placement across runners (`"runner"`,
//!   `"runner-laptop"`, `"runner-ws"`, GPU/RAM/disk constraints) and overflow-safe SHA-256
//!   reconnect backoff.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
pub use opensecond_fleet::{
    AdminMode, AdmissionState, CapabilityProbe, CapabilitySnapshot, CapabilityState, CapabilityTag,
    ConfigError, ContentDigest, DEFAULT_ACCEPTABLE_PAUSE_MS, DEFAULT_EWMA_ALPHA,
    DEFAULT_INITIAL_INTERVAL_MS, DEFAULT_MEMORY_PRESSURE_COOLDOWN_MS,
    DEFAULT_MEMORY_PRESSURE_PSI_FULL, DEFAULT_MIN_STD_DEV_MS, DEFAULT_OFFLINE_THRESHOLD,
    DEFAULT_SUSPECT_THRESHOLD, DEFAULT_WINDOW_SIZE, EwmaMetrics, FleetError, FleetEvent, GIB,
    HungRunSignal, HysteresisThresholds, ID_MAX_LEN, IdError, LifecycleError, Liveness,
    LostCapability, MAX_CAPABILITY_REASON_CHARS, MemoryPressureGate, MemoryPressureStatus, NodeId,
    NodeRecord, NodeRejection, NodeState, PREFERRED_NODE_BONUS, PhiConfig, PhiDetector,
    PlacementError, PlacementOutcome, PressureReason, RECONNECT_JITTER_TAG, ReconnectConfig,
    RejectionReason, ScoredCandidate, TelemetrySample, WorkloadId, WorkloadRequirements, erfc,
    evaluate_admission, evaluate_hung_run, ewma_step, phi_from_stats, place_workload,
    reconcile_node, reconnect_delay_ms, truncate_capability_reason,
};

use crate::machine;

/// Converts a `jiff::Timestamp` into non-negative Unix milliseconds (`0` for pre-epoch values).
#[must_use]
pub fn timestamp_ms(ts: Timestamp) -> u64 {
    u64::try_from(ts.as_millisecond()).unwrap_or(0)
}

/// Sanitizes an arbitrary label into a valid [`opensecond_fleet`] identifier segment bounded by
/// `max_len` bytes using `[a-zA-Z0-9._:/-]`, starting with ASCII alphanumeric and free of `..`.
fn sanitize_id_segment(raw: &str, max_len: usize) -> String {
    if max_len == 0 {
        return String::new();
    }
    let mut cleaned = String::with_capacity(raw.len().min(max_len));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ':' | '/' | '-') {
            cleaned.push(ch);
        } else {
            cleaned.push('-');
        }
    }
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "--");
    }
    let trimmed = cleaned.trim_start_matches(|ch: char| !ch.is_ascii_alphanumeric());
    let mut out = if trimmed.is_empty() {
        let hex = ContentDigest::of_bytes(raw.as_bytes()).to_hex();
        format!("node-{}", &hex[..16])
    } else {
        trimmed.to_owned()
    };
    if out.len() > max_len {
        out.truncate(max_len);
    }
    out
}

/// Maps an OpenSecond runner machine name into a validated [`NodeId`].
///
/// Standard runner names such as `"runner"`, `"runner-laptop"`, `"runner-ws"`, `"build"`, and
/// `"laptop"` pass through unchanged. Any non-conforming label is deterministically sanitized so
/// fleet registration never fails on host punctuation.
///
/// # Errors
///
/// Returns [`IdError`] if the sanitized identifier still fails [`NodeId`] validation.
pub fn machine_node_id(machine: &str) -> Result<NodeId, IdError> {
    if let Ok(direct) = NodeId::new(machine) {
        return Ok(direct);
    }
    NodeId::new(sanitize_id_segment(machine.trim(), ID_MAX_LEN))
}

/// Maps an OpenSecond runner session identifier into a canonical [`WorkloadId`]
/// (`"session:<id>"`).
///
/// # Errors
///
/// Returns [`IdError`] if the formatted identifier fails [`WorkloadId`] validation.
pub fn session_workload_id(session_id: &str) -> Result<WorkloadId, IdError> {
    let prefix = "session:";
    let seg = sanitize_id_segment(session_id.trim(), ID_MAX_LEN.saturating_sub(prefix.len()));
    WorkloadId::new(format!("{prefix}{seg}"))
}

/// Normalizes `raw` into a strictly lowercase [`CapabilityTag`] using `[a-z0-9._:/-]`.
///
/// # Errors
///
/// Returns [`IdError`] if the normalized text is empty or fails [`CapabilityTag`] validation.
pub fn capability_tag(raw: &str) -> Result<CapabilityTag, IdError> {
    let lowered = raw.trim().to_ascii_lowercase();
    if let Ok(direct) = CapabilityTag::new(&lowered) {
        return Ok(direct);
    }
    let mut cleaned = String::with_capacity(lowered.len().min(ID_MAX_LEN));
    for ch in lowered.chars() {
        if ch.is_ascii_lowercase()
            || ch.is_ascii_digit()
            || matches!(ch, '.' | '_' | ':' | '/' | '-')
        {
            cleaned.push(ch);
        } else {
            cleaned.push('-');
        }
    }
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "--");
    }
    let trimmed =
        cleaned.trim_start_matches(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit()));
    let mut out = trimmed.to_owned();
    if out.len() > ID_MAX_LEN {
        out.truncate(ID_MAX_LEN);
    }
    CapabilityTag::new(out)
}

fn insert_tag(tags: &mut BTreeSet<CapabilityTag>, raw: &str) {
    if let Ok(tag) = capability_tag(raw) {
        tags.insert(tag);
    }
}

/// Derives default capability tags from a runner's reported `platform` and [`machine::Sample`].
///
/// Always includes `"runner"`. Recognizes `"macos"`, `"linux"`, `"windows"`, `"gpu"`,
/// `"gpu:shared"`, `"gpu:discrete"`, and `"laptop"`.
#[must_use]
pub fn infer_capabilities(
    platform: Option<&str>,
    sample: Option<&machine::Sample>,
) -> BTreeSet<CapabilityTag> {
    let mut tags = BTreeSet::new();
    insert_tag(&mut tags, "runner");

    if let Some(platform) = platform.map(str::trim).filter(|p| !p.is_empty()) {
        let lower = platform.to_ascii_lowercase();
        match lower.as_str() {
            "darwin" | "macos" => insert_tag(&mut tags, "macos"),
            "linux" => insert_tag(&mut tags, "linux"),
            "windows" | "win32" => insert_tag(&mut tags, "windows"),
            _ => insert_tag(&mut tags, &lower),
        }
    }

    if let Some(sample) = sample {
        if !sample.gpus.is_empty() {
            insert_tag(&mut tags, "gpu");
            if sample.gpus.iter().any(|gpu| gpu.shared) {
                insert_tag(&mut tags, "gpu:shared");
            }
            if sample.gpus.iter().any(|gpu| !gpu.shared) {
                insert_tag(&mut tags, "gpu:discrete");
            }
        }
        if sample.battery.is_some() {
            insert_tag(&mut tags, "laptop");
        }
    }

    tags
}

/// Converts a finite non-negative `f64` byte count into `Option<u64>` without overflowing.
fn f64_to_u64_bytes(value: f64) -> Option<u64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    // `18_446_744_073_709_549_568.0` is the largest f64 strictly below `u64::MAX`.
    if value >= 18_446_744_073_709_549_568.0 {
        return Some(u64::MAX);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked finite, non-negative, and strictly below u64::MAX"
    )]
    Some(value.round() as u64)
}

/// Converts gigabytes into a lower hysteresis `(enter_bytes, recover_bytes)` pair with a fixed
/// non-zero deadband `recover_delta_bytes`.
fn lower_band_bytes(gb: f64, recover_delta_bytes: u64) -> (u64, u64) {
    #[expect(
        clippy::cast_precision_loss,
        reason = "GIB = 2^30 is represented exactly in IEEE-754 double precision"
    )]
    let bytes = if gb.is_finite() && gb > 0.0 {
        f64_to_u64_bytes(gb * (GIB as f64)).unwrap_or(u64::MAX)
    } else {
        0
    };
    let enter = bytes.min(u64::MAX - recover_delta_bytes);
    (enter, enter + recover_delta_bytes)
}

/// Maps OpenSecond's [`machine::Thresholds`] into validated [`HysteresisThresholds`].
///
/// Preserves exact default values (`4 GiB` -> `6 GiB` RAM, `15 GiB` -> `20 GiB` disk,
/// `2 GiB` -> `3 GiB` cap headroom) and guarantees strict `enter < recover` ordering even for
/// custom threshold settings.
#[must_use]
pub fn thresholds_to_hysteresis(limits: &machine::Thresholds) -> HysteresisThresholds {
    let (enter_min_ram_bytes, recover_min_ram_bytes) =
        lower_band_bytes(limits.min_available_gb, 2 * GIB);
    let (enter_min_disk_bytes, recover_min_disk_bytes) =
        lower_band_bytes(limits.min_free_disk_gb, 5 * GIB);
    let (enter_min_cap_headroom_bytes, recover_min_cap_headroom_bytes) =
        lower_band_bytes(limits.min_cap_room_gb, GIB);

    HysteresisThresholds {
        enter_min_ram_bytes,
        recover_min_ram_bytes,
        enter_min_disk_bytes,
        recover_min_disk_bytes,
        enter_min_cap_headroom_bytes,
        recover_min_cap_headroom_bytes,
        ..HysteresisThresholds::default()
    }
}

fn disk_bytes_from_sample(sample: &machine::Sample) -> (Option<u64>, Option<u64>) {
    let picked = sample
        .disks
        .iter()
        .filter_map(|disk| {
            let total = disk.total.and_then(f64_to_u64_bytes);
            let free = disk
                .free
                .and_then(f64_to_u64_bytes)
                .map(|free| total.map_or(free, |t| free.min(t)))?;
            Some((free, total))
        })
        .min_by_key(|(free, _)| *free);
    match picked {
        Some((free, total)) => (Some(free), total),
        None => (None, None),
    }
}

fn vram_bytes_from_sample(sample: &machine::Sample) -> (Option<u64>, Option<u64>) {
    let mut total_sum: u64 = 0;
    let mut free_sum: u64 = 0;
    let mut has_vram = false;
    for gpu in &sample.gpus {
        if let Some(total) = gpu.mem_total.and_then(f64_to_u64_bytes) {
            has_vram = true;
            let used = gpu
                .mem_used
                .and_then(f64_to_u64_bytes)
                .unwrap_or(0)
                .min(total);
            total_sum = total_sum.saturating_add(total);
            free_sum = free_sum.saturating_add(total - used);
        }
    }
    let total_bytes = has_vram.then_some(total_sum);
    let free_bytes = has_vram.then_some(free_sum.min(total_sum));
    (free_bytes, total_bytes)
}

/// Projects an OpenSecond [`machine::Sample`] into a validated [`TelemetrySample`].
///
/// Out-of-range measurements are clamped to valid domain bounds (`[0.0, 1.0]` for ratios,
/// `[0.0, 100.0]` for battery percent, and `available <= total` for capacities) so OS rounding skew
/// never rejects an otherwise usable runner heartbeat.
#[must_use]
pub fn sample_to_telemetry(sample: &machine::Sample) -> TelemetrySample {
    let cpu_usage = sample
        .cpu
        .and_then(|cpu| cpu.usage)
        .filter(|usage| usage.is_finite())
        .map(|usage| usage.clamp(0.0, 1.0));

    let mem_psi = sample
        .memory
        .as_ref()
        .and_then(|memory| memory.pressure.as_deref())
        .and_then(|pressure| match pressure {
            "critical" => Some(0.35),
            "warn" => Some(0.15),
            "normal" => Some(0.0),
            _ => None,
        });

    let ram_total_bytes = sample
        .memory
        .as_ref()
        .and_then(|memory| memory.total)
        .and_then(f64_to_u64_bytes);
    let ram_available_bytes = sample
        .memory
        .as_ref()
        .and_then(|memory| memory.available)
        .and_then(f64_to_u64_bytes)
        .map(|avail| ram_total_bytes.map_or(avail, |total| avail.min(total)));

    let (disk_free_bytes, disk_total_bytes) = disk_bytes_from_sample(sample);

    let gpu_util = sample
        .gpus
        .iter()
        .filter_map(|gpu| gpu.util.filter(|util| util.is_finite()))
        .map(|util| util.clamp(0.0, 1.0))
        .reduce(f64::max);

    let (vram_free_bytes, vram_total_bytes) = vram_bytes_from_sample(sample);

    let (battery_percent, battery_plugged) = match &sample.battery {
        Some(battery) => (
            battery
                .percent
                .filter(|pct| pct.is_finite())
                .map(|pct| pct.clamp(0.0, 100.0)),
            Some(battery.plugged),
        ),
        None => (None, None),
    };

    let active_sessions = sample
        .runner
        .as_ref()
        .and_then(|runner| runner.sessions)
        .and_then(f64_to_u64_bytes)
        .map(|count| u32::try_from(count).unwrap_or(u32::MAX));

    let mem_cap_headroom_bytes = sample
        .runner
        .as_ref()
        .and_then(|runner| runner.cap.as_ref())
        .and_then(|cap| {
            let limit = cap.limit().and_then(f64_to_u64_bytes)?;
            let used = cap.used().and_then(f64_to_u64_bytes)?;
            Some(limit.saturating_sub(used))
        });

    TelemetrySample {
        cpu_usage,
        cpu_psi: None,
        mem_psi,
        io_psi: None,
        ram_available_bytes,
        ram_total_bytes,
        disk_free_bytes,
        disk_total_bytes,
        gpu_util,
        vram_free_bytes,
        vram_total_bytes,
        battery_percent,
        battery_plugged,
        active_sessions,
        mem_cap_headroom_bytes,
    }
}

/// Computes one asymmetrical EWMA smoothing step built on [`ewma_step`].
///
/// Uses `alpha_rise` when `current` rises above `previous`, and `alpha_fall` when `current` stays
/// flat or falls, bootstrapping directly to `current` when `previous` is `None`.
#[must_use]
pub fn asymmetric_ewma_step(
    previous: Option<f64>,
    current: f64,
    alpha_rise: f64,
    alpha_fall: f64,
) -> f64 {
    let alpha = if previous.is_some_and(|prev| current > prev) {
        alpha_rise
    } else {
        alpha_fall
    };
    ewma_step(previous, current, alpha)
}

/// Maps a [`NodeState`] and raw sample warnings into OpenSecond's [`machine::MachineState`].
#[must_use]
pub fn project_node_state(
    node_state: NodeState,
    raw_warnings: &[machine::Warning],
) -> machine::MachineState {
    match node_state {
        NodeState::Joining => machine::MachineState::Unknown,
        NodeState::Offline => machine::MachineState::Offline,
        NodeState::Suspect => machine::MachineState::Stale,
        NodeState::Pressured | NodeState::Draining | NodeState::Cordoned => {
            machine::MachineState::Low
        }
        NodeState::Ready => {
            if raw_warnings.iter().any(|warning| warning.level.blocks()) {
                machine::MachineState::Low
            } else if !raw_warnings.is_empty() {
                machine::MachineState::Warn
            } else {
                machine::MachineState::Ok
            }
        }
    }
}

/// Configuration governing [`FleetTracker`] detectors, smoothers, hysteresis bands, and backoff.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FleetConfig {
    /// Hayashibara Phi Accrual failure-detector parameters.
    pub phi: PhiConfig,
    /// Bootstrap heartbeat interval expectation (ms) before the second sample arrives.
    pub initial_interval_ms: f64,
    /// EWMA smoothing factor in `(0.0, 1.0]`.
    pub ewma_alpha: f64,
    /// Dual-threshold Schmitt-trigger admission hysteresis bands.
    pub thresholds: HysteresisThresholds,
    /// Deterministic equal-jitter reconnect backoff parameters.
    pub reconnect: ReconnectConfig,
}

impl Default for FleetConfig {
    fn default() -> Self {
        Self {
            phi: PhiConfig::default(),
            initial_interval_ms: DEFAULT_INITIAL_INTERVAL_MS,
            ewma_alpha: DEFAULT_EWMA_ALPHA,
            thresholds: HysteresisThresholds::default(),
            reconnect: ReconnectConfig::default(),
        }
    }
}

impl FleetConfig {
    /// Builds a [`FleetConfig`] aligned with OpenSecond's [`machine::Thresholds`].
    #[must_use]
    pub fn from_machine_thresholds(limits: &machine::Thresholds) -> Self {
        Self {
            thresholds: thresholds_to_hysteresis(limits),
            ..Self::default()
        }
    }

    /// Validates all detector, smoother, hysteresis, and reconnect parameters.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] if any sub-configuration violates domain invariants.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.phi.validate()?;
        if !self.initial_interval_ms.is_finite() {
            return Err(ConfigError::NonFiniteParameter {
                name: "initial_interval_ms",
            });
        }
        if self.initial_interval_ms <= 0.0 {
            return Err(ConfigError::NonPositiveParameter {
                name: "initial_interval_ms",
            });
        }
        if !self.ewma_alpha.is_finite() {
            return Err(ConfigError::NonFiniteParameter { name: "ewma_alpha" });
        }
        if self.ewma_alpha <= 0.0 || self.ewma_alpha > 1.0 {
            return Err(ConfigError::OutOfRange {
                name: "ewma_alpha",
                expected: "(0.0, 1.0]",
            });
        }
        self.thresholds.validate()?;
        self.reconnect.validate()
    }
}

/// Point-in-time read-only snapshot of a tracked runner node evaluated at a caller timestamp.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FleetNodeSnapshot {
    /// Validated node identifier.
    pub node_id: NodeId,
    /// Authoritative 7-state lifecycle state.
    pub state: NodeState,
    /// Sticky administrative mode (`Active`, `Draining`, or `Cordoned`).
    pub admin_mode: AdminMode,
    /// Accrual suspicion score `phi(now_ms)`.
    pub phi: f64,
    /// Number of observed heartbeat inter-arrival deltas in the sliding window.
    pub phi_sample_count: usize,
    /// Liveness classification derived from `phi`.
    pub liveness: Liveness,
    /// Current Schmitt-trigger admission state.
    pub admission: AdmissionState,
    /// Smoothed EWMA telemetry metrics.
    pub ewma: EwmaMetrics,
    /// Capability tags advertised by the node.
    pub capabilities: BTreeSet<CapabilityTag>,
    /// Auto-probed capability states keyed by lowercase capability name.
    pub capability_probes: BTreeMap<String, CapabilityState>,
    /// Current OS memory-pressure cooldown gate status.
    pub memory_pressure: MemoryPressureStatus,
    /// Active workload identifiers assigned to the node.
    pub active_workloads: BTreeSet<WorkloadId>,
}

impl FleetNodeSnapshot {
    /// Captures a snapshot from `node` evaluated at `now_ms`.
    #[must_use]
    pub fn from_node(node: &NodeRecord, now_ms: u64) -> Self {
        Self {
            node_id: node.node_id().clone(),
            state: node.state(),
            admin_mode: node.admin_mode(),
            phi: node.phi().phi(now_ms),
            phi_sample_count: node.phi().sample_count(),
            liveness: node.phi().liveness(now_ms),
            admission: node.admission().clone(),
            ewma: node.ewma().clone(),
            capabilities: node.capabilities().clone(),
            capability_probes: node
                .capability_snapshot()
                .probes()
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), v.clone()))
                .collect(),
            memory_pressure: node.memory_pressure_status(now_ms),
            active_workloads: node.active_workloads().clone(),
        }
    }

    /// Projects this snapshot and optional raw warnings into OpenSecond's [`machine::MachineState`].
    #[must_use]
    pub fn machine_state(&self, raw_warnings: &[machine::Warning]) -> machine::MachineState {
        project_node_state(self.state, raw_warnings)
    }

    /// Returns a comma-separated summary of latched pressure reasons when pressured, or `None`.
    #[must_use]
    pub fn pressure_summary(&self) -> Option<String> {
        let reasons = self.admission.reasons()?;
        if reasons.is_empty() {
            return None;
        }
        Some(
            reasons
                .iter()
                .map(|reason| reason.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        )
    }
}

/// Deterministic zero-I/O tracker maintaining [`NodeRecord`] state across all runner machines.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FleetTracker {
    config: FleetConfig,
    nodes: BTreeMap<NodeId, NodeRecord>,
}

impl FleetTracker {
    /// Creates an empty [`FleetTracker`] after validating `config`.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] if any parameter in `config` fails validation.
    pub fn new(config: FleetConfig) -> Result<Self, ConfigError> {
        config.validate()?;
        Ok(Self {
            config,
            nodes: BTreeMap::new(),
        })
    }

    /// Creates an empty [`FleetTracker`] configured from OpenSecond's [`machine::Thresholds`].
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] if the derived configuration fails validation.
    pub fn from_machine_thresholds(limits: &machine::Thresholds) -> Result<Self, ConfigError> {
        Self::new(FleetConfig::from_machine_thresholds(limits))
    }

    /// Returns the tracker's validated configuration.
    #[must_use]
    pub const fn config(&self) -> &FleetConfig {
        &self.config
    }

    fn default_caps() -> BTreeSet<CapabilityTag> {
        let mut caps = BTreeSet::new();
        insert_tag(&mut caps, "runner");
        caps
    }

    fn ensure_node_mut(
        &mut self,
        node_id: &NodeId,
        capabilities: BTreeSet<CapabilityTag>,
    ) -> Result<&mut NodeRecord, FleetError> {
        match self.nodes.entry(node_id.clone()) {
            Entry::Vacant(slot) => {
                let mut initial_caps = capabilities;
                if initial_caps.is_empty() {
                    initial_caps = Self::default_caps();
                }
                let record = NodeRecord::with_initial_interval_ms(
                    node_id.clone(),
                    initial_caps,
                    self.config.phi,
                    self.config.initial_interval_ms,
                    self.config.ewma_alpha,
                    self.config.thresholds,
                )?;
                Ok(slot.insert(record))
            }
            Entry::Occupied(slot) => {
                let existing = slot.into_mut();
                if !capabilities.is_empty() {
                    let mut merged = existing.capabilities().clone();
                    merged.extend(capabilities);
                    existing.set_capabilities(merged);
                }
                Ok(existing)
            }
        }
    }

    /// Registers `machine` idempotently, merging `capabilities` into an existing node without
    /// resetting its heartbeat window, EWMA state, or administrative mode.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` cannot be converted into a [`NodeId`] or node setup
    /// fails configuration validation.
    pub fn register_node(
        &mut self,
        machine: &str,
        capabilities: BTreeSet<CapabilityTag>,
    ) -> Result<&NodeRecord, FleetError> {
        let node_id = machine_node_id(machine)?;
        let _ = self.ensure_node_mut(&node_id, capabilities)?;
        Ok(&self.nodes[&node_id])
    }

    /// Merges additional `capabilities` into `machine`, registering it if absent.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` fails [`NodeId`] normalization or node creation fails.
    pub fn add_capabilities(
        &mut self,
        machine: &str,
        capabilities: BTreeSet<CapabilityTag>,
    ) -> Result<(), FleetError> {
        let node_id = machine_node_id(machine)?;
        let _ = self.ensure_node_mut(&node_id, capabilities)?;
        Ok(())
    }

    /// Replaces the advertised capability set of `machine` (registering it if absent).
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` fails [`NodeId`] normalization or node creation fails.
    pub fn set_capabilities(
        &mut self,
        machine: &str,
        capabilities: BTreeSet<CapabilityTag>,
    ) -> Result<(), FleetError> {
        let node_id = machine_node_id(machine)?;
        let node = self.ensure_node_mut(&node_id, capabilities.clone())?;
        node.set_capabilities(capabilities);
        Ok(())
    }

    /// Ingests an OpenSecond [`machine::Sample`] at `at` for `machine`, updating capabilities,
    /// Phi accrual inter-arrival statistics, EWMA telemetry, and hysteresis admission.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] on clock regression or invalid node/telemetry data.
    pub fn record_sample(
        &mut self,
        machine: &str,
        at: Timestamp,
        platform: Option<&str>,
        sample: &machine::Sample,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        let node_id = machine_node_id(machine)?;
        let caps = infer_capabilities(platform, Some(sample));
        let telemetry = sample_to_telemetry(sample);
        let node = self.ensure_node_mut(&node_id, caps)?;
        Ok(node.record_heartbeat(timestamp_ms(at), Some(telemetry))?)
    }

    /// Ingests a pre-built [`TelemetrySample`] (or bare heartbeat) at millisecond timestamp `now_ms`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] on clock regression or invalid telemetry bounds.
    pub fn record_telemetry(
        &mut self,
        machine: &str,
        now_ms: u64,
        telemetry: Option<TelemetrySample>,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        let node_id = machine_node_id(machine)?;
        let node = self.ensure_node_mut(&node_id, Self::default_caps())?;
        Ok(node.record_heartbeat(now_ms, telemetry)?)
    }

    /// Records a heartbeat without a new telemetry payload at `at`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] on clock regression.
    pub fn record_heartbeat(
        &mut self,
        machine: &str,
        at: Timestamp,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        self.record_telemetry(machine, timestamp_ms(at), None)
    }

    /// Ingests auto-probed host capability reports for `machine`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` fails [`NodeId`] normalization or node creation fails.
    pub fn record_capability_probes(
        &mut self,
        machine: &str,
        probes: Vec<CapabilityProbe>,
    ) -> Result<(), FleetError> {
        let node_id = machine_node_id(machine)?;
        let node = self.ensure_node_mut(&node_id, Self::default_caps())?;
        node.record_capability_probes(probes);
        Ok(())
    }

    /// Records an OS memory-pressure observation for `machine` and returns the updated gate status.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` fails [`NodeId`] normalization or node creation fails.
    pub fn observe_memory_pressure(
        &mut self,
        machine: &str,
        at: Timestamp,
        os_critical: bool,
        mem_psi_full: Option<f64>,
    ) -> Result<MemoryPressureStatus, FleetError> {
        let node_id = machine_node_id(machine)?;
        let node = self.ensure_node_mut(&node_id, Self::default_caps())?;
        Ok(node.observe_memory_pressure(timestamp_ms(at), os_critical, mem_psi_full))
    }

    /// Evaluates level-triggered reconciliation for `machine` at `at`.
    ///
    /// Returns an empty `Vec` if `machine` has not been registered yet.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `at` regresses behind the node's last heartbeat.
    pub fn reconcile_node(
        &mut self,
        machine: &str,
        at: Timestamp,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        self.reconcile_node_ms(machine, timestamp_ms(at))
    }

    /// Evaluates level-triggered reconciliation for `machine` at `now_ms`.
    ///
    /// Returns an empty `Vec` if `machine` has not been registered yet.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `now_ms` regresses behind the node's last heartbeat.
    pub fn reconcile_node_ms(
        &mut self,
        machine: &str,
        now_ms: u64,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        let node_id = machine_node_id(machine)?;
        let Some(node) = self.nodes.get_mut(&node_id) else {
            return Ok(Vec::new());
        };
        Ok(reconcile_node(node, now_ms)?)
    }

    /// Evaluates level-triggered reconciliation across all registered nodes at `at`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `at` regresses behind any node's last heartbeat.
    pub fn reconcile_all(&mut self, at: Timestamp) -> Result<Vec<FleetEvent>, FleetError> {
        self.reconcile_all_ms(timestamp_ms(at))
    }

    /// Evaluates level-triggered reconciliation across all registered nodes at `now_ms`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `now_ms` regresses behind any node's last heartbeat.
    pub fn reconcile_all_ms(&mut self, now_ms: u64) -> Result<Vec<FleetEvent>, FleetError> {
        let mut events = Vec::new();
        for node in self.nodes.values_mut() {
            events.extend(reconcile_node(node, now_ms)?);
        }
        Ok(events)
    }

    /// Administratively cordons `machine` (registering it if absent) so it refuses new work until
    /// [`Self::uncordon`].
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` fails [`NodeId`] normalization or node creation fails.
    pub fn cordon(&mut self, machine: &str, at: Timestamp) -> Result<Vec<FleetEvent>, FleetError> {
        let node_id = machine_node_id(machine)?;
        let node = self.ensure_node_mut(&node_id, Self::default_caps())?;
        Ok(node.cordon(timestamp_ms(at)))
    }

    /// Initiates a graceful drain on `machine` (registering it if absent).
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` fails [`NodeId`] normalization or node creation fails.
    pub fn drain(&mut self, machine: &str, at: Timestamp) -> Result<Vec<FleetEvent>, FleetError> {
        let node_id = machine_node_id(machine)?;
        let node = self.ensure_node_mut(&node_id, Self::default_caps())?;
        Ok(node.drain(timestamp_ms(at)))
    }

    /// Lifts a cordon or drain on `machine` at `at`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` is unknown, not cordoned/draining, or `at` regresses.
    pub fn uncordon(
        &mut self,
        machine: &str,
        at: Timestamp,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        let node_id = machine_node_id(machine)?;
        let Some(node) = self.nodes.get_mut(&node_id) else {
            return Err(LifecycleError::InvalidTransition {
                node_id,
                from: NodeState::Joining.as_str(),
                to: "active",
            }
            .into());
        };
        Ok(node.uncordon(timestamp_ms(at))?)
    }

    /// Assigns an OpenSecond runner session (`"session:<session_id>"`) onto `machine`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` is not [`NodeState::Ready`] or `session_id` is already
    /// active on `machine`.
    pub fn assign_session(
        &mut self,
        machine: &str,
        session_id: &str,
    ) -> Result<WorkloadId, FleetError> {
        let workload_id = session_workload_id(session_id)?;
        self.assign_workload(machine, workload_id.clone())?;
        Ok(workload_id)
    }

    /// Assigns `workload_id` onto `machine`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` is unknown, not [`NodeState::Ready`], or `workload_id`
    /// is already active.
    pub fn assign_workload(
        &mut self,
        machine: &str,
        workload_id: WorkloadId,
    ) -> Result<(), FleetError> {
        let node_id = machine_node_id(machine)?;
        let Some(node) = self.nodes.get_mut(&node_id) else {
            return Err(LifecycleError::NodeNotReadyForWork {
                node_id,
                state: NodeState::Joining.as_str(),
            }
            .into());
        };
        Ok(node.assign_workload(workload_id)?)
    }

    /// Removes a finished or reclaimed OpenSecond session from `machine` and reconciles at `at`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` does not track the session or `at` regresses.
    pub fn remove_session(
        &mut self,
        machine: &str,
        session_id: &str,
        at: Timestamp,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        let workload_id = session_workload_id(session_id)?;
        self.remove_workload(machine, &workload_id, timestamp_ms(at))
    }

    /// Removes `workload_id` from `machine` and reconciles at `now_ms`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `workload_id` is not active on `machine` or `now_ms` regresses.
    pub fn remove_workload(
        &mut self,
        machine: &str,
        workload_id: &WorkloadId,
        now_ms: u64,
    ) -> Result<Vec<FleetEvent>, FleetError> {
        let node_id = machine_node_id(machine)?;
        let Some(node) = self.nodes.get_mut(&node_id) else {
            return Err(LifecycleError::WorkloadNotActive {
                node_id,
                workload_id: workload_id.clone(),
            }
            .into());
        };
        Ok(node.remove_workload(workload_id, now_ms)?)
    }

    /// Places a workload deterministically across the current fleet using `requirements`.
    ///
    /// # Errors
    ///
    /// Returns [`PlacementError`] if the fleet is empty or no [`NodeState::Ready`] node matches
    /// every hard constraint.
    pub fn place(
        &self,
        requirements: &WorkloadRequirements,
    ) -> Result<PlacementOutcome, PlacementError> {
        let records: Vec<NodeRecord> = self.nodes.values().cloned().collect();
        place_workload(&records, requirements)
    }

    /// Convenience helper placing a workload matching `required_tags` and optional `preferred_machine`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if any tag or preferred node identifier is invalid, or placement
    /// fails.
    pub fn place_for_capabilities(
        &self,
        required_tags: &[&str],
        preferred_machine: Option<&str>,
    ) -> Result<PlacementOutcome, FleetError> {
        let mut tags = BTreeSet::new();
        for raw in required_tags {
            tags.insert(capability_tag(raw)?);
        }
        let preferred_node = preferred_machine.map(machine_node_id).transpose()?;
        let req = WorkloadRequirements {
            required_tags: tags,
            preferred_node,
            ..WorkloadRequirements::default()
        };
        Ok(self.place(&req)?)
    }

    /// Computes deterministic equal-jitter reconnect delay in milliseconds for `(machine, attempt)`.
    ///
    /// # Errors
    ///
    /// Returns [`FleetError`] if `machine` fails [`NodeId`] normalization or the reconnect config
    /// is invalid.
    pub fn reconnect_delay_ms(&self, machine: &str, attempt: u32) -> Result<u64, FleetError> {
        let node_id = machine_node_id(machine)?;
        Ok(reconnect_delay_ms(
            &self.config.reconnect,
            &node_id,
            attempt,
        )?)
    }

    /// Returns the raw [`NodeRecord`] for `machine`, if registered.
    #[must_use]
    pub fn node(&self, machine: &str) -> Option<&NodeRecord> {
        let node_id = machine_node_id(machine).ok()?;
        self.nodes.get(&node_id)
    }

    /// Returns all registered [`NodeRecord`] entries keyed by [`NodeId`].
    #[must_use]
    pub const fn nodes(&self) -> &BTreeMap<NodeId, NodeRecord> {
        &self.nodes
    }

    /// Returns a point-in-time [`FleetNodeSnapshot`] for `machine` at `at`, if registered.
    #[must_use]
    pub fn snapshot(&self, machine: &str, at: Timestamp) -> Option<FleetNodeSnapshot> {
        self.snapshot_ms(machine, timestamp_ms(at))
    }

    /// Returns a point-in-time [`FleetNodeSnapshot`] for `machine` at `now_ms`, if registered.
    #[must_use]
    pub fn snapshot_ms(&self, machine: &str, now_ms: u64) -> Option<FleetNodeSnapshot> {
        let node = self.node(machine)?;
        Some(FleetNodeSnapshot::from_node(node, now_ms))
    }

    /// Returns point-in-time [`FleetNodeSnapshot`] entries for all registered nodes at `at`.
    #[must_use]
    pub fn snapshots(&self, at: Timestamp) -> Vec<FleetNodeSnapshot> {
        let now_ms = timestamp_ms(at);
        self.nodes
            .values()
            .map(|node| FleetNodeSnapshot::from_node(node, now_ms))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;
    use crate::machine::{
        BatterySample, CpuSample, DiskSample, GB, GpuSample, MachineState, MemorySample, Sample,
        Seen, Thresholds, can_place_with_fleet, state_with_fleet,
    };

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millisecond(ms).unwrap()
    }

    fn healthy_sample(cpu_usage: f64) -> Sample {
        Sample {
            cpu: Some(CpuSample {
                cores: Some(8.0),
                load1: Some(1.0),
                load5: Some(1.1),
                usage: Some(cpu_usage),
            }),
            memory: Some(MemorySample {
                total: Some(64.0 * GB),
                available: Some(32.0 * GB),
                pressure: Some("normal".to_owned()),
                ..MemorySample::default()
            }),
            disks: vec![DiskSample {
                path: Some("/".to_owned()),
                total: Some(500.0 * GB),
                free: Some(200.0 * GB),
            }],
            ..Sample::default()
        }
    }

    #[test]
    fn phi_accrual_heartbeat_miss_transitions_to_suspect_and_offline_handoff() {
        let mut tracker = FleetTracker::default();

        // Steady 20s LAN heartbeats on `runner` establish tight ~500ms std_dev floor.
        for step in 1..=5 {
            tracker
                .record_sample(
                    "runner",
                    ts(step * 20_000),
                    Some("linux"),
                    &healthy_sample(0.20),
                )
                .unwrap();
        }
        let assigned = tracker.assign_session("runner", "r-1001").unwrap();
        assert_eq!(assigned.as_str(), "session:r-1001");

        // Jittery Wi-Fi heartbeats (17s / 23s) on `runner-laptop` adapt std_dev to 3_000ms.
        let mut mac_ms = 20_000;
        tracker
            .record_sample(
                "runner-laptop",
                ts(mac_ms),
                Some("darwin"),
                &healthy_sample(0.15),
            )
            .unwrap();
        for delta in [17_000, 23_000, 17_000, 23_000] {
            mac_ms += delta;
            tracker
                .record_sample(
                    "runner-laptop",
                    ts(mac_ms),
                    Some("darwin"),
                    &healthy_sample(0.15),
                )
                .unwrap();
        }
        assert_eq!(mac_ms, 100_000);

        // At +26s (126_000ms): LAN `runner` crosses Phi Suspect, while jittery `runner-laptop` stays Ready.
        let ev_suspect = tracker.reconcile_all(ts(126_000)).unwrap();
        assert!(ev_suspect.iter().any(|ev| matches!(
            ev,
            FleetEvent::StateChanged {
                node_id,
                from: NodeState::Ready,
                to: NodeState::Suspect,
                at_ms: 126_000,
            } if node_id.as_str() == "runner"
        )));
        assert!(ev_suspect.iter().any(|ev| matches!(
            ev,
            FleetEvent::NodeSuspect {
                node_id,
                phi,
                at_ms: 126_000,
            } if node_id.as_str() == "runner" && *phi >= DEFAULT_SUSPECT_THRESHOLD
        )));
        let runner_snap = tracker.snapshot("runner", ts(126_000)).unwrap();
        assert_eq!(runner_snap.state, NodeState::Suspect);
        assert_eq!(runner_snap.liveness, Liveness::Suspect);
        assert!(!tracker.node("runner").unwrap().accepts_new_work());
        assert_eq!(
            tracker
                .snapshot("runner-laptop", ts(126_000))
                .unwrap()
                .state,
            NodeState::Ready
        );

        // At +27s (127_000ms): `runner` crosses Phi Offline and hands off stranded workloads,
        // while `runner-laptop` remains Ready.
        let ev_offline = tracker.reconcile_all(ts(127_000)).unwrap();
        assert!(ev_offline.iter().any(|ev| matches!(
            ev,
            FleetEvent::NodeOffline {
                node_id,
                phi,
                stranded_workloads,
            } if node_id.as_str() == "runner"
                && *phi >= DEFAULT_OFFLINE_THRESHOLD
                && stranded_workloads == &vec![assigned.clone()]
        )));
        assert_eq!(
            tracker
                .snapshot("runner-laptop", ts(127_000))
                .unwrap()
                .state,
            NodeState::Ready
        );

        // Level-triggered re-reconciliation while still offline emits no duplicate NodeOffline.
        assert_eq!(tracker.reconcile_node("runner", ts(128_000)).unwrap(), []);
    }

    #[test]
    fn cordon_survives_offline_recovery_and_uncordons() {
        let mut tracker = FleetTracker::default();
        for step in 1..=5 {
            tracker
                .record_sample(
                    "runner",
                    ts(step * 20_000),
                    Some("linux"),
                    &healthy_sample(0.20),
                )
                .unwrap();
        }
        tracker.reconcile_all(ts(127_000)).unwrap();
        assert_eq!(
            tracker.snapshot("runner", ts(127_000)).unwrap().state,
            NodeState::Offline
        );

        // Sticky AdminMode::Cordoned survives recovery into Ready.
        tracker.cordon("runner", ts(129_000)).unwrap();
        let ev_recover = tracker
            .record_sample("runner", ts(130_000), Some("linux"), &healthy_sample(0.20))
            .unwrap();
        assert!(ev_recover.iter().any(|ev| matches!(
            ev,
            FleetEvent::NodeRecovered {
                node_id,
                from: NodeState::Offline,
                at_ms: 130_000,
            } if node_id.as_str() == "runner"
        )));
        assert_eq!(
            tracker.snapshot("runner", ts(130_000)).unwrap().state,
            NodeState::Cordoned
        );

        tracker.uncordon("runner", ts(131_000)).unwrap();
        assert_eq!(
            tracker.snapshot("runner", ts(131_000)).unwrap().state,
            NodeState::Ready
        );
    }

    #[test]
    fn ewma_smoothing_and_hysteresis_absorb_transient_spikes_without_oscillating() {
        let mut tracker = FleetTracker::default();

        // Baseline CPU = 0.20 -> Ready / Admit.
        tracker
            .record_sample("runner", ts(20_000), Some("linux"), &healthy_sample(0.20))
            .unwrap();
        let snap0 = tracker.snapshot("runner", ts(20_000)).unwrap();
        assert_eq!(snap0.state, NodeState::Ready);
        assert_eq!(snap0.admission, AdmissionState::Admit);

        // Single 100% CPU spike -> EWMA lifts to 0.3*1.0 + 0.7*0.2 = 0.44, far below enter=0.85.
        let ev_spike = tracker
            .record_sample("runner", ts(40_000), Some("linux"), &healthy_sample(1.0))
            .unwrap();
        assert_eq!(ev_spike, []);
        let snap1 = tracker.snapshot("runner", ts(40_000)).unwrap();
        assert!((snap1.ewma.cpu_usage.unwrap() - 0.44).abs() < 1e-12);
        assert_eq!(snap1.state, NodeState::Ready);
        assert_eq!(snap1.admission, AdmissionState::Admit);

        // Sustained 0.98 CPU crosses enter=0.85 on the 4th sample -> Ready -> Pressured.
        let mut entered = false;
        for step in 3..=6 {
            let evs = tracker
                .record_sample(
                    "runner",
                    ts(step * 20_000),
                    Some("linux"),
                    &healthy_sample(0.98),
                )
                .unwrap();
            if evs.iter().any(|ev| {
                matches!(
                    ev,
                    FleetEvent::StateChanged {
                        from: NodeState::Ready,
                        to: NodeState::Pressured,
                        ..
                    }
                )
            }) {
                entered = true;
            }
        }
        assert!(entered);
        let snap_pressured = tracker.snapshot("runner", ts(120_000)).unwrap();
        assert_eq!(snap_pressured.state, NodeState::Pressured);
        assert!(snap_pressured.admission.contains(PressureReason::CpuUsage));

        // Fluctuating mid-band samples (0.75 in (0.70, 0.85)) stay latched without oscillating.
        for step in 7..=12 {
            let evs = tracker
                .record_sample(
                    "runner",
                    ts(step * 20_000),
                    Some("linux"),
                    &healthy_sample(0.75),
                )
                .unwrap();
            assert_eq!(evs, [], "deadband step {step} must not oscillate");
            assert_eq!(
                tracker.snapshot("runner", ts(step * 20_000)).unwrap().state,
                NodeState::Pressured
            );
        }

        // Cool-down sample drops EWMA below recover=0.70 -> Pressured -> Ready.
        let ev_cool = tracker
            .record_sample(
                "runner",
                ts(13 * 20_000),
                Some("linux"),
                &healthy_sample(0.20),
            )
            .unwrap();
        assert!(ev_cool.iter().any(|ev| matches!(
            ev,
            FleetEvent::StateChanged {
                from: NodeState::Pressured,
                to: NodeState::Ready,
                ..
            }
        )));
        assert_eq!(
            tracker.snapshot("runner", ts(13 * 20_000)).unwrap().state,
            NodeState::Ready
        );

        // Asymmetrical EWMA helper rises quickly and decays smoothly.
        let boot = asymmetric_ewma_step(None, 0.20, 0.6, 0.2);
        assert!((boot - 0.20).abs() < 1e-12);
        let rise = asymmetric_ewma_step(Some(boot), 0.90, 0.6, 0.2);
        assert!((rise - 0.62).abs() < 1e-12);
        let fall = asymmetric_ewma_step(Some(rise), 0.20, 0.6, 0.2);
        assert!((fall - 0.536).abs() < 1e-12);
    }

    #[test]
    fn deterministic_capability_matched_placement_and_tie_breaking() {
        let mut tracker = FleetTracker::default();

        // Register in reverse lexicographic order to verify placement ignores insertion order.
        let mut ws_sample = healthy_sample(0.25);
        ws_sample.gpus.push(GpuSample {
            name: Some("RTX 5090".to_owned()),
            util: Some(0.10),
            mem_used: Some(4.0 * GB),
            mem_total: Some(32.0 * GB),
            shared: false,
            ..GpuSample::default()
        });
        tracker
            .record_sample("runner-ws", ts(20_000), Some("linux"), &ws_sample)
            .unwrap();
        tracker
            .add_capabilities(
                "runner-ws",
                BTreeSet::from([capability_tag("gpu:rtx5090").unwrap()]),
            )
            .unwrap();

        let mut mac_sample = healthy_sample(0.25);
        mac_sample.battery = Some(BatterySample {
            percent: Some(90.0),
            plugged: true,
            state: Some("charged".to_owned()),
            minutes_left: None,
        });
        tracker
            .record_sample("runner-laptop", ts(20_000), Some("darwin"), &mac_sample)
            .unwrap();
        tracker
            .add_capabilities(
                "runner-laptop",
                BTreeSet::from([capability_tag("xcode").unwrap()]),
            )
            .unwrap();

        tracker
            .record_sample("runner", ts(20_000), Some("linux"), &healthy_sample(0.25))
            .unwrap();
        tracker
            .add_capabilities(
                "runner",
                BTreeSet::from([capability_tag("browser").unwrap()]),
            )
            .unwrap();

        // 1. macOS + Xcode workload chooses `runner-laptop` and reports sorted rejections.
        let mac_outcome = tracker
            .place_for_capabilities(&["macos", "xcode"], None)
            .unwrap();
        assert_eq!(mac_outcome.chosen.node_id.as_str(), "runner-laptop");
        let rejected_ids: Vec<&str> = mac_outcome
            .rejections
            .iter()
            .map(|r| r.node_id.as_str())
            .collect();
        assert_eq!(rejected_ids, ["runner", "runner-ws"]);

        // 2. GPU 24 GiB VRAM workload chooses `runner-ws`.
        let gpu_req = WorkloadRequirements {
            required_tags: BTreeSet::from([
                capability_tag("linux").unwrap(),
                capability_tag("gpu:rtx5090").unwrap(),
            ]),
            min_vram_bytes: 24 * GIB,
            ..WorkloadRequirements::default()
        };
        let gpu_outcome = tracker.place(&gpu_req).unwrap();
        assert_eq!(gpu_outcome.chosen.node_id.as_str(), "runner-ws");

        // 3. Equal scores break ties deterministically by ascending NodeId (`runner` < `runner-laptop` < `runner-ws`).
        let mut tie_tracker = FleetTracker::default();
        for name in ["runner-ws", "runner-laptop", "runner"] {
            tie_tracker
                .record_sample(name, ts(20_000), Some("linux"), &healthy_sample(0.25))
                .unwrap();
        }
        let tie_outcome = tie_tracker
            .place_for_capabilities(&["runner"], None)
            .unwrap();
        assert_eq!(tie_outcome.chosen.node_id.as_str(), "runner");

        // 4. Preferred eligible node receives bonus; cordoning it excludes it with NotReady.
        let pref_outcome = tie_tracker
            .place_for_capabilities(&["runner"], Some("runner-laptop"))
            .unwrap();
        assert_eq!(pref_outcome.chosen.node_id.as_str(), "runner-laptop");
        assert!(pref_outcome.chosen.preferred);

        tie_tracker.cordon("runner-laptop", ts(25_000)).unwrap();
        let post_cordon = tie_tracker
            .place_for_capabilities(&["runner"], Some("runner-laptop"))
            .unwrap();
        assert_eq!(post_cordon.chosen.node_id.as_str(), "runner");
        assert!(post_cordon.rejections.iter().any(|r| {
            r.node_id.as_str() == "runner-laptop"
                && r.reasons.contains(&RejectionReason::NotReady {
                    state: NodeState::Cordoned,
                })
        }));
    }

    #[test]
    fn reconnect_backoff_is_deterministic_bounded_and_overflow_safe() {
        let tracker = FleetTracker::default();
        for machine in ["runner", "runner-laptop", "runner-ws"] {
            for attempt in 0..=10 {
                let d1 = tracker.reconnect_delay_ms(machine, attempt).unwrap();
                let d2 = tracker.reconnect_delay_ms(machine, attempt).unwrap();
                assert_eq!(d1, d2);
                let (lo, hi) = tracker
                    .config()
                    .reconnect
                    .jitter_bounds_ms(attempt)
                    .unwrap();
                assert!((lo..=hi).contains(&d1), "{machine} attempt {attempt}: {d1}");
            }
            let max_delay = tracker.reconnect_delay_ms(machine, u32::MAX).unwrap();
            assert!((30_000..=60_000).contains(&max_delay));
        }
    }

    #[test]
    fn machine_state_with_fleet_handles_restart_grace_critical_raw_and_cordon() {
        let limits = Thresholds::default();
        let mut tracker = FleetTracker::from_machine_thresholds(&limits).unwrap();
        let t0 = ts(1_000_000_000_000);
        let sample = healthy_sample(0.20);

        for step in 0..=3 {
            let at = t0 + SignedDuration::from_secs(step * 20);
            tracker
                .record_sample("runner", at, Some("linux"), &sample)
                .unwrap();
        }
        let last_at = t0 + SignedDuration::from_secs(60);

        // At +26s after last heartbeat, Phi marks Suspect -> MachineState::Stale (before 60s static rule).
        let at_26 = last_at + SignedDuration::from_secs(26);
        tracker.reconcile_all(at_26).unwrap();
        let snap_26 = tracker.snapshot("runner", at_26).unwrap();
        let seen = Seen {
            sample: &sample,
            at: last_at,
        };
        let (st_26, _) = state_with_fleet(Some(&seen), Some(&snap_26), t0, at_26, &limits);
        assert_eq!(st_26, MachineState::Stale);

        // At +27s after last heartbeat, Phi marks Offline -> MachineState::Offline unless within restart grace.
        let at_27 = last_at + SignedDuration::from_secs(27);
        tracker.reconcile_all(at_27).unwrap();
        let snap_27 = tracker.snapshot("runner", at_27).unwrap();
        let (st_27, age_27) = state_with_fleet(Some(&seen), Some(&snap_27), t0, at_27, &limits);
        assert_eq!(st_27, MachineState::Offline);
        assert!(
            can_place_with_fleet(st_27, age_27, Some(&sample), Some(&snap_27), &limits).is_err()
        );

        // Restart grace: server started after `last_at` and less than `offline_seconds` ago -> stays Stale.
        let restarted = at_27 - SignedDuration::from_secs(10);
        let (st_grace, _) =
            state_with_fleet(Some(&seen), Some(&snap_27), restarted, at_27, &limits);
        assert_eq!(st_grace, MachineState::Stale);

        // Cordon yields Low with descriptive reason.
        tracker
            .record_sample("runner", at_27, Some("linux"), &sample)
            .unwrap();
        tracker.cordon("runner", at_27).unwrap();
        let snap_cordoned = tracker.snapshot("runner", at_27).unwrap();
        let seen_now = Seen {
            sample: &sample,
            at: at_27,
        };
        let (st_cordon, age_cordon) =
            state_with_fleet(Some(&seen_now), Some(&snap_cordoned), t0, at_27, &limits);
        assert_eq!(st_cordon, MachineState::Low);
        assert_eq!(
            can_place_with_fleet(
                st_cordon,
                age_cordon,
                Some(&sample),
                Some(&snap_cordoned),
                &limits
            ),
            Err("it is cordoned (not accepting new sessions)".to_owned())
        );
    }
}
