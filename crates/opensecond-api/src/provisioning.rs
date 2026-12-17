//! Open-core self-hosted server provisioning (`/api/provisioning/*`).
//!
//! These types describe the HTTP and SSE wire contract around `opensecond-provisioner`:
//!
//! - `GET  /api/provisioning/providers`: curated self-hosting options (`digital_ocean`, `hetzner`,
//!   and `generic_linux`) with allow-listed regions and sizes.
//! - `POST /api/provisioning/render`: render hardened cloud-init YAML and/or a one-line
//!   `curl ... | sudo sh` command, optionally minting a single-use Wave 3A `--join-primary` code.
//! - `POST /api/provisioning/runs`: launch an asynchronous rollback-first provisioning run.
//! - `GET  /api/provisioning/runs`: list non-secret provisioning run snapshots.
//! - `GET  /api/provisioning/runs/{id}`: read a single provisioning run snapshot.
//! - `GET  /api/provisioning/runs/{id}/events`: stream structured SSE progress events
//!   (`event: provision`).
//! - `POST /api/provisioning/runs/{id}/destroy`: cancel an active run or destroy its server.
//! - `DELETE /api/provisioning/runs/{id}`: remove a run record (tearing down first if requested).
//!
//! Provider API tokens and join codes are redacted in `Debug` output, zeroized on drop, and
//! never echoed back in run snapshots or progress events.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize as _;

use crate::serde_util::is_false;

/// SSE `event:` name for provisioning progress events.
pub const PROVISIONING_EVENT: &str = "provision";

/// Request header optionally carrying a provider API token for `DELETE /api/provisioning/runs/{id}`.
pub const PROVIDER_API_TOKEN_HEADER: &str = "x-provider-api-token";

/// TCP ports left open by the rendered server firewall (`22`, `80`, `443`).
pub const OPEN_TCP_PORTS: [u16; 3] = [22, 80, 443];

/// Maximum cloud-init user-data length accepted across all supported cloud providers (`32 KiB`).
pub const MAX_CLOUD_INIT_BYTES: usize = 32 * 1024;

/// Placeholder printed in `Debug` output instead of secret values.
struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("..")
    }
}

/// Supported self-hosting provisioning targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ProvisionProvider {
    /// `DigitalOcean` droplets via the `/v2` API.
    DigitalOcean,
    /// Hetzner Cloud servers via the `/v1` API.
    Hetzner,
    /// Existing Linux or macOS machine set up via a one-line installer command.
    GenericLinux,
}

impl ProvisionProvider {
    /// Every provider in stable display order.
    pub const ALL: [Self; 3] = [Self::DigitalOcean, Self::Hetzner, Self::GenericLinux];

    /// Stable wire name (`digital_ocean`, `hetzner`, `generic_linux`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DigitalOcean => "digital_ocean",
            Self::Hetzner => "hetzner",
            Self::GenericLinux => "generic_linux",
        }
    }

    /// Whether this provider supports API-driven server creation and teardown.
    #[must_use]
    pub const fn has_api(self) -> bool {
        matches!(self, Self::DigitalOcean | Self::Hetzner)
    }
}

impl fmt::Display for ProvisionProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when parsing a [`ProvisionProvider`] from a string fails.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error)]
#[error(
    "unknown provisioning provider `{value}`; expected digital_ocean, hetzner, or generic_linux"
)]
pub struct ProvisionProviderParseError {
    /// Unrecognized input string.
    pub value: String,
}

impl FromStr for ProvisionProvider {
    type Err = ProvisionProviderParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "digital_ocean" | "digitalocean" => Ok(Self::DigitalOcean),
            "hetzner" => Ok(Self::Hetzner),
            "generic_linux" | "generic-linux" => Ok(Self::GenericLinux),
            _ => Err(ProvisionProviderParseError {
                value: s.to_owned(),
            }),
        }
    }
}

