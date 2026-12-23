//! Live-screen session service backed by `opensecond-screen`.
//!
//! Mints single-use, short-lived `HMAC-SHA256` viewer tokens via [`HmacSha256Auth`], enforces
//! replay protection via [`TokenRegistry`], validates loopback/Unix display targets via
//! [`DisplayEndpointConfig`], validates `Selkies` `WebRTC` signaling messages via
//! [`SignalEnvelope`], enforces instant owner preemption via [`ScreenSessionMachine`], and
//! composes active viewer count changes with [`CloudVmService`]'s `VmSleepMachine`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use opensecond_api::live_screen::{
    CloseScreenSessionResponse, CreateScreenSessionRequest, CreateScreenSessionResponse,
    LIVE_SCREEN_TRANSPORT, LiveScreenSessionBrief, LiveScreenStateSummary, ScreenAccessMode,
    ScreenAttachedViewerDto, ScreenControlActionRequest, ScreenControlActionResponse,
    ScreenControlNoticeDto, ScreenControlNoticeKind, ScreenControlState, ScreenPrincipalDto,
    ScreenPrincipalKind, ScreenSessionSnapshot, ScreenSessionsPage, ScreenSidecarState,
    ScreenSignalMessageDto, ScreenSignalRequest, ScreenSignalResponse, ScreenVideoCodec,
    ScreenViewerTokenClaimsDto, SignedViewerTokenDto,
};
use opensecond_api::paths;
use opensecond_api::time::Timestamp as ApiTimestamp;
use opensecond_core::live_screen::{
    AccessMode, ControlNoticeKind, ControlNoticePayload, DisplayEndpointConfig, ExpectedTokenScope,
    HeartbeatPayload, HmacSha256Auth, IceCandidatePayload, Principal, QualityProfilePayload,
    ScreenCommand, ScreenSessionConfig, ScreenSessionMachine, SdpPayload, SessionError, SessionId,
    SidecarBind, SidecarState, SignalEnvelope, SignalMessage, SignedViewerToken, SigningKey,
    TokenError, TokenId, TokenMac, TokenPolicy, TokenRegistry, VideoCodec, ViewerId, ViewerLease,
    ViewerTokenClaims, ViewportResizePayload, VmId, default_owner_id,
};
use opensecond_core::{Clock as CoreClock, RandomSource};

use crate::services::cloud_vm::CloudVmService;

const DEFAULT_TOKEN_TTL_SECS: u64 = 120;
const DEFAULT_LOOPBACK_PORT: u16 = 8080;

/// Errors raised by [`LiveScreenService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LiveScreenError {
    /// Invalid identifier, bind target, signaling payload, or sequence regression.
    #[error("{0}")]
    BadRequest(String),
    /// Invalid, expired, revoked, or out-of-scope viewer token.
    #[error("{0}")]
    Unauthorized(String),
    /// Caller lacks owner authority or interactive mode.
    #[error("{0}")]
    Forbidden(String),
    /// Live-screen session does not exist.
    #[error("live-screen session not found")]
    NotFound,
    /// Replayed token, closed session, viewer contention, or max viewers reached.
    #[error("{0}")]
    Conflict(String),
    /// Randomness or internal fault.
    #[error("{0}")]
    Internal(String),
}

#[derive(Debug)]
struct ManagedSession {
    machine: ScreenSessionMachine,
    last_seq_by_viewer: BTreeMap<ViewerId, (u64, u64)>,
    created_at: String,
    updated_at: String,
}

#[derive(Debug)]
struct ScreenState {
    auth: Option<HmacSha256Auth>,
    last_ts: u64,
    registry: TokenRegistry,
    sessions: BTreeMap<SessionId, ManagedSession>,
}

/// Manages `ScreenSessionMachine` instances and single-use `HMAC-SHA256` viewer tokens.
#[derive(Clone, Debug)]
pub struct LiveScreenService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    policy: TokenPolicy,
    cloud_vm: CloudVmService,
    clock: Arc<dyn CoreClock>,
    random: Arc<dyn RandomSource>,
    state: Mutex<ScreenState>,
    versioner: std::sync::OnceLock<crate::services::state_version::StateVersioner>,
}

impl LiveScreenService {
    /// Creates a live-screen service that lazily generates a 256-bit `HMAC-SHA256` signing key
    /// from `random` on first use. Fails closed if the random source cannot supply 32 bytes.
    #[must_use]
    pub fn new(
        cloud_vm: CloudVmService,
        clock: Arc<dyn CoreClock>,
        random: Arc<dyn RandomSource>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                policy: TokenPolicy::default(),
                cloud_vm,
                clock,
                random,
                state: Mutex::new(ScreenState {
                    auth: None,
                    last_ts: 0,
                    registry: TokenRegistry::with_default_policy(),
                    sessions: BTreeMap::new(),
                }),
                versioner: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Creates a live-screen service with an explicit validated [`SigningKey`].
    #[must_use]
    pub fn with_signing_key(
        key: SigningKey,
        cloud_vm: CloudVmService,
        clock: Arc<dyn CoreClock>,
        random: Arc<dyn RandomSource>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                policy: TokenPolicy::default(),
                cloud_vm,
                clock,
                random,
                state: Mutex::new(ScreenState {
                    auth: Some(HmacSha256Auth::new(key)),
                    last_ts: 0,
                    registry: TokenRegistry::with_default_policy(),
                    sessions: BTreeMap::new(),
                }),
                versioner: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// live-screen session mutations.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.inner.versioner.set(versioner));
    }

    /// Whether any non-closed live-screen session currently exists.
    #[must_use]
    pub fn has_active_sessions(&self) -> bool {
        self.lock()
            .sessions
            .values()
            .any(|managed| managed.machine.sidecar_state() != SidecarState::Closed)
    }

    fn bump_version(&self) {
        if let Some(versioner) = self.inner.versioner.get() {
            versioner.bump_global();
        }
    }

    fn ensure_auth(&self, guard: &mut ScreenState) -> Result<HmacSha256Auth, LiveScreenError> {
        if let Some(ref auth) = guard.auth {
            return Ok(auth.clone());
        }
        let mut key_bytes = [0_u8; 32];
        self.inner
            .random
            .fill(&mut key_bytes)
            .map_err(|err| LiveScreenError::Internal(err.to_string()))?;
        let key =
            SigningKey::new(key_bytes).map_err(|err| LiveScreenError::Internal(err.to_string()))?;
        let auth = HmacSha256Auth::new(key);
        guard.auth = Some(auth.clone());
        Ok(auth)
    }

    fn lock(&self) -> MutexGuard<'_, ScreenState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn now_unix_secs(&self, guard: &mut ScreenState) -> u64 {
        let secs = u64::try_from(self.inner.clock.now().as_second().max(0)).unwrap_or(0);
        let monotonic = secs.max(guard.last_ts);
        guard.last_ts = monotonic;
        monotonic
    }

