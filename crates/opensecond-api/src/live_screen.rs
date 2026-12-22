//! Live-screen session and `Selkies` `WebRTC` signaling contracts (`/api/screen/sessions/*`).
//!
//! These wire types wrap `opensecond-screen`:
//!
//! - `GET    /api/screen/sessions`: list active and recently closed live-screen sessions.
//! - `POST   /api/screen/sessions`: open a session bound to a strict loopback/Unix display target
//!   and mint a single-use, short-lived `HMAC-SHA256` viewer token.
//! - `GET    /api/screen/sessions/{id}`: read one session snapshot.
//! - `POST   /api/screen/sessions/{id}/signal`: redeem a single-use viewer token on attach and
//!   exchange validated `Selkies` `WebRTC` signaling messages (`offer`, `answer`, `ice_candidate`,
//!   `viewport_resize`, `quality_profile`, `heartbeat`).
//! - `POST   /api/screen/sessions/{id}/takeover`: instantly grant the human owner input control,
//!   preempting any active agent controller.
//! - `POST   /api/screen/sessions/{id}/handback`: release owner control and restore the previously
//!   preempted controller when still attached and unexpired.
//! - `DELETE /api/screen/sessions/{id}`: close the session, revoke input control, and notify the
//!   VM sleep controller.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::time::Timestamp;

/// Transport label advertised for `Selkies` `WebRTC` sessions.
pub const LIVE_SCREEN_TRANSPORT: &str = "webrtc_selkies";

/// Authority level granted to a live-screen viewer token or attachment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ScreenAccessMode {
    /// Read-only viewing without input injection or viewport mutation.
    ViewOnly,
    /// Viewing plus eligibility to hold single-controller input authority.
    #[default]
    Interactive,
}

/// Lifecycle state of the local display sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ScreenSidecarState {
    /// Sidecar is stopped (zero attached viewers).
    Stopped,
    /// Sidecar is running (at least one attached viewer).
    Running,
    /// Session is permanently closed.
    Closed,
}

/// High-level input-control status rendered in desktop and mobile viewers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ScreenControlState {
    /// No viewer currently holds interactive input control.
    Observing,
    /// The human owner holds active input control.
    OwnerInControl,
    /// An automated agent holds active input control.
    AgentInControl,
}

/// Kind of principal holding a viewer lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ScreenPrincipalKind {
    /// Human account principal.
    Human,
    /// Automated agent principal.
    Agent,
}

/// Authenticated actor bound to a viewer token or session attachment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenPrincipalDto {
    /// Principal kind (`human` or `agent`).
    pub kind: ScreenPrincipalKind,
    /// Validated principal identifier.
    pub id: String,
}

/// Scoped claims carried inside a single-use viewer token.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenViewerTokenClaimsDto {
    /// Unique single-use token identifier (`jti`).
    pub token_id: String,
    /// Target cloud VM identifier.
    pub vm_id: String,
    /// Target live-screen session identifier.
    pub session_id: String,
    /// Bound viewer attachment identifier.
    pub viewer_id: String,
    /// Authenticated principal.
    pub principal: ScreenPrincipalDto,
    /// Granted viewer access mode.
    pub mode: ScreenAccessMode,
    /// Issuance timestamp (Unix seconds).
    pub issued_at: u64,
    /// Expiration timestamp (Unix seconds).
    pub expires_at: u64,
}

/// Signed single-use viewer token returned when opening a live-screen session.
///
/// The `mac` field is always redacted from `Debug` output.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SignedViewerTokenDto {
    /// Scoped token claims signed by `mac`.
    pub claims: ScreenViewerTokenClaimsDto,
    /// 64-character lowercase hex `HMAC-SHA256` authentication tag.
    pub mac: String,
}

impl fmt::Debug for SignedViewerTokenDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedViewerTokenDto")
            .field("claims", &self.claims)
            .field("mac", &"[REDACTED]")
            .finish()
    }
}