/// CPU architecture of a server size option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ProvisionArchitecture {
    /// 64-bit x86.
    X86_64,
    /// 64-bit ARM.
    Arm64,
}

/// Lifecycle stage of a provisioning run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ProvisionStage {
    /// Checking inputs, rendering cloud-init, and validating allow-listed options.
    Validating,
    /// Creating the cloud server via the provider API.
    CreatingServer,
    /// Waiting for the server to boot and receive a public IPv4 address.
    WaitingForIp,
    /// Enabling backups if requested and waiting for cloud-init bootstrap.
    Bootstrapping,
    /// Waiting for the installed server to answer healthy.
    WaitingForHealth,
    /// Server is healthy and ready (terminal).
    Ready,
    /// Destroying the server after a failure or cancellation.
    RollingBack,
    /// Run finished in failure (terminal).
    Failed,
}

impl ProvisionStage {
    /// Stable lowercase wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Validating => "validating",
            Self::CreatingServer => "creating_server",
            Self::WaitingForIp => "waiting_for_ip",
            Self::Bootstrapping => "bootstrapping",
            Self::WaitingForHealth => "waiting_for_health",
            Self::Ready => "ready",
            Self::RollingBack => "rolling_back",
            Self::Failed => "failed",
        }
    }

    /// Whether no further stage transitions can happen.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Ready | Self::Failed)
    }
}

impl fmt::Display for ProvisionStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Result of rollback handling after a failed provisioning run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ProvisionRollbackOutcome {
    /// Failure happened before a server was created.
    NotNeeded,
    /// The created server was destroyed cleanly.
    Destroyed {
        /// Destroyed cloud server id.
        #[serde(rename = "serverId")]
        server_id: String,
    },
    /// The server was kept running because `autoDeleteOnFailure` was disabled.
    KeptByRequest {
        /// Kept cloud server id.
        #[serde(rename = "serverId")]
        server_id: String,
    },
    /// Automatic rollback could not destroy the server; operator intervention is needed.
    DestroyFailed {
        /// Cloud server id that remains active.
        #[serde(rename = "serverId")]
        server_id: String,
        /// Redacted error summary.
        error: String,
    },
    /// `create_server` lost its connection before returning a server id.
    CreateOutcomeUnknown {
        /// Server hostname/name to look up under the `opensecond-provisioner` tag or label.
        name: String,
    },
}

/// Kind of event carried by [`ProvisionProgressEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ProvisionProgressKind {
    /// The run entered [`ProvisionProgressEvent::stage`].
    Entered,
    /// A poll in the current stage observed a non-terminal state.
    Waiting {
        /// One-based poll count inside the stage.
        attempt: u32,
        /// Non-secret status summary observed by the poll.
        observed: String,
    },
    /// A rollback destroy attempt hit a transient error and will retry.
    RetryingDestroy {
        /// One-based failed attempt number.
        attempt: u32,
        /// Redacted error summary.
        error: String,
    },
    /// The run ended in [`ProvisionStage::Failed`].
    Failed {
        /// Stage during which the failure occurred.
        #[serde(rename = "failedStage")]
        failed_stage: ProvisionStage,
        /// Redacted failure reason.
        error: String,
        /// Rollback action taken for any created server.
        rollback: ProvisionRollbackOutcome,
    },
    /// The provisioned server was explicitly destroyed after the run finished.
    Destroyed {
        /// Destroyed cloud server id.
        #[serde(rename = "serverId")]
        server_id: String,
    },
}

/// Allow-listed region option for a cloud provider.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvisionRegionOption {
    /// Provider region slug (`nyc3`, `ash`, `fsn1`, ...).
    pub id: String,
    /// Human-readable location label.
    pub name: String,
    /// Whether this region is currently selectable.
    pub available: bool,
}

