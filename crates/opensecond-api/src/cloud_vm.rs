//! Zero-open-ports cloud VM lifecycle contracts (`/api/cloud/vms/*`).
//!
//! These wire types wrap `opensecond-provisioner`'s `CloudVmProfile` and `VmSleepMachine`:
//!
//! - `GET  /api/cloud/vms`: list tracked cloud VMs and their sleep/wake state.
//! - `POST /api/cloud/vms`: validate a zero-open-ports `CloudVmProfile`, render cloud-init YAML
//!   without exposing inbound ports, and register its `VmSleepMachine`.
//! - `GET  /api/cloud/vms/{id}`: read one cloud VM snapshot.
//! - `POST /api/cloud/vms/{id}/wake`: wake a sleeping/hibernated VM or keep it warm.
//! - `POST /api/cloud/vms/{id}/sleep`: trigger display sleep or VM hibernation.
//! - `POST /api/cloud/vms/{id}/activity`: record activity or advance idle timers (`tick`).
//! - `DELETE /api/cloud/vms/{id}`: shut down and remove a cloud VM record.

use serde::{Deserialize, Serialize};

use crate::serde_util::is_false;
use crate::time::Timestamp;

/// Lifecycle state of a managed cloud VM, mirroring `opensecond-provisioner`'s `VmState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CloudVmState {
    /// Initial creation and bootstrap in progress.
    Provisioning,
    /// Compute and display are awake.
    Running,
    /// Compute is awake, while virtual display encoding is suspended.
    DisplayAsleep,
    /// Suspend or snapshot operation is in progress.
    Hibernating,
    /// Compute is suspended; persistent storage remains intact.
    Hibernated,
    /// Resume operation is in progress.
    Waking,
    /// Shutdown and teardown are in progress.
    Stopping,
    /// Terminal state after destruction completes.
    Destroyed,
}

impl CloudVmState {
    /// Stable snake-case wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Provisioning => "provisioning",
            Self::Running => "running",
            Self::DisplayAsleep => "display_asleep",
            Self::Hibernating => "hibernating",
            Self::Hibernated => "hibernated",
            Self::Waking => "waking",
            Self::Stopping => "stopping",
            Self::Destroyed => "destroyed",
        }
    }
}

/// Trigger explaining why a cloud VM is waking or kept warm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CloudVmWakeReason {
    /// Outbound relay knock arrived for a hibernated VM.
    KnockToWake,
    /// Upcoming scheduled job entered its pre-wake lead window.
    ScheduledPreWake,
    /// An active task or turn began and needs compute.
    ActiveTask,
    /// A live-screen viewer attached.
    ViewerAttached,
}

/// Requested sleep stage for `POST /api/cloud/vms/{id}/sleep`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CloudVmSleepMode {
    /// Pause virtual display encoding while compute stays warm.
    Display,
    /// Attempt full VM hibernation (deferred automatically if guarded by tasks or viewers).
    #[default]
    Hibernate,
}

/// Activity classification accepted by `POST /api/cloud/vms/{id}/activity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CloudVmActivityKind {
    /// Mutating user or agent work (resets hibernation timer only).
    Mutating,
    /// Interactive display input (resets both timers and wakes a sleeping display).
    DisplayInteraction,
    /// Passive read or status poll (never resets idle timers).
    BackgroundPoll,
    /// Clock tick allowing elapsed idle timeouts and scheduled pre-wakes to fire.
    Tick,
}

/// Outbound-only encrypted relay uplink configuration for a cloud VM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CloudVmRelayUplink {
    /// Secure WebSocket endpoint (`wss://relay.example.com/v1/uplink`).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 2048)))]
    pub endpoint: String,
    /// Optional pinned relay static public key (base64/base64url).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub relay_public_key: Option<String>,
    /// Optional region routing hint (`[a-z0-9-]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub region_hint: Option<String>,
    /// Keepalive interval in seconds (`5..=300`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub keepalive_secs: Option<u16>,
    /// Maximum concurrent multiplexed streams (`1..=1024`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub max_streams: Option<u16>,
}

/// Delivery channel feeding the one-time bootstrap claim secret to `stdin`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CloudVmClaimDelivery {
    /// Reads the claim secret directly from process `stdin`.
    Stdin,
    /// Reads from an ephemeral root-only runtime file under `/run/` or `/var/run/`.
    SecretFile {
        /// Runtime secret file path.
        path: String,
    },
    /// Fetches a single-use claim bundle over `HTTPS`.
    OneTimeEndpoint {
        /// Single-use `https://` endpoint URL.
        url: String,
    },
}

/// Non-secret bootstrap claim metadata (never carries reusable secrets).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CloudVmClaimConfig {
    /// Single-use claim identifier (`[A-Za-z0-9_-]`, 8 to 128 bytes).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub claim_id: String,
    /// Delivery channel feeding `stdin`.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub delivery: CloudVmClaimDelivery,
    /// Optional expiry window in seconds (`1..=3600`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub ttl_secs: Option<u32>,
}