/// Video codec advertised or requested for `Selkies` streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ScreenVideoCodec {
    /// `H.264` (`AVC`).
    H264,
    /// `VP8`.
    Vp8,
    /// `VP9`.
    Vp9,
    /// `AV1`.
    Av1,
}

/// Control or lifecycle notice emitted during session transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ScreenControlNoticeKind {
    /// Input control granted to a viewer.
    ControlGranted,
    /// Input control revoked from a viewer.
    ControlRevoked,
    /// Human owner immediately preempted input control.
    OwnerPreempted,
    /// Controller voluntarily released input control.
    ControlReleased,
    /// Viewer is connected in read-only mode.
    ViewOnlyMode,
    /// Local display sidecar is starting.
    SidecarStarting,
    /// Local display sidecar stopped or went to sleep.
    SidecarSleeping,
    /// Session is closing.
    SessionClosing,
}

/// Structured session control or arbitration notice.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenControlNoticeDto {
    /// Notice classification.
    pub kind: ScreenControlNoticeKind,
    /// Optional associated viewer identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<String>,
    /// Optional associated principal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_principal: Option<ScreenPrincipalDto>,
    /// Optional human-readable explanation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Typed `Selkies` `WebRTC` signaling message on the HTTP wire.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ScreenSignalMessageDto {
    /// `WebRTC` `SDP` offer starting with `v=0`.
    Offer {
        /// Raw session description.
        sdp: String,
    },
    /// `WebRTC` `SDP` answer starting with `v=0`.
    Answer {
        /// Raw session description.
        sdp: String,
    },
    /// Trickle-`ICE` candidate payload.
    IceCandidate {
        /// Candidate string starting with `candidate:`.
        candidate: String,
        /// Optional media stream identifier.
        #[serde(rename = "sdpMid", default, skip_serializing_if = "Option::is_none")]
        sdp_mid: Option<String>,
        /// Optional media line index (`0..=32`).
        #[serde(
            rename = "sdpMlineIndex",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        sdp_mline_index: Option<u16>,
    },
    /// Virtual framebuffer resize request (requires active input control).
    ViewportResize {
        /// Target width (`640..=3840`).
        width: u16,
        /// Target height (`480..=2160`).
        height: u16,
        /// Scale factor percentage (`100..=400`).
        #[serde(rename = "scaleFactorPct")]
        scale_factor_pct: u16,
    },
    /// Video encoding quality profile request.
    QualityProfile {
        /// Preferred codec.
        codec: ScreenVideoCodec,
        /// Maximum frames per second (`1..=60`).
        #[serde(rename = "maxFps")]
        max_fps: u8,
        /// Minimum bitrate in kbps (`128..=50000`).
        #[serde(rename = "minBitrateKbps")]
        min_bitrate_kbps: u32,
        /// Maximum bitrate in kbps (`minBitrateKbps..=50000`).
        #[serde(rename = "maxBitrateKbps")]
        max_bitrate_kbps: u32,
        /// Keyframe interval in seconds (`1..=30`).
        #[serde(rename = "keyframeIntervalSecs")]
        keyframe_interval_secs: u16,
    },
    /// Control or arbitration notice (forbidden from `view_only` viewers).
    ControlNotice {
        /// Notice classification.
        kind: ScreenControlNoticeKind,
        /// Optional viewer identifier.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        controller: Option<String>,
        /// Optional principal.
        #[serde(
            rename = "controllerPrincipal",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        controller_principal: Option<ScreenPrincipalDto>,
        /// Optional explanation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Connection liveness heartbeat.
    Heartbeat {
        /// Sender Unix timestamp in seconds.
        #[serde(rename = "clientTs")]
        client_ts: u64,
        /// Optional measured RTT in milliseconds (`<= 60000`).
        #[serde(rename = "rttMs", default, skip_serializing_if = "Option::is_none")]
        rtt_ms: Option<u32>,
    },
}