/// Allow-listed hardware size option for a cloud provider.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvisionSizeOption {
    /// Provider size slug (`s-2vcpu-4gb`, `cpx21`, ...).
    pub id: String,
    /// Human-readable size description.
    pub name: String,
    /// Virtual CPU count.
    pub vcpus: u32,
    /// Memory in MiB.
    pub memory_mb: u64,
    /// Root disk capacity in GB.
    pub disk_gb: u64,
    /// CPU architecture.
    pub architecture: ProvisionArchitecture,
    /// Allow-listed region ids where this size is offered.
    pub regions: Vec<String>,
    /// Whether this size is currently selectable.
    pub available: bool,
}

/// Metadata and allow-listed options for one self-hosting provider.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvisionProviderCatalog {
    /// Provider identifier.
    pub provider: ProvisionProvider,
    /// Display name (`DigitalOcean`, `Hetzner Cloud`, `Generic Linux`).
    pub display_name: String,
    /// Whether server creation/teardown runs via a provider API.
    pub has_api: bool,
    /// Default base OS image slug/name when `hasApi` is `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_image: Option<String>,
    /// Conventional environment variable for the CLI (`DO_API_TOKEN`, `HCLOUD_TOKEN`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_env_var: Option<String>,
    /// Allow-listed regions (`empty` for `generic_linux`).
    pub regions: Vec<ProvisionRegionOption>,
    /// Allow-listed sizes (`empty` for `generic_linux`).
    pub sizes: Vec<ProvisionSizeOption>,
}

/// `GET /api/provisioning/providers`: self-hosting provider catalog and hardening constraints.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvisionProvidersResponse {
    /// Supported providers and their allow-listed regions and sizes.
    pub providers: Vec<ProvisionProviderCatalog>,
    /// TCP ports left open by the firewall (`[22, 80, 443]`).
    pub open_tcp_ports: Vec<u16>,
    /// Maximum cloud-init user-data size in bytes (`32768`).
    pub max_user_data_bytes: usize,
    /// Supported SSH public key prefixes.
    pub supported_ssh_key_types: Vec<String>,
}

/// Non-secret metadata returned when provisioning mints a Wave 3A transfer ticket.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MintedJoinTransfer {
    /// When the single-use transfer ticket expires (RFC 3339 UTC timestamp).
    pub expires_at: String,
    /// Reachable source server URL embedded in the transfer flow.
    pub source_url: String,
    /// Key confirmation fingerprint (16 lowercase hex chars).
    pub fingerprint: String,
    /// Whether `machine.key` continuity material is bundled.
    #[serde(default)]
    pub include_machine_key: bool,
}

/// `POST /api/provisioning/render`: inputs for rendering deterministic cloud-init YAML and/or
/// a generic Linux install command.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent provisioning option flags on the wire DTO"
)]
pub struct RenderProvisionRequest {
    /// Target provider (`digital_ocean`, `hetzner`, or `generic_linux`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub provider: ProvisionProvider,
    /// Provider region slug (required for cloud-init rendering on API providers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub region: Option<String>,
    /// Provider size slug (required for cloud-init rendering on API providers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub size: Option<String>,
    /// Lowercase RFC 1123 hostname (required for cloud-init; optional for `generic_linux` command).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub hostname: Option<String>,
    /// OpenSSH public keys authorized for root login.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "validate", garde(length(max = 16)))]
    pub ssh_public_keys: Vec<String>,
    /// Mint a single-use Wave 3A transfer code on this server and embed it as `--join-primary`.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub join_primary: bool,
    /// Explicit single-use join code from an existing primary (mutually exclusive with `joinPrimary`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub join_primary_code: Option<String>,
    /// Optional lifetime in seconds (`60..=3600`) when minting a Wave 3A join code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 60, max = 3600)))]
    pub join_primary_ttl_seconds: Option<u64>,
    /// Include `machine.key` continuity envelope when minting a Wave 3A transfer ticket.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub include_machine_key: bool,
    /// Put `/var/lib/opensecond` on a LUKS2-encrypted volume in cloud-init.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_encrypted_data_volume: bool,
    /// Enable provider automatic backups.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_backups: bool,
    /// Optional OpenSecond release version (`0.1.0-alpha.19`); omitted uses latest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub opensecond_version: Option<String>,
    /// Optional custom HTTPS installer URL mirror for `generic_linux`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub installer_url: Option<String>,
}