    fn random_id(&self, prefix: &str) -> Result<String, LiveScreenError> {
        let mut buf = [0_u8; 8];
        self.inner
            .random
            .fill(&mut buf)
            .map_err(|err| LiveScreenError::Internal(err.to_string()))?;
        Ok(format!("{prefix}-{}", hex_lower(&buf)))
    }

    async fn resolve_endpoint(
        &self,
        req: &CreateScreenSessionRequest,
    ) -> Result<DisplayEndpointConfig, LiveScreenError> {
        let base = if let Some(ref raw_bind) = req.display_bind {
            let bind = SidecarBind::parse_bind_string(raw_bind)
                .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?;
            DisplayEndpointConfig {
                bind,
                width: opensecond_screen::DEFAULT_DISPLAY_WIDTH,
                height: opensecond_screen::DEFAULT_DISPLAY_HEIGHT,
                max_fps: opensecond_screen::DEFAULT_DISPLAY_MAX_FPS,
                enable_webrtc: req.enable_webrtc,
                auth_mode: opensecond_screen::SidecarAuthMode::EphemeralRelayToken,
            }
        } else if let Some(vm_endpoint) = self
            .inner
            .cloud_vm
            .display_endpoint_for(&req.vm_id)
            .await
            .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?
        {
            vm_endpoint
        } else {
            DisplayEndpointConfig::loopback_tcp(DEFAULT_LOOPBACK_PORT)
                .with_webrtc(req.enable_webrtc)
        };

        let endpoint = DisplayEndpointConfig {
            width: req.width.unwrap_or(base.width),
            height: req.height.unwrap_or(base.height),
            max_fps: req.max_fps.unwrap_or(base.max_fps),
            enable_webrtc: req.enable_webrtc,
            ..base
        };
        endpoint
            .validate()
            .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?;
        Ok(endpoint)
    }