/// Snapshot of one attached viewer inside a live-screen session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenAttachedViewerDto {
    /// Viewer identifier.
    pub viewer_id: String,
    /// Authenticated principal.
    pub principal: ScreenPrincipalDto,
    /// Granted authority level.
    pub mode: ScreenAccessMode,
    /// Attachment timestamp (Unix seconds).
    pub attached_at: u64,
    /// Lease expiration timestamp (Unix seconds).
    pub lease_expires_at: u64,
    /// Most recent heartbeat timestamp (Unix seconds).
    pub last_heartbeat_at: u64,
    /// Whether this viewer currently holds single-controller input authority.
    pub is_controller: bool,
}

/// Request body for `POST /api/screen/sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct CreateScreenSessionRequest {
    /// Target cloud VM identifier.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub vm_id: String,
    /// Optional viewer identifier for the minted single-use owner token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub viewer_id: Option<String>,
    /// Authority level granted to the minted token (defaults to `interactive`).
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub mode: ScreenAccessMode,
    /// Token lifetime in seconds (`1..=300`, defaults to `120`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub ttl_secs: Option<u64>,
    /// Explicit local display bind string (`127.0.0.1:8080` or `unix:///run/opensecond/...`) when
    /// the target VM is not registered with a display sidecar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub display_bind: Option<String>,
    /// Optional framebuffer width override (`640..=3840`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub width: Option<u16>,
    /// Optional framebuffer height override (`480..=2160`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub height: Option<u16>,
    /// Optional frame rate ceiling override (`1..=60`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub max_fps: Option<u8>,
    /// Whether `WebRTC` (`DTLS-SRTP`) is enabled (defaults to `true`).
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub enable_webrtc: bool,
    /// Maximum concurrent viewers (`1..=32`, defaults to `4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub max_concurrent_viewers: Option<usize>,
    /// Optional agent viewer attached immediately (for observing or testing instant owner takeover).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub attach_agent_viewer_id: Option<String>,
    /// Whether the optionally attached agent starts with active input control.
    #[serde(default)]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub agent_starts_in_control: bool,
}

/// Non-secret snapshot of one live-screen session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenSessionSnapshot {
    /// Session identifier.
    pub id: String,
    /// Target cloud VM identifier.
    pub vm_id: String,
    /// Human owner identifier empowered to preempt input control immediately.
    pub owner: String,
    /// Current local display sidecar state.
    pub sidecar_state: ScreenSidecarState,
    /// Validated local-only bind string (`127.0.0.1:8080` or `unix:///run/opensecond/...`).
    pub display_bind: String,
    /// Virtual framebuffer width in pixels.
    pub width: u16,
    /// Virtual framebuffer height in pixels.
    pub height: u16,
    /// Maximum encoded frame rate (`fps`).
    pub max_fps: u8,
    /// Whether `WebRTC` (`DTLS-SRTP`) is enabled.
    pub enable_webrtc: bool,
    /// High-level input control indicator (`observing`, `owner_in_control`, or `agent_in_control`).
    pub control_state: ScreenControlState,
    /// Viewer currently holding input control, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_controller: Option<String>,
    /// Principal currently holding input control, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_controller_principal: Option<ScreenPrincipalDto>,
    /// Viewer most recently preempted by the owner, if still eligible for handback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preempted_controller: Option<String>,
    /// Number of currently attached viewers.
    pub active_viewer_count: usize,
    /// Configured concurrency limit.
    pub max_concurrent_viewers: usize,
    /// Attached viewers ordered by identifier.
    pub viewers: Vec<ScreenAttachedViewerDto>,
    /// Session creation timestamp (RFC 3339).
    pub created_at: Timestamp,
    /// Last update timestamp (RFC 3339).
    pub updated_at: Timestamp,
}