impl fmt::Debug for RenderProvisionRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderProvisionRequest")
            .field("provider", &self.provider)
            .field("region", &self.region)
            .field("size", &self.size)
            .field("hostname", &self.hostname)
            .field("ssh_public_keys_len", &self.ssh_public_keys.len())
            .field("join_primary", &self.join_primary)
            .field(
                "join_primary_code",
                &self.join_primary_code.as_ref().map(|_| Redacted),
            )
            .field("join_primary_ttl_seconds", &self.join_primary_ttl_seconds)
            .field("include_machine_key", &self.include_machine_key)
            .field(
                "enable_encrypted_data_volume",
                &self.enable_encrypted_data_volume,
            )
            .field("enable_backups", &self.enable_backups)
            .field("opensecond_version", &self.opensecond_version)
            .field("installer_url", &self.installer_url)
            .finish()
    }
}

impl Drop for RenderProvisionRequest {
    fn drop(&mut self) {
        self.join_primary_code.zeroize();
    }
}

/// `POST /api/provisioning/render`: deterministic cloud-init YAML and/or generic Linux command.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RenderProvisionResponse {
    /// Target provider.
    pub provider: ProvisionProvider,
    /// Rendered cloud-init YAML when requested/applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_init: Option<String>,
    /// Size of `cloudInit` in bytes when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_init_bytes: Option<usize>,
    /// Rendered `curl ... | sudo sh` command when `provider` is `generic_linux`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_command: Option<String>,
    /// TCP ports left open by the firewall (`[22, 80, 443]`).
    pub open_tcp_ports: Vec<u16>,
    /// Metadata for the single-use Wave 3A transfer ticket minted during render, if requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_transfer: Option<MintedJoinTransfer>,
}

impl fmt::Debug for RenderProvisionResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderProvisionResponse")
            .field("provider", &self.provider)
            .field("cloud_init", &self.cloud_init.as_ref().map(|_| Redacted))
            .field("cloud_init_bytes", &self.cloud_init_bytes)
            .field(
                "install_command",
                &self.install_command.as_ref().map(|_| Redacted),
            )
            .field("open_tcp_ports", &self.open_tcp_ports)
            .field("join_transfer", &self.join_transfer)
            .finish()
    }
}