/// Persistent volume encryption policy enforced at VM bootstrap.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CloudVmVolumeEncryption {
    /// Platform-managed `KMS` encrypted block volume.
    KmsManaged {
        /// Opaque `KMS` key reference.
        #[serde(rename = "keyRef")]
        key_ref: String,
        /// Require boot-time mount verification.
        #[serde(rename = "requireBootVerification", default = "default_true")]
        require_boot_verification: bool,
    },
    /// `LUKS2` mapper unlocked via `KMS` outside user data.
    Luks2KmsUnwrap {
        /// Opaque `KMS` key reference.
        #[serde(rename = "keyRef")]
        key_ref: String,
        /// Expected mount path under `/var/lib/opensecond`.
        #[serde(rename = "mountPath")]
        mount_path: String,
    },
    /// Local `LUKS2` container unlocked with a root-only keyfile generated on first boot.
    Luks2LocalKeyfile,
}

/// Local-only bind address for a cloud VM's optional `Selkies` display sidecar.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CloudVmSidecarBind {
    /// Loopback TCP socket (`127.0.0.1`, `::1`, or `localhost`, port `>= 1024`).
    LoopbackTcp {
        /// Loopback host literal.
        host: String,
        /// Unprivileged port (`>= 1024`).
        port: u16,
    },
    /// Internal Unix domain socket under `/run/opensecond/` or `/var/run/opensecond/`.
    UnixSocket {
        /// Absolute socket path ending in `.sock`.
        path: String,
    },
}

/// Optional virtual display and `Selkies` sidecar settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CloudVmDisplayConfig {
    /// Strictly local or internal Unix-socket bind address.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub bind: CloudVmSidecarBind,
    /// Virtual framebuffer width in pixels (`640..=3840`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub width: Option<u16>,
    /// Virtual framebuffer height in pixels (`480..=2160`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub height: Option<u16>,
    /// Maximum encoded frame rate (`1..=60`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub max_fps: Option<u8>,
    /// Prefer `WebRTC` (`DTLS-SRTP`) with signaling over the relay.
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_webrtc: bool,
}

/// Two-stage sleep timeout policy for a cloud VM.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CloudVmSleepPolicy {
    /// Seconds of viewer idle time before stopping display encoding (default 120).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub display_idle_timeout_secs: Option<u64>,
    /// Seconds of true idle time before hibernating the VM (default 900).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub true_idle_timeout_secs: Option<u64>,
    /// Pre-wake lead window before scheduled jobs in seconds (default 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub pre_wake_lead_secs: Option<u64>,
}

/// Request body for `POST /api/cloud/vms`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CreateCloudVmRequest {
    /// Validated cloud VM identifier (`[A-Za-z0-9._:/-]`, max 128 bytes).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub id: String,
    /// Lowercase RFC 1123 hostname.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 253)))]
    pub hostname: String,
    /// Outbound-only encrypted relay uplink.
    #[cfg_attr(feature = "validate", garde(dive))]
    pub relay_uplink: CloudVmRelayUplink,
    /// Single-use claim bootstrap metadata.
    #[cfg_attr(feature = "validate", garde(dive))]
    pub claim: CloudVmClaimConfig,
    /// Persistent volume encryption expectation.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub volume_encryption: CloudVmVolumeEncryption,
    /// Optional local-only display and `Selkies` streaming sidecar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub display_sidecar: Option<CloudVmDisplayConfig>,
    /// Enable the companion runner unit on boot (defaults to `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_runner: bool,
    /// Block outbound access to `169.254.169.254` (defaults to `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub block_metadata_service: bool,
    /// Optional pinned server release version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub opensecond_version: Option<String>,
    /// Requested public inbound ports — must remain empty; any value fails validation.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub public_inbound_ports: Vec<u16>,
    /// Optional sleep policy overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub sleep_policy: Option<CloudVmSleepPolicy>,
    /// Start the sleep machine in `running` state immediately (defaults to `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub start_running: bool,
}

/// Request body for `POST /api/cloud/vms/{id}/wake`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CloudVmWakeRequest {
    /// Why the VM is waking (defaults to `knock_to_wake`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub reason: Option<CloudVmWakeReason>,
    /// Immediately mark `wake_completed` when the machine enters `waking` (defaults to `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub complete_immediately: bool,
}

impl Default for CloudVmWakeRequest {
    fn default() -> Self {
        Self {
            reason: None,
            complete_immediately: true,
        }
    }
}

/// Request body for `POST /api/cloud/vms/{id}/sleep`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CloudVmSleepRequest {
    /// Sleep stage to request (`display` or `hibernate`; defaults to `hibernate`).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: CloudVmSleepMode,
    /// Immediately mark `hibernation_completed` when entering `hibernating` (defaults to `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub complete_immediately: bool,
}

impl Default for CloudVmSleepRequest {
    fn default() -> Self {
        Self {
            mode: CloudVmSleepMode::default(),
            complete_immediately: true,
        }
    }
}

/// Request body for `POST /api/cloud/vms/{id}/activity`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CloudVmActivityRequest {
    /// Activity sample or clock tick.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: CloudVmActivityKind,
    /// Optional monotonic seconds to advance before applying the event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub advance_seconds: Option<u64>,
}