    /// Opens a live-screen session and mints a single-use `HMAC-SHA256` viewer token.
    ///
    /// # Errors
    ///
    /// [`LiveScreenError::BadRequest`] on invalid identifiers, endpoints, or TTL bounds;
    /// [`LiveScreenError::Internal`] on randomness failure.
    #[expect(
        clippy::too_many_lines,
        reason = "orchestrates endpoint validation, token minting, optional agent attachment, and VM viewer sync under one lock cycle"
    )]
    pub async fn create_session(
        &self,
        req: CreateScreenSessionRequest,
    ) -> Result<CreateScreenSessionResponse, LiveScreenError> {
        let vm_id = VmId::new(&req.vm_id)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid vmId: {err}")))?;
        let endpoint = self.resolve_endpoint(&req).await?;
        let session_id = SessionId::new(self.random_id("scr")?)
            .map_err(|err| LiveScreenError::Internal(err.to_string()))?;
        let viewer_id_raw = match req.viewer_id {
            Some(ref id) => id.clone(),
            None => self.random_id("owner")?,
        };
        let viewer_id = ViewerId::new(viewer_id_raw)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid viewerId: {err}")))?;
        let token_id = TokenId::new(self.random_id("tok")?)
            .map_err(|err| LiveScreenError::Internal(err.to_string()))?;
        let owner = default_owner_id();

        let mut cfg =
            ScreenSessionConfig::new(vm_id.clone(), session_id.clone(), owner.clone(), endpoint);
        if let Some(max) = req.max_concurrent_viewers {
            cfg = cfg.with_max_concurrent_viewers(max);
        }
        let mut machine = ScreenSessionMachine::new(cfg)
            .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?;

        let now_str = self.inner.clock.now().to_string();
        let ttl_secs = req.ttl_secs.unwrap_or(DEFAULT_TOKEN_TTL_SECS);
        let agent_viewer_id = req
            .attach_agent_viewer_id
            .as_deref()
            .map(ViewerId::new)
            .transpose()
            .map_err(|err| {
                LiveScreenError::BadRequest(format!("invalid attachAgentViewerId: {err}"))
            })?;
        let agent_tok_id = agent_viewer_id
            .as_ref()
            .map(|_| self.random_id("atok"))
            .transpose()?
            .map(TokenId::new)
            .transpose()
            .map_err(|err| LiveScreenError::Internal(err.to_string()))?;

        let (response, agent_delta) = {
            let mut guard = self.lock();
            let now = self.now_unix_secs(&mut guard);
            let expires_at = now.saturating_add(ttl_secs);
            let claims = ViewerTokenClaims {
                token_id,
                vm_id: vm_id.clone(),
                session_id: session_id.clone(),
                viewer_id,
                principal: Principal::Human(owner),
                mode: access_mode_from_api(req.mode),
                issued_at: now,
                expires_at,
            };
            let auth = self.ensure_auth(&mut guard)?;
            let signed = auth
                .issue(claims, &self.inner.policy)
                .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?;

            let mut delta = None;
            if let (Some(agent_vid), Some(tok_id)) = (agent_viewer_id, agent_tok_id) {
                let before = machine.active_viewer_count();
                let agent_principal = Principal::agent("assistant")
                    .map_err(|err| LiveScreenError::Internal(err.to_string()))?;
                let lease = ViewerLease {
                    token_id: tok_id,
                    vm_id: vm_id.clone(),
                    session_id: session_id.clone(),
                    viewer_id: agent_vid.clone(),
                    principal: agent_principal,
                    mode: AccessMode::Interactive,
                    issued_at: now,
                    redeemed_at: now,
                    expires_at: now.saturating_add(ttl_secs.max(60)),
                };
                machine
                    .attach_viewer(lease, now)
                    .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?;
                if req.agent_starts_in_control {
                    machine
                        .request_control(&agent_vid, now)
                        .map_err(|err| LiveScreenError::Conflict(err.to_string()))?;
                }
                let after = machine.active_viewer_count();
                if after != before {
                    delta = Some((vm_id.as_str().to_owned(), before, after));
                }
            }

            let session = to_snapshot(&machine, &now_str, &now_str);
            let signaling_endpoint = paths::screen_session_signal(session_id.as_str());
            guard.sessions.insert(
                session_id,
                ManagedSession {
                    machine,
                    last_seq_by_viewer: BTreeMap::new(),
                    created_at: now_str.clone(),
                    updated_at: now_str,
                },
            );
            (
                CreateScreenSessionResponse {
                    session,
                    viewer_token: signed_token_to_api(&signed),
                    signaling_endpoint,
                    transport: LIVE_SCREEN_TRANSPORT.to_owned(),
                },
                delta,
            )
        };

        if let Some((vm, before, after)) = agent_delta
            && let Err(err) = self
                .inner
                .cloud_vm
                .sync_viewer_delta(&vm, before, after)
                .await
        {
            tracing::debug!(vm_id = %vm, %err, "cloud VM viewer sync skipped after session create");
        }
        self.bump_version();
        Ok(response)
    }

    fn expire_all(guard: &mut ScreenState, now: u64) -> Vec<(String, usize, usize)> {
        let mut deltas = Vec::new();
        for managed in guard.sessions.values_mut() {
            let before = managed.machine.active_viewer_count();
            if managed.machine.expire_leases(now).is_ok() {
                let after = managed.machine.active_viewer_count();
                if after != before {
                    deltas.push((
                        managed.machine.config().vm_id.as_str().to_owned(),
                        before,
                        after,
                    ));
                }
            }
        }
        deltas
    }

    async fn sync_deltas(&self, deltas: Vec<(String, usize, usize)>) {
        if !deltas.is_empty() {
            self.bump_version();
        }
        for (vm_id, before, after) in deltas {
            if let Err(err) = self
                .inner
                .cloud_vm
                .sync_viewer_delta(&vm_id, before, after)
                .await
            {
                tracing::debug!(%vm_id, %err, "cloud VM viewer sync skipped");
            }
        }
    }

    /// Lists all tracked live-screen sessions after expiring stale leases.
    pub async fn list(&self) -> ScreenSessionsPage {
        let (page, deltas) = {
            let mut guard = self.lock();
            let now = self.now_unix_secs(&mut guard);
            let deltas = Self::expire_all(&mut guard, now);
            let sessions = guard
                .sessions
                .values()
                .map(|managed| {
                    to_snapshot(&managed.machine, &managed.created_at, &managed.updated_at)
                })
                .collect();
            (ScreenSessionsPage { sessions }, deltas)
        };
        self.sync_deltas(deltas).await;
        page
    }

    /// Returns a compact summary of open live-screen sessions for `GET /api/state`, or `None`
    /// when no non-closed sessions exist.
    pub async fn state_summary(&self) -> Option<LiveScreenStateSummary> {
        let (summary, deltas) = {
            let mut guard = self.lock();
            let now = self.now_unix_secs(&mut guard);
            let deltas = Self::expire_all(&mut guard, now);
            let mut sessions = Vec::new();
            let mut total_viewers = 0_u32;
            let mut owner_in_control_count = 0_u32;
            for managed in guard.sessions.values() {
                if managed.machine.sidecar_state() == SidecarState::Closed {
                    continue;
                }
                let count = managed.machine.active_viewer_count();
                let control_state = compute_control_state(&managed.machine);
                if control_state == ScreenControlState::OwnerInControl {
                    owner_in_control_count = owner_in_control_count.saturating_add(1);
                }
                total_viewers =
                    total_viewers.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
                sessions.push(LiveScreenSessionBrief {
                    id: managed.machine.config().session_id.as_str().to_owned(),
                    vm_id: managed.machine.config().vm_id.as_str().to_owned(),
                    sidecar_state: sidecar_state_to_api(managed.machine.sidecar_state()),
                    control_state,
                    active_viewer_count: count,
                    updated_at: ApiTimestamp::from(managed.updated_at.clone()),
                });
            }
            let summary = (!sessions.is_empty()).then(|| LiveScreenStateSummary {
                active_sessions: u32::try_from(sessions.len()).unwrap_or(u32::MAX),
                total_viewers,
                owner_in_control_count,
                sessions,
            });
            (summary, deltas)
        };
        self.sync_deltas(deltas).await;
        summary
    }

    /// Reads one live-screen session snapshot.
    ///
    /// # Errors
    ///
    /// [`LiveScreenError::BadRequest`] on malformed ID or [`LiveScreenError::NotFound`].
    pub async fn get(&self, id: &str) -> Result<ScreenSessionSnapshot, LiveScreenError> {
        let session_id = SessionId::new(id)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid session id: {err}")))?;
        let (snapshot, deltas) = {
            let mut guard = self.lock();
            let now = self.now_unix_secs(&mut guard);
            let deltas = Self::expire_all(&mut guard, now);
            let managed = guard
                .sessions
                .get(&session_id)
                .ok_or(LiveScreenError::NotFound)?;
            (
                to_snapshot(&managed.machine, &managed.created_at, &managed.updated_at),
                deltas,
            )
        };
        self.sync_deltas(deltas).await;
        Ok(snapshot)
    }

    /// Redeems an optional single-use viewer token and validates a `Selkies` signaling message.
    ///
    /// # Errors
    ///
    /// Returns [`LiveScreenError`] mapped from `opensecond-screen` errors: `400` for invalid
    /// signaling/sequence/IDs, `401` for invalid/expired/scope-mismatched tokens, `403` for
    /// forbidden mode actions, `404` when session is missing, and `409` for replayed tokens or
    /// closed sessions.
    #[expect(
        clippy::too_many_lines,
        reason = "validates signaling bounds, sequence, single-use token redemption, and VM sync atomically"
    )]
    pub async fn signal(
        &self,
        id: &str,
        req: ScreenSignalRequest,
    ) -> Result<ScreenSignalResponse, LiveScreenError> {
        let session_id = SessionId::new(id)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid session id: {err}")))?;
        let viewer_id = ViewerId::new(&req.viewer_id)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid viewerId: {err}")))?;
        let encoded_len = serde_json::to_vec(&req.message)
            .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?
            .len();
        SignalEnvelope::validate_encoded_size(encoded_len)
            .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?;
        let message = signal_from_api(&req.message)?;

        let (response, deltas) = {
            let mut guard = self.lock();
            let now = self.now_unix_secs(&mut guard);
            let mut deltas = Self::expire_all(&mut guard, now);

            let (vm_id, before_count) = {
                let managed = guard
                    .sessions
                    .get(&session_id)
                    .ok_or(LiveScreenError::NotFound)?;
                if managed.machine.sidecar_state() == SidecarState::Closed {
                    return Err(LiveScreenError::Conflict(
                        "screen session is closed".to_owned(),
                    ));
                }
                (
                    managed.machine.config().vm_id.clone(),
                    managed.machine.active_viewer_count(),
                )
            };

            let envelope = SignalEnvelope {
                session_id: session_id.clone(),
                viewer_id: viewer_id.clone(),
                seq: req.seq,
                sent_at: req.sent_at.unwrap_or(now),
                message: message.clone(),
            };
            {
                let managed = guard
                    .sessions
                    .get(&session_id)
                    .ok_or(LiveScreenError::NotFound)?;
                let prev = managed.last_seq_by_viewer.get(&viewer_id).copied();
                envelope
                    .validate_sequence(prev.map(|(s, _)| s), prev.map(|(_, t)| t))
                    .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?;
            }

            // Redeem single-use token BEFORE mutating session state so invalid/replayed tokens
            // fail cleanly without altering viewer counts or sequence state.
            let mut redeemed_lease = None;
            if let Some(ref raw_tok) = req.viewer_token {
                let signed = signed_token_from_api(raw_tok)?;
                let scope = ExpectedTokenScope {
                    vm_id: vm_id.clone(),
                    session_id: session_id.clone(),
                    required_mode: AccessMode::ViewOnly,
                    expected_viewer_id: Some(viewer_id.clone()),
                };
                let auth = self.ensure_auth(&mut guard)?;
                let lease = guard
                    .registry
                    .redeem(&signed, &scope, &auth, now)
                    .map_err(|err| map_token_error(&err))?;
                redeemed_lease = Some(lease);
            }

            let managed = guard
                .sessions
                .get_mut(&session_id)
                .ok_or(LiveScreenError::NotFound)?;
            let mut notices = Vec::new();
            let token_redeemed = if let Some(lease) = redeemed_lease {
                let cmds = managed
                    .machine
                    .attach_viewer(lease, now)
                    .map_err(|err| map_session_error(&err))?;
                notices.extend(commands_to_notices(&cmds));
                true
            } else {
                false
            };

            managed
                .machine
                .record_signal(&viewer_id, &message, now)
                .map_err(|err| map_session_error(&err))?;
            managed
                .last_seq_by_viewer
                .insert(viewer_id, (envelope.seq, envelope.sent_at));
            managed.updated_at = self.inner.clock.now().to_string();

            let after_count = managed.machine.active_viewer_count();
            if after_count != before_count {
                deltas.push((vm_id.as_str().to_owned(), before_count, after_count));
            }

            let reply = build_signal_reply(
                &message,
                &managed.machine.config().endpoint.bind.as_bind_string(),
            );
            let res = ScreenSignalResponse {
                accepted: true,
                seq: req.seq,
                token_redeemed,
                session: to_snapshot(&managed.machine, &managed.created_at, &managed.updated_at),
                reply,
                notices,
            };
            (res, deltas)
        };
        self.sync_deltas(deltas).await;
        self.bump_version();
        Ok(response)
    }

    /// Instantly grants the human owner input control, preempting any active agent controller.
    ///
    /// # Errors
    ///
    /// [`LiveScreenError`] mapped from `opensecond-screen` token/session rules.
    pub async fn takeover(
        &self,
        id: &str,
        req: ScreenControlActionRequest,
    ) -> Result<ScreenControlActionResponse, LiveScreenError> {
        self.apply_control_action(id, req, true).await
    }

    /// Releases human-owner input control and restores the previously preempted controller when
    /// still attached and unexpired.
    ///
    /// # Errors
    ///
    /// [`LiveScreenError`] mapped from `opensecond-screen` token/session rules.
    pub async fn handback(
        &self,
        id: &str,
        req: ScreenControlActionRequest,
    ) -> Result<ScreenControlActionResponse, LiveScreenError> {
        self.apply_control_action(id, req, false).await
    }

    async fn apply_control_action(
        &self,
        id: &str,
        req: ScreenControlActionRequest,
        is_takeover: bool,
    ) -> Result<ScreenControlActionResponse, LiveScreenError> {
        let session_id = SessionId::new(id)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid session id: {err}")))?;
        let viewer_id = ViewerId::new(&req.viewer_id)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid viewerId: {err}")))?;

        let (response, deltas) = {
            let mut guard = self.lock();
            let now = self.now_unix_secs(&mut guard);
            let mut deltas = Self::expire_all(&mut guard, now);

            let (vm_id, before_count, already_attached) = {
                let managed = guard
                    .sessions
                    .get(&session_id)
                    .ok_or(LiveScreenError::NotFound)?;
                if managed.machine.sidecar_state() == SidecarState::Closed {
                    return Err(LiveScreenError::Conflict(
                        "screen session is closed".to_owned(),
                    ));
                }
                (
                    managed.machine.config().vm_id.clone(),
                    managed.machine.active_viewer_count(),
                    managed.machine.viewer(&viewer_id).is_some(),
                )
            };

            let redeemed_lease = if !already_attached && let Some(ref raw_tok) = req.viewer_token {
                let signed = signed_token_from_api(raw_tok)?;
                let scope = ExpectedTokenScope {
                    vm_id: vm_id.clone(),
                    session_id: session_id.clone(),
                    required_mode: AccessMode::Interactive,
                    expected_viewer_id: Some(viewer_id.clone()),
                };
                let auth = self.ensure_auth(&mut guard)?;
                Some(
                    guard
                        .registry
                        .redeem(&signed, &scope, &auth, now)
                        .map_err(|err| map_token_error(&err))?,
                )
            } else {
                None
            };

            let managed = guard
                .sessions
                .get_mut(&session_id)
                .ok_or(LiveScreenError::NotFound)?;
            let mut notices = Vec::new();
            if let Some(lease) = redeemed_lease {
                let cmds = managed
                    .machine
                    .attach_viewer(lease, now)
                    .map_err(|err| map_session_error(&err))?;
                notices.extend(commands_to_notices(&cmds));
            }
            let cmds = if is_takeover {
                managed.machine.owner_take_control(&viewer_id, now)
            } else {
                managed.machine.release_control_back(&viewer_id, now)
            }
            .map_err(|err| map_session_error(&err))?;
            notices.extend(commands_to_notices(&cmds));
            managed.updated_at = self.inner.clock.now().to_string();

            let after_count = managed.machine.active_viewer_count();
            if after_count != before_count {
                deltas.push((vm_id.as_str().to_owned(), before_count, after_count));
            }
            let res = ScreenControlActionResponse {
                session: to_snapshot(&managed.machine, &managed.created_at, &managed.updated_at),
                notices,
            };
            (res, deltas)
        };
        self.sync_deltas(deltas).await;
        self.bump_version();
        Ok(response)
    }

    /// Closes a live-screen session, revoking input control and detaching all viewers.
    ///
    /// # Errors
    ///
    /// [`LiveScreenError::BadRequest`] on malformed ID or [`LiveScreenError::NotFound`].
    pub async fn close(&self, id: &str) -> Result<CloseScreenSessionResponse, LiveScreenError> {
        let session_id = SessionId::new(id)
            .map_err(|err| LiveScreenError::BadRequest(format!("invalid session id: {err}")))?;
        let (response, deltas) = {
            let mut guard = self.lock();
            let now = self.now_unix_secs(&mut guard);
            let mut deltas = Self::expire_all(&mut guard, now);
            let managed = guard
                .sessions
                .get_mut(&session_id)
                .ok_or(LiveScreenError::NotFound)?;
            let vm_id = managed.machine.config().vm_id.as_str().to_owned();
            let before = managed.machine.active_viewer_count();
            let cmds = managed
                .machine
                .close(now)
                .map_err(|err| map_session_error(&err))?;
            let after = managed.machine.active_viewer_count();
            if after != before {
                deltas.push((vm_id, before, after));
            }
            managed.updated_at = self.inner.clock.now().to_string();
            let res = CloseScreenSessionResponse {
                id: session_id.as_str().to_owned(),
                closed: true,
                session: to_snapshot(&managed.machine, &managed.created_at, &managed.updated_at),
                notices: commands_to_notices(&cmds),
            };
            (res, deltas)
        };
        self.sync_deltas(deltas).await;
        self.bump_version();
        Ok(response)
    }
}