/// `POST /api/provisioning/runs`: request to create and bootstrap a cloud server.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent provisioning option flags on the wire DTO"
)]
pub struct CreateProvisionRunRequest {
    /// Cloud provider (`digital_ocean` or `hetzner`).
    #[cfg_attr(feature = "validate", garde(skip))]
    pub provider: ProvisionProvider,
    /// Provider API token (used transiently for this run; never logged or persisted).
    #[cfg_attr(
        feature = "validate",
        garde(
            length(min = 1, max = 512),
            custom(crate::rules::not_blank),
            custom(crate::rules::one_line)
        )
    )]
    pub api_token: String,
    /// Allow-listed provider region slug (`nyc3`, `ash`, ...).
    #[cfg_attr(
        feature = "validate",
        garde(length(min = 1, max = 64), custom(crate::rules::one_line))
    )]
    pub region: String,
    /// Allow-listed provider size slug (`s-2vcpu-4gb`, `cpx21`, ...).
    #[cfg_attr(
        feature = "validate",
        garde(length(min = 1, max = 64), custom(crate::rules::one_line))
    )]
    pub size: String,
    /// Lowercase RFC 1123 hostname (`opensecond-1` or `opensecond.example.com`).
    #[cfg_attr(
        feature = "validate",
        garde(length(min = 1, max = 253), custom(crate::rules::one_line))
    )]
    pub hostname: String,
    /// OpenSSH public keys authorized for root login (at least one required).
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 16)))]
    pub ssh_public_keys: Vec<String>,
    /// Mint a single-use Wave 3A transfer code on this server so the new host joins as primary.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub join_primary: bool,
    /// Explicit single-use join code from another primary (mutually exclusive with `joinPrimary`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub join_primary_code: Option<String>,
    /// Optional lifetime in seconds (`60..=3600`) when minting a Wave 3A join code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 60, max = 3600)))]
    pub join_primary_ttl_seconds: Option<u64>,
    /// Include `machine.key` continuity envelope when minting a Wave 3A transfer ticket.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub include_machine_key: bool,
    /// Put `/var/lib/opensecond` on a LUKS2-encrypted data volume.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_encrypted_data_volume: bool,
    /// Turn on provider automatic backups.
    #[serde(default, skip_serializing_if = "is_false")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_backups: bool,
    /// Optional OpenSecond release version (`0.1.0-alpha.19`); omitted installs latest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub opensecond_version: Option<String>,
    /// Automatically delete the server if any step after creation fails (defaults to `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub auto_delete_on_failure: Option<bool>,
}

impl fmt::Debug for CreateProvisionRunRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateProvisionRunRequest")
            .field("provider", &self.provider)
            .field("api_token", &Redacted)
            .field("region", &self.region)
            .field("size", &self.size)
            .field("hostname", &self.hostname)
            .field("ssh_public_keys_len", &self.ssh_public_keys.len())
            .field("join_primary", &self.join_primary)
            .field(
                "join_primary_code",
                &self.join_primary_code.as_ref().map(|_| Redacted),
            )
            .field("join_primary_ttl_seconds", &self.join_primary_ttl_seconds)
            .field("include_machine_key", &self.include_machine_key)
            .field(
                "enable_encrypted_data_volume",
                &self.enable_encrypted_data_volume,
            )
            .field("enable_backups", &self.enable_backups)
            .field("opensecond_version", &self.opensecond_version)
            .field("auto_delete_on_failure", &self.auto_delete_on_failure)
            .finish()
    }
}

impl Drop for CreateProvisionRunRequest {
    fn drop(&mut self) {
        self.api_token.zeroize();
        self.join_primary_code.zeroize();
    }
}

/// Non-secret summary of the spec used for a provisioning run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "non-secret summary mirrors the provisioning option flags"
)]
pub struct ProvisionSpecSummary {
    /// Target cloud provider.
    pub provider: ProvisionProvider,
    /// Region slug.
    pub region: String,
    /// Size slug.
    pub size: String,
    /// Hostname.
    pub hostname: String,
    /// Number of SSH public keys embedded in cloud-init.
    pub ssh_key_count: usize,
    /// Whether the server was configured to join an existing primary.
    pub join_primary: bool,
    /// Whether LUKS2 data volume encryption was enabled.
    pub enable_encrypted_data_volume: bool,
    /// Whether provider automatic backups were enabled.
    pub enable_backups: bool,
    /// Pinned OpenSecond release version, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opensecond_version: Option<String>,
    /// Whether automatic rollback deletion on failure was enabled.
    pub auto_delete_on_failure: bool,
}

/// One SSE progress event for a provisioning run (`event: provision`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvisionProgressEvent {
    /// Provisioning run identifier (`prov_...`).
    pub run_id: String,
    /// Zero-based sequence number within this run (monotonic).
    pub sequence: u32,
    /// Stage the run is in after this event.
    pub stage: ProvisionStage,
    /// Elapsed milliseconds since the run began.
    pub elapsed_ms: u64,
    /// Provider server id once created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// Assigned public IPv4 address once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<String>,
    /// Event payload.
    pub event: ProvisionProgressKind,
    /// When this event was emitted (RFC 3339 UTC timestamp).
    pub timestamp: String,
}