/// Transition summary returned after a `VmSleepMachine` event.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CloudVmTransitionView {
    /// State before the transition.
    pub previous: CloudVmState,
    /// State after the transition.
    pub current: CloudVmState,
    /// Whether the lifecycle state changed.
    pub state_changed: bool,
    /// Structured command names emitted by `VmSleepMachine`.
    pub commands: Vec<String>,
    /// Structured notice names emitted by `VmSleepMachine`.
    pub notices: Vec<String>,
}

/// Non-secret snapshot of one managed zero-open-ports cloud VM.
#[expect(
    clippy::struct_excessive_bools,
    reason = "wire snapshot mirrors independent boolean posture flags from CloudVmProfile and VmSleepMachine"
)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CloudVmSnapshot {
    /// Stable cloud VM identifier.
    pub id: String,
    /// Lowercase RFC 1123 hostname.
    pub hostname: String,
    /// Current lifecycle state from `VmSleepMachine`.
    pub state: CloudVmState,
    /// Public inbound TCP ports opened on the VM (always empty).
    pub open_inbound_ports: Vec<u16>,
    /// Always `true` for validated `CloudVmProfile` instances.
    pub zero_open_ports: bool,
    /// Always `true`: SSH is disabled and masked.
    pub ssh_disabled: bool,
    /// Outbound-only `wss://` relay uplink endpoint.
    pub relay_endpoint: String,
    /// Encryption mode name (`kms_managed`, `luks2_kms_unwrap`, or `luks2_local_keyfile`).
    pub encryption_mode: String,
    /// Whether a local virtual display sidecar is configured.
    pub has_display: bool,
    /// Canonical local bind string (`127.0.0.1:8080` or `unix:///run/opensecond/...`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_bind: Option<String>,
    /// Virtual display width in pixels when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_width: Option<u16>,
    /// Virtual display height in pixels when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_height: Option<u16>,
    /// Maximum frame rate when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_max_fps: Option<u8>,
    /// Whether `WebRTC` (`DTLS-SRTP`) is enabled for the sidecar.
    #[serde(default, skip_serializing_if = "is_false")]
    pub display_webrtc: bool,
    /// Active tasks guarding hibernation.
    pub active_tasks: u32,
    /// Active live-screen viewers guarding display sleep and hibernation.
    pub active_viewers: u32,
    /// Whether active compute billing applies in the current state.
    pub is_billed_compute: bool,
    /// Whether hibernation is currently permitted with no active guards.
    pub can_hibernate: bool,
    /// Configured display idle timeout in seconds.
    pub display_idle_timeout_secs: u64,
    /// Configured true-idle hibernation timeout in seconds.
    pub true_idle_timeout_secs: u64,
    /// Size of the rendered zero-open-ports cloud-init YAML in bytes.
    pub cloud_init_bytes: usize,
    /// Creation timestamp (RFC 3339).
    pub created_at: Timestamp,
    /// Last update timestamp (RFC 3339).
    pub updated_at: Timestamp,
}

/// Response for `GET /api/cloud/vms`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CloudVmsPage {
    /// Registered cloud VMs ordered by identifier.
    pub vms: Vec<CloudVmSnapshot>,
}

/// Response for wake, sleep, and activity actions on a cloud VM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CloudVmActionResponse {
    /// Updated VM snapshot.
    pub vm: CloudVmSnapshot,
    /// Transition details produced by `VmSleepMachine`.
    pub transition: CloudVmTransitionView,
}

/// Response for `DELETE /api/cloud/vms/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DeleteCloudVmResponse {
    /// Deleted VM identifier.
    pub id: String,
    /// Whether the VM record was destroyed and removed.
    pub deleted: bool,
    /// Final VM state (`destroyed`).
    pub final_state: CloudVmState,
}

/// Compact cloud VM line carried inside `GET /api/state`'s additive `cloudVms` field.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CloudVmBrief {
    /// Stable cloud VM identifier.
    pub id: String,
    /// Lowercase hostname.
    pub hostname: String,
    /// Current lifecycle state.
    pub state: CloudVmState,
    /// Whether a local display sidecar is configured.
    pub has_display: bool,
    /// Attached live-screen viewer count.
    pub active_viewers: u32,
    /// Always `true` for zero-open-ports profiles.
    pub zero_open_ports: bool,
    /// Last update timestamp (RFC 3339).
    pub updated_at: Timestamp,
}

/// Additive summary of managed cloud VMs carried optionally on `GET /api/state`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CloudVmStateSummary {
    /// Total tracked cloud VMs.
    pub total: u32,
    /// VMs in `running` state.
    pub running: u32,
    /// VMs in `display_asleep` state.
    pub display_asleep: u32,
    /// VMs in `hibernated` or `hibernating` state.
    pub hibernated: u32,
    /// VMs in `waking` or `provisioning` state.
    pub waking: u32,
    /// Whether every tracked VM enforces zero public inbound ports.
    pub zero_open_ports: bool,
    /// Compact status entries for display without extra polling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vms: Vec<CloudVmBrief>,
}

const fn default_true() -> bool {
    true
}