fn build_signal_reply(message: &SignalMessage, bind: &str) -> Option<ScreenSignalMessageDto> {
    match message {
        SignalMessage::Offer(_) => {
            let sdp = format!(
                "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=opensecond-selkies\r\na=extmap-allow-mixed\r\n# sidecar={bind}\r\n"
            );
            Some(ScreenSignalMessageDto::Answer { sdp })
        }
        _ => None,
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn map_token_error(err: &TokenError) -> LiveScreenError {
    match err {
        TokenError::Replayed { .. } | TokenError::RegistryCapacityExceeded { .. } => {
            LiveScreenError::Conflict(err.to_string())
        }
        TokenError::InvalidPolicy { .. } | TokenError::ClockRegression { .. } => {
            LiveScreenError::BadRequest(err.to_string())
        }
        _ => LiveScreenError::Unauthorized(err.to_string()),
    }
}

fn map_session_error(err: &SessionError) -> LiveScreenError {
    match err {
        SessionError::Token(tok) => map_token_error(tok),
        SessionError::OwnerMismatch { .. } | SessionError::InteractiveModeRequired { .. } => {
            LiveScreenError::Forbidden(err.to_string())
        }
        SessionError::SessionClosed
        | SessionError::MaxViewersReached { .. }
        | SessionError::ViewerAlreadyAttached { .. }
        | SessionError::ViewerNotAttached { .. }
        | SessionError::ControlHeldByOwner { .. }
        | SessionError::ControlHeldByOther { .. }
        | SessionError::NotController { .. } => LiveScreenError::Conflict(err.to_string()),
        _ => LiveScreenError::BadRequest(err.to_string()),
    }
}

const fn access_mode_from_api(mode: ScreenAccessMode) -> AccessMode {
    match mode {
        ScreenAccessMode::ViewOnly => AccessMode::ViewOnly,
        ScreenAccessMode::Interactive => AccessMode::Interactive,
    }
}

const fn access_mode_to_api(mode: AccessMode) -> ScreenAccessMode {
    match mode {
        AccessMode::ViewOnly => ScreenAccessMode::ViewOnly,
        AccessMode::Interactive => ScreenAccessMode::Interactive,
    }
}

const fn sidecar_state_to_api(state: SidecarState) -> ScreenSidecarState {
    match state {
        SidecarState::Stopped => ScreenSidecarState::Stopped,
        SidecarState::Running => ScreenSidecarState::Running,
        SidecarState::Closed => ScreenSidecarState::Closed,
    }
}

fn principal_to_api(principal: &Principal) -> ScreenPrincipalDto {
    match principal {
        Principal::Human(id) => ScreenPrincipalDto {
            kind: ScreenPrincipalKind::Human,
            id: id.as_str().to_owned(),
        },
        Principal::Agent(id) => ScreenPrincipalDto {
            kind: ScreenPrincipalKind::Agent,
            id: id.as_str().to_owned(),
        },
    }
}

fn principal_from_api(principal: &ScreenPrincipalDto) -> Result<Principal, LiveScreenError> {
    match principal.kind {
        ScreenPrincipalKind::Human => Principal::human(&principal.id),
        ScreenPrincipalKind::Agent => Principal::agent(&principal.id),
    }
    .map_err(|err| LiveScreenError::BadRequest(format!("invalid principal: {err}")))
}

fn signed_token_to_api(token: &SignedViewerToken) -> SignedViewerTokenDto {
    SignedViewerTokenDto {
        claims: ScreenViewerTokenClaimsDto {
            token_id: token.claims.token_id.as_str().to_owned(),
            vm_id: token.claims.vm_id.as_str().to_owned(),
            session_id: token.claims.session_id.as_str().to_owned(),
            viewer_id: token.claims.viewer_id.as_str().to_owned(),
            principal: principal_to_api(&token.claims.principal),
            mode: access_mode_to_api(token.claims.mode),
            issued_at: token.claims.issued_at,
            expires_at: token.claims.expires_at,
        },
        mac: token.mac.to_hex(),
    }
}

fn signed_token_from_api(
    token: &SignedViewerTokenDto,
) -> Result<SignedViewerToken, LiveScreenError> {
    let mac = TokenMac::from_hex(&token.mac)
        .map_err(|err| LiveScreenError::Unauthorized(format!("invalid token mac: {err}")))?;
    let claims = ViewerTokenClaims {
        token_id: TokenId::new(&token.claims.token_id)
            .map_err(|err| LiveScreenError::Unauthorized(format!("invalid tokenId: {err}")))?,
        vm_id: VmId::new(&token.claims.vm_id)
            .map_err(|err| LiveScreenError::Unauthorized(format!("invalid vmId: {err}")))?,
        session_id: SessionId::new(&token.claims.session_id)
            .map_err(|err| LiveScreenError::Unauthorized(format!("invalid sessionId: {err}")))?,
        viewer_id: ViewerId::new(&token.claims.viewer_id)
            .map_err(|err| LiveScreenError::Unauthorized(format!("invalid viewerId: {err}")))?,
        principal: principal_from_api(&token.claims.principal)?,
        mode: access_mode_from_api(token.claims.mode),
        issued_at: token.claims.issued_at,
        expires_at: token.claims.expires_at,
    };
    Ok(SignedViewerToken { claims, mac })
}

const fn notice_kind_from_api(kind: ScreenControlNoticeKind) -> ControlNoticeKind {
    match kind {
        ScreenControlNoticeKind::ControlGranted => ControlNoticeKind::ControlGranted,
        ScreenControlNoticeKind::ControlRevoked => ControlNoticeKind::ControlRevoked,
        ScreenControlNoticeKind::OwnerPreempted => ControlNoticeKind::OwnerPreempted,
        ScreenControlNoticeKind::ControlReleased => ControlNoticeKind::ControlReleased,
        ScreenControlNoticeKind::ViewOnlyMode => ControlNoticeKind::ViewOnlyMode,
        ScreenControlNoticeKind::SidecarStarting => ControlNoticeKind::SidecarStarting,
        ScreenControlNoticeKind::SidecarSleeping => ControlNoticeKind::SidecarSleeping,
        ScreenControlNoticeKind::SessionClosing => ControlNoticeKind::SessionClosing,
    }
}

const fn notice_kind_to_api(kind: ControlNoticeKind) -> ScreenControlNoticeKind {
    match kind {
        ControlNoticeKind::ControlGranted => ScreenControlNoticeKind::ControlGranted,
        ControlNoticeKind::ControlRevoked => ScreenControlNoticeKind::ControlRevoked,
        ControlNoticeKind::OwnerPreempted => ScreenControlNoticeKind::OwnerPreempted,
        ControlNoticeKind::ControlReleased => ScreenControlNoticeKind::ControlReleased,
        ControlNoticeKind::ViewOnlyMode => ScreenControlNoticeKind::ViewOnlyMode,
        ControlNoticeKind::SidecarStarting => ScreenControlNoticeKind::SidecarStarting,
        ControlNoticeKind::SidecarSleeping => ScreenControlNoticeKind::SidecarSleeping,
        ControlNoticeKind::SessionClosing => ScreenControlNoticeKind::SessionClosing,
    }
}

const fn codec_from_api(codec: ScreenVideoCodec) -> VideoCodec {
    match codec {
        ScreenVideoCodec::H264 => VideoCodec::H264,
        ScreenVideoCodec::Vp8 => VideoCodec::Vp8,
        ScreenVideoCodec::Vp9 => VideoCodec::Vp9,
        ScreenVideoCodec::Av1 => VideoCodec::Av1,
    }
}

fn signal_from_api(msg: &ScreenSignalMessageDto) -> Result<SignalMessage, LiveScreenError> {
    Ok(match msg {
        ScreenSignalMessageDto::Offer { sdp } => {
            SignalMessage::Offer(SdpPayload { sdp: sdp.clone() })
        }
        ScreenSignalMessageDto::Answer { sdp } => {
            SignalMessage::Answer(SdpPayload { sdp: sdp.clone() })
        }
        ScreenSignalMessageDto::IceCandidate {
            candidate,
            sdp_mid,
            sdp_mline_index,
        } => SignalMessage::IceCandidate(IceCandidatePayload {
            candidate: candidate.clone(),
            sdp_mid: sdp_mid.clone(),
            sdp_mline_index: *sdp_mline_index,
        }),
        ScreenSignalMessageDto::ViewportResize {
            width,
            height,
            scale_factor_pct,
        } => SignalMessage::ViewportResize(ViewportResizePayload {
            width: *width,
            height: *height,
            scale_factor_pct: *scale_factor_pct,
        }),
        ScreenSignalMessageDto::QualityProfile {
            codec,
            max_fps,
            min_bitrate_kbps,
            max_bitrate_kbps,
            keyframe_interval_secs,
        } => SignalMessage::QualityProfile(QualityProfilePayload {
            codec: codec_from_api(*codec),
            max_fps: *max_fps,
            min_bitrate_kbps: *min_bitrate_kbps,
            max_bitrate_kbps: *max_bitrate_kbps,
            keyframe_interval_secs: *keyframe_interval_secs,
        }),
        ScreenSignalMessageDto::ControlNotice {
            kind,
            controller,
            controller_principal,
            reason,
        } => SignalMessage::ControlNotice(ControlNoticePayload {
            kind: notice_kind_from_api(*kind),
            controller: controller
                .as_deref()
                .map(ViewerId::new)
                .transpose()
                .map_err(|err| LiveScreenError::BadRequest(err.to_string()))?,
            controller_principal: controller_principal
                .as_ref()
                .map(principal_from_api)
                .transpose()?,
            reason: reason.clone(),
        }),
        ScreenSignalMessageDto::Heartbeat { client_ts, rtt_ms } => {
            SignalMessage::Heartbeat(HeartbeatPayload {
                client_ts: *client_ts,
                rtt_ms: *rtt_ms,
            })
        }
    })
}

fn commands_to_notices(cmds: &[ScreenCommand]) -> Vec<ScreenControlNoticeDto> {
    cmds.iter()
        .filter_map(ScreenCommand::to_control_notice)
        .map(|notice| ScreenControlNoticeDto {
            kind: notice_kind_to_api(notice.kind),
            controller: notice.controller.map(|id| id.as_str().to_owned()),
            controller_principal: notice.controller_principal.as_ref().map(principal_to_api),
            reason: notice.reason,
        })
        .collect()
}

fn compute_control_state(machine: &ScreenSessionMachine) -> ScreenControlState {
    let Some(controller_id) = machine.active_controller() else {
        return ScreenControlState::Observing;
    };
    match machine.viewer(controller_id) {
        Some(viewer) if viewer.principal.is_human() => ScreenControlState::OwnerInControl,
        Some(_) => ScreenControlState::AgentInControl,
        None => ScreenControlState::Observing,
    }
}

fn to_snapshot(
    machine: &ScreenSessionMachine,
    created_at: &str,
    updated_at: &str,
) -> ScreenSessionSnapshot {
    let cfg = machine.config();
    let active_controller = machine.active_controller();
    let active_controller_principal = active_controller
        .and_then(|id| machine.viewer(id))
        .map(|v| principal_to_api(&v.principal));
    let viewers = machine
        .viewers()
        .values()
        .map(|v| ScreenAttachedViewerDto {
            viewer_id: v.viewer_id.as_str().to_owned(),
            principal: principal_to_api(&v.principal),
            mode: access_mode_to_api(v.mode),
            attached_at: v.attached_at,
            lease_expires_at: v.lease_expires_at,
            last_heartbeat_at: v.last_heartbeat_at,
            is_controller: active_controller == Some(&v.viewer_id),
        })
        .collect();
    ScreenSessionSnapshot {
        id: cfg.session_id.as_str().to_owned(),
        vm_id: cfg.vm_id.as_str().to_owned(),
        owner: cfg.owner.as_str().to_owned(),
        sidecar_state: sidecar_state_to_api(machine.sidecar_state()),
        display_bind: cfg.endpoint.bind.as_bind_string(),
        width: cfg.endpoint.width,
        height: cfg.endpoint.height,
        max_fps: cfg.endpoint.max_fps,
        enable_webrtc: cfg.endpoint.enable_webrtc,
        control_state: compute_control_state(machine),
        active_controller: active_controller.map(|id| id.as_str().to_owned()),
        active_controller_principal,
        preempted_controller: machine
            .preempted_controller()
            .map(|id| id.as_str().to_owned()),
        active_viewer_count: machine.active_viewer_count(),
        max_concurrent_viewers: cfg.max_concurrent_viewers,
        viewers,
        created_at: ApiTimestamp::from(created_at.to_owned()),
        updated_at: ApiTimestamp::from(updated_at.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use jiff::{SignedDuration, Timestamp};
    use opensecond_core::{ManualClock, OsRandom};
    use opensecond_db::Database;

    use super::*;

    async fn make_services() -> (
        CloudVmService,
        LiveScreenService,
        Arc<ManualClock>,
        tempfile::TempDir,
    ) {
        let dir = tempfile::TempDir::new().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("test.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let clock = Arc::new(ManualClock::new(
            "2026-12-22T12:00:00Z".parse::<Timestamp>().unwrap(),
        ));
        let random: Arc<dyn RandomSource> = Arc::new(OsRandom);
        let cloud_vm = CloudVmService::new(db.settings(), Arc::clone(&clock) as Arc<dyn CoreClock>);
        let screen = LiveScreenService::new(
            cloud_vm.clone(),
            Arc::clone(&clock) as Arc<dyn CoreClock>,
            random,
        );
        (cloud_vm, screen, clock, dir)
    }

    #[tokio::test]
    async fn rejects_wildcard_and_basic_auth_bindings() {
        let (_vm, screen, _clock, _dir) = make_services().await;
        for bad in [
            "0.0.0.0:8080",
            "127.0.0.1:80",
            "/tmp/screen.sock",
            "Basic dXNlcjpwYXNz",
            "user:pass@127.0.0.1:8080",
        ] {
            let err = screen
                .create_session(CreateScreenSessionRequest {
                    vm_id: "vm-01".to_owned(),
                    viewer_id: Some("owner-1".to_owned()),
                    mode: ScreenAccessMode::Interactive,
                    ttl_secs: Some(60),
                    display_bind: Some(bad.to_owned()),
                    width: None,
                    height: None,
                    max_fps: None,
                    enable_webrtc: true,
                    max_concurrent_viewers: None,
                    attach_agent_viewer_id: None,
                    agent_starts_in_control: false,
                })
                .await;
            assert!(
                matches!(err, Err(LiveScreenError::BadRequest(_))),
                "accepted {bad}"
            );
        }
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "single sequential lifecycle test verifies token minting, redemption, replay refusal, takeover, handback, and expiry"
    )]
    async fn single_use_token_signaling_takeover_handback_and_expiry() {
        let (_vm, screen, clock, _dir) = make_services().await;
        let created = screen
            .create_session(CreateScreenSessionRequest {
                vm_id: "vm-01".to_owned(),
                viewer_id: Some("owner-tab".to_owned()),
                mode: ScreenAccessMode::Interactive,
                ttl_secs: Some(60),
                display_bind: Some("unix:///run/opensecond/display-01.sock".to_owned()),
                width: Some(1280),
                height: Some(720),
                max_fps: Some(30),
                enable_webrtc: true,
                max_concurrent_viewers: Some(4),
                attach_agent_viewer_id: Some("agent-tab".to_owned()),
                agent_starts_in_control: true,
            })
            .await
            .unwrap();
        let sid = created.session.id.clone();
        assert_eq!(
            created.session.control_state,
            ScreenControlState::AgentInControl
        );

        // Tampered MAC fails with 401.
        let mut tampered = created.viewer_token.clone();
        tampered.mac = "ff".repeat(32);
        let bad_sig = screen
            .signal(
                &sid,
                ScreenSignalRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: Some(tampered),
                    seq: 1,
                    sent_at: None,
                    message: ScreenSignalMessageDto::Offer {
                        sdp: "v=0\r\ns=test\r\n".to_owned(),
                    },
                },
            )
            .await;
        assert!(matches!(bad_sig, Err(LiveScreenError::Unauthorized(_))));

        // Valid single-use token redeems and returns SDP answer.
        let ok_sig = screen
            .signal(
                &sid,
                ScreenSignalRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: Some(created.viewer_token.clone()),
                    seq: 1,
                    sent_at: None,
                    message: ScreenSignalMessageDto::Offer {
                        sdp: "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n".to_owned(),
                    },
                },
            )
            .await
            .unwrap();
        assert!(ok_sig.accepted && ok_sig.token_redeemed);
        assert!(matches!(
            ok_sig.reply,
            Some(ScreenSignalMessageDto::Answer { .. })
        ));

        // Replaying the same token fails with 409.
        let replay = screen
            .signal(
                &sid,
                ScreenSignalRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: Some(created.viewer_token),
                    seq: 2,
                    sent_at: None,
                    message: ScreenSignalMessageDto::Heartbeat {
                        client_ts: 1,
                        rtt_ms: Some(12),
                    },
                },
            )
            .await;
        assert!(matches!(replay, Err(LiveScreenError::Conflict(_))));

        // Instant owner takeover preempts the agent.
        let took = screen
            .takeover(
                &sid,
                ScreenControlActionRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            took.session.control_state,
            ScreenControlState::OwnerInControl
        );
        assert!(
            took.notices
                .iter()
                .any(|n| n.kind == ScreenControlNoticeKind::OwnerPreempted)
        );

        // Handback restores the agent controller.
        let back = screen
            .handback(
                &sid,
                ScreenControlActionRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            back.session.control_state,
            ScreenControlState::AgentInControl
        );

        // Advancing past TTL expires leases and stops sidecar.
        clock.advance(SignedDuration::from_secs(61));
        let expired = screen.get(&sid).await.unwrap();
        assert_eq!(expired.sidecar_state, ScreenSidecarState::Stopped);
        assert_eq!(expired.active_viewer_count, 0);

        let closed = screen.close(&sid).await.unwrap();
        assert!(closed.closed);
        assert_eq!(closed.session.sidecar_state, ScreenSidecarState::Closed);
    }
}