/// Snapshot of a provisioning run (`GET /api/provisioning/runs/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvisionRunSnapshot {
    /// Provisioning run identifier (`prov_...`).
    pub id: String,
    /// Non-secret spec summary (no API token, no SSH key material, no join code).
    pub spec: ProvisionSpecSummary,
    /// Current lifecycle stage.
    pub stage: ProvisionStage,
    /// Provider server id once created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// Assigned public IPv4 address once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<String>,
    /// Whether the created server has been destroyed (via rollback or explicit destroy).
    #[serde(default)]
    pub destroyed: bool,
    /// When the run started (RFC 3339 UTC timestamp).
    pub started_at: String,
    /// When the run last changed state (RFC 3339 UTC timestamp).
    pub updated_at: String,
    /// When the run reached a terminal stage (`ready` or `failed`), if finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// When the server was destroyed, if destroyed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destroyed_at: Option<String>,
    /// Redacted failure description when `stage` is `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Rollback outcome when `stage` is `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback: Option<ProvisionRollbackOutcome>,
    /// Metadata for the Wave 3A transfer ticket minted for this run, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_transfer: Option<MintedJoinTransfer>,
    /// Timeline of recorded progress events for this run.
    #[serde(default)]
    pub events: Vec<ProvisionProgressEvent>,
}

/// `GET /api/provisioning/runs`: list of non-secret provisioning run snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvisionRunsPage {
    /// Provisioning runs ordered newest-first.
    pub runs: Vec<ProvisionRunSnapshot>,
}

/// `POST /api/provisioning/runs/{id}/destroy`: cancel an active run or destroy a server.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct DestroyProvisionRunRequest {
    /// Provider API token; required when destroying a finished or kept server, optional when
    /// cancelling an in-progress run whose background task holds the token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::one_line_opt)))]
    pub api_token: Option<String>,
}

impl fmt::Debug for DestroyProvisionRunRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DestroyProvisionRunRequest")
            .field("api_token", &self.api_token.as_ref().map(|_| Redacted))
            .finish()
    }
}

impl Drop for DestroyProvisionRunRequest {
    fn drop(&mut self) {
        self.api_token.zeroize();
    }
}

/// `POST /api/provisioning/runs/{id}/destroy`: teardown result.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DestroyProvisionRunResponse {
    /// Provisioning run identifier.
    pub id: String,
    /// `true` once no server from this run remains running.
    pub destroyed: bool,
    /// `true` if an active in-progress run was cancelled as part of teardown.
    pub canceled: bool,
    /// Provider server id that was destroyed, if a server had been created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// Updated run snapshot.
    pub run: ProvisionRunSnapshot,
}