/// Response for `POST /api/screen/sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CreateScreenSessionResponse {
    /// Created session snapshot.
    pub session: ScreenSessionSnapshot,
    /// Single-use, short-lived `HMAC-SHA256` viewer token bound to this session.
    pub viewer_token: SignedViewerTokenDto,
    /// Signaling endpoint path (`/api/screen/sessions/{id}/signal`).
    pub signaling_endpoint: String,
    /// Media transport identifier (`webrtc_selkies`).
    pub transport: String,
}

/// Response for `GET /api/screen/sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenSessionsPage {
    /// Live-screen sessions ordered by identifier.
    pub sessions: Vec<ScreenSessionSnapshot>,
}

/// Request body for `POST /api/screen/sessions/{id}/signal`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ScreenSignalRequest {
    /// Originating viewer identifier.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub viewer_id: String,
    /// Single-use viewer token redeemed on first attach (replays are rejected with 409).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub viewer_token: Option<SignedViewerTokenDto>,
    /// Strictly increasing per-viewer sequence number.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub seq: u64,
    /// Optional sender Unix timestamp in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub sent_at: Option<u64>,
    /// Typed `Selkies` signaling payload.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub message: ScreenSignalMessageDto,
}

/// Response for `POST /api/screen/sessions/{id}/signal`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenSignalResponse {
    /// Whether the signaling message passed validation and session policy.
    pub accepted: bool,
    /// Accepted sequence number.
    pub seq: u64,
    /// Whether a single-use viewer token was redeemed during this call.
    pub token_redeemed: bool,
    /// Updated session snapshot.
    pub session: ScreenSessionSnapshot,
    /// Optional synchronous `Selkies` signaling reply (for example an `SDP` `answer` to an `offer`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<ScreenSignalMessageDto>,
    /// Control or sidecar notices emitted during this call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<ScreenControlNoticeDto>,
}

/// Request body for `POST /api/screen/sessions/{id}/takeover` and `/handback`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ScreenControlActionRequest {
    /// Human owner viewer identifier requesting takeover or handback.
    #[cfg_attr(feature = "validate", garde(length(min = 1, max = 128)))]
    pub viewer_id: String,
    /// Optional single-use viewer token redeemed before applying the action if unattached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub viewer_token: Option<SignedViewerTokenDto>,
}

/// Response for `POST /api/screen/sessions/{id}/takeover` and `/handback`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScreenControlActionResponse {
    /// Updated session snapshot.
    pub session: ScreenSessionSnapshot,
    /// Control arbitration notices emitted by `ScreenSessionMachine`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<ScreenControlNoticeDto>,
}

/// Response for `DELETE /api/screen/sessions/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CloseScreenSessionResponse {
    /// Closed session identifier.
    pub id: String,
    /// Whether the session is now closed.
    pub closed: bool,
    /// Final session snapshot.
    pub session: ScreenSessionSnapshot,
    /// Notices emitted while closing the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<ScreenControlNoticeDto>,
}

/// Compact live-screen session line carried inside `GET /api/state`'s additive `liveScreen` field.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveScreenSessionBrief {
    /// Session identifier.
    pub id: String,
    /// Target cloud VM identifier.
    pub vm_id: String,
    /// Sidecar state.
    pub sidecar_state: ScreenSidecarState,
    /// High-level input control state.
    pub control_state: ScreenControlState,
    /// Currently attached viewer count.
    pub active_viewer_count: usize,
    /// Last update timestamp (RFC 3339).
    pub updated_at: Timestamp,
}

/// Additive summary of open live-screen sessions carried optionally on `GET /api/state`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LiveScreenStateSummary {
    /// Count of non-closed live-screen sessions.
    pub active_sessions: u32,
    /// Total attached viewers across open sessions.
    pub total_viewers: u32,
    /// Sessions where the human owner holds active input control.
    pub owner_in_control_count: u32,
    /// Compact session entries for display without extra polling.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<LiveScreenSessionBrief>,
}

const fn default_true() -> bool {
    true
}