/// `DELETE /api/provisioning/runs/{id}`: run record removal result.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DeleteProvisionRunResponse {
    /// Deleted provisioning run identifier.
    pub id: String,
    /// Always `true`.
    pub deleted: bool,
    /// Server id destroyed prior to deleting the record, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destroyed_server_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_and_stage_wire_names_and_terminal_states() {
        assert_eq!(
            serde_json::to_string(&ProvisionProvider::DigitalOcean).unwrap(),
            "\"digital_ocean\""
        );
        assert_eq!(
            serde_json::to_string(&ProvisionProvider::Hetzner).unwrap(),
            "\"hetzner\""
        );
        assert_eq!(
            serde_json::to_string(&ProvisionProvider::GenericLinux).unwrap(),
            "\"generic_linux\""
        );
        assert_eq!(
            "digitalocean".parse::<ProvisionProvider>().unwrap(),
            ProvisionProvider::DigitalOcean
        );
        assert_eq!(
            "hetzner".parse::<ProvisionProvider>().unwrap(),
            ProvisionProvider::Hetzner
        );
        assert!(ProvisionStage::Ready.is_terminal());
        assert!(ProvisionStage::Failed.is_terminal());
        assert!(!ProvisionStage::Validating.is_terminal());
        assert!(!ProvisionStage::RollingBack.is_terminal());
        assert_eq!(
            serde_json::to_string(&ProvisionStage::WaitingForHealth).unwrap(),
            "\"waiting_for_health\""
        );
    }

    #[test]
    fn secret_bearing_provisioning_dtos_redact_secrets_in_debug() {
        let render_req = RenderProvisionRequest {
            provider: ProvisionProvider::GenericLinux,
            region: None,
            size: None,
            hostname: None,
            ssh_public_keys: Vec::new(),
            join_primary: false,
            join_primary_code: Some("oswt_secret_join_code_123".to_owned()),
            join_primary_ttl_seconds: None,
            include_machine_key: false,
            enable_encrypted_data_volume: false,
            enable_backups: false,
            opensecond_version: None,
            installer_url: None,
        };
        assert!(!format!("{render_req:?}").contains("oswt_secret_join_code_123"));

        let render_resp = RenderProvisionResponse {
            provider: ProvisionProvider::GenericLinux,
            cloud_init: Some("#cloud-config\noswt_secret_join_code_123".to_owned()),
            cloud_init_bytes: Some(40),
            install_command: Some("curl ... --join-primary 'oswt_secret_join_code_123'".to_owned()),
            open_tcp_ports: OPEN_TCP_PORTS.to_vec(),
            join_transfer: None,
        };
        assert!(!format!("{render_resp:?}").contains("oswt_secret_join_code_123"));

        let create_req = CreateProvisionRunRequest {
            provider: ProvisionProvider::Hetzner,
            api_token: "hcloud-secret-token-placeholder".to_owned(),
            region: "ash".to_owned(),
            size: "cpx21".to_owned(),
            hostname: "opensecond.example.com".to_owned(),
            ssh_public_keys: vec!["ssh-ed25519 AAAA ops@example.com".to_owned()],
            join_primary: false,
            join_primary_code: Some("oswt_secret_join_code_456".to_owned()),
            join_primary_ttl_seconds: None,
            include_machine_key: false,
            enable_encrypted_data_volume: true,
            enable_backups: false,
            opensecond_version: None,
            auto_delete_on_failure: Some(true),
        };
        let create_debug = format!("{create_req:?}");
        assert!(!create_debug.contains("hcloud-secret-token-placeholder"));
        assert!(!create_debug.contains("oswt_secret_join_code_456"));

        let destroy_req = DestroyProvisionRunRequest {
            api_token: Some("do-secret-token-placeholder".to_owned()),
        };
        assert!(!format!("{destroy_req:?}").contains("do-secret-token-placeholder"));
    }

    #[test]
    fn tagged_enums_roundtrip_with_expected_camel_case_fields() {
        let ev = ProvisionProgressEvent {
            run_id: "prov_123".to_owned(),
            sequence: 4,
            stage: ProvisionStage::Failed,
            elapsed_ms: 1500,
            server_id: Some("999".to_owned()),
            ipv4: None,
            event: ProvisionProgressKind::Failed {
                failed_stage: ProvisionStage::Bootstrapping,
                error: "timed out".to_owned(),
                rollback: ProvisionRollbackOutcome::Destroyed {
                    server_id: "999".to_owned(),
                },
            },
            timestamp: "2026-12-17T12:00:00Z".to_owned(),
        };
        let val = serde_json::to_value(&ev).unwrap();
        assert_eq!(val["event"]["kind"], "failed");
        assert_eq!(val["event"]["failedStage"], "bootstrapping");
        assert_eq!(val["event"]["rollback"]["outcome"], "destroyed");
        assert_eq!(val["event"]["rollback"]["serverId"], "999");
        let parsed: ProvisionProgressEvent = serde_json::from_value(val).unwrap();
        assert_eq!(parsed, ev);
    }
}
