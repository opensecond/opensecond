//! Zero-open-ports managed cloud VM lifecycle service backed by `opensecond-provisioner`.
//!
//! All profile validation, zero-inbound-port checks, cloud-init rendering, and two-stage idle
//! sleep / hibernation transitions are delegated directly to [`CloudVmProfile`] and
//! [`VmSleepMachine`]. Non-secret VM records are persisted in `SettingStore` under `cloudVms`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use opensecond_api::cloud_vm::{
    CloudVmActionResponse, CloudVmActivityKind, CloudVmActivityRequest, CloudVmBrief,
    CloudVmClaimConfig, CloudVmClaimDelivery, CloudVmDisplayConfig, CloudVmRelayUplink,
    CloudVmSidecarBind, CloudVmSleepMode, CloudVmSleepPolicy, CloudVmSleepRequest, CloudVmSnapshot,
    CloudVmState, CloudVmStateSummary, CloudVmTransitionView, CloudVmVolumeEncryption,
    CloudVmWakeReason, CloudVmWakeRequest, CloudVmsPage, CreateCloudVmRequest,
    DeleteCloudVmResponse,
};
use opensecond_api::time::Timestamp as ApiTimestamp;
use opensecond_core::Clock as CoreClock;
use opensecond_core::cloud_vm::{
    ActivityKind, ClaimBootstrap, ClaimDelivery, CloudVmProfile, DEFAULT_DISPLAY_IDLE_TIMEOUT,
    DEFAULT_PRE_WAKE_LEAD, DEFAULT_TRUE_IDLE_TIMEOUT, DisplaySidecarConfig, RelayUplinkConfig,
    SidecarBind, VmCommand, VmEvent, VmNotice, VmSleepConfig, VmSleepMachine, VmState,
    VmTransition, VolumeEncryption, display_sidecar_to_screen_endpoint, render_cloud_vm_cloud_init,
    viewer_count_delta_events,
};
use opensecond_core::live_screen::{DisplayEndpointConfig, VmId};
use opensecond_db::{SettingKey, SettingStore};
use serde::{Deserialize, Serialize};

const CLOUD_VMS_KEY: SettingKey<Vec<StoredCloudVm>> = SettingKey::new("cloudVms");

/// Errors raised by [`CloudVmService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CloudVmError {
    /// Profile validation failed, inbound port requested, or invalid lifecycle event.
    #[error("{0}")]
    BadRequest(String),
    /// Cloud VM identifier does not exist.
    #[error("cloud VM not found")]
    NotFound,
    /// Cloud VM identifier already exists or transition conflicts with current state.
    #[error("{0}")]
    Conflict(String),
    /// Storage or internal fault.
    #[error("{0}")]
    Internal(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredCloudVm {
    id: String,
    profile: CloudVmProfile,
    machine: VmSleepMachine,
    cloud_init_bytes: usize,
    created_at: String,
    updated_at: String,
    elapsed_offset_secs: u64,
}

#[derive(Debug)]
struct LiveCloudVm {
    stored: StoredCloudVm,
    started_at: Instant,
}

#[derive(Debug, Default)]
struct RegistryState {
    loaded: bool,
    vms: BTreeMap<String, LiveCloudVm>,
}

/// Manages validated zero-open-ports cloud VMs and their `VmSleepMachine` lifecycles.
#[derive(Clone, Debug)]
pub struct CloudVmService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    settings: SettingStore,
    clock: Arc<dyn CoreClock>,
    state: Mutex<RegistryState>,
    versioner: std::sync::OnceLock<crate::services::state_version::StateVersioner>,
}

impl CloudVmService {
    /// Creates a new service backed by `settings` and `clock`.
    #[must_use]
    pub fn new(settings: SettingStore, clock: Arc<dyn CoreClock>) -> Self {
        Self {
            inner: Arc::new(Inner {
                settings,
                clock,
                state: Mutex::new(RegistryState::default()),
                versioner: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// persisted cloud VM mutations.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.inner.versioner.set(versioner));
    }

    fn lock(&self) -> MutexGuard<'_, RegistryState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn ensure_loaded(&self) -> Result<(), CloudVmError> {
        if self.lock().loaded {
            return Ok(());
        }
        let persisted = self
            .inner
            .settings
            .get(&CLOUD_VMS_KEY)
            .await
            .map_err(|err| CloudVmError::Internal(err.to_string()))?
            .unwrap_or_default();

        let now_instant = Instant::now();
        let mut guard = self.lock();
        if !guard.loaded {
            for stored in persisted {
                guard
                    .vms
                    .entry(stored.id.clone())
                    .or_insert_with(|| LiveCloudVm {
                        stored,
                        started_at: now_instant,
                    });
            }
            guard.loaded = true;
        }
        Ok(())
    }

    async fn persist(&self, records: Vec<StoredCloudVm>) -> Result<(), CloudVmError> {
        self.inner
            .settings
            .set(&CLOUD_VMS_KEY, &records)
            .await
            .map_err(|err| CloudVmError::Internal(err.to_string()))?;
        if let Some(versioner) = self.inner.versioner.get() {
            versioner.bump_global();
        }
        Ok(())
    }

    fn snapshot_all(guard: &RegistryState) -> Vec<StoredCloudVm> {
        guard
            .vms
            .values()
            .map(|entry| entry.stored.clone())
            .collect()
    }

    fn monotonic_now(entry: &LiveCloudVm) -> Duration {
        let base = entry.stored.machine.last_now();
        let wall_elapsed = entry
            .started_at
            .elapsed()
            .saturating_add(Duration::from_secs(entry.stored.elapsed_offset_secs));
        wall_elapsed.max(base)
    }

    /// Registers a validated zero-open-ports cloud VM.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::BadRequest`] when validation fails (including any non-empty
    /// `public_inbound_ports`), [`CloudVmError::Conflict`] on duplicate ID, or
    /// [`CloudVmError::Internal`] on storage failure.
    pub async fn create(&self, req: CreateCloudVmRequest) -> Result<CloudVmSnapshot, CloudVmError> {
        self.ensure_loaded().await?;
        let vm_id = VmId::new(&req.id)
            .map_err(|err| CloudVmError::BadRequest(format!("invalid id: {err}")))?;
        let profile = build_profile(&req);
        let cloud_init = render_cloud_vm_cloud_init(&profile)
            .map_err(|err| CloudVmError::BadRequest(err.to_string()))?;
        let sleep_cfg = build_sleep_config(req.sleep_policy, profile.display_sidecar.is_some());
        let machine = if req.start_running {
            VmSleepMachine::running(sleep_cfg, Duration::ZERO)
        } else {
            VmSleepMachine::new(sleep_cfg, Duration::ZERO)
        }
        .map_err(|err| CloudVmError::BadRequest(err.to_string()))?;

        let now_str = self.inner.clock.now().to_string();
        let stored = StoredCloudVm {
            id: vm_id.as_str().to_owned(),
            profile,
            machine,
            cloud_init_bytes: cloud_init.len(),
            created_at: now_str.clone(),
            updated_at: now_str,
            elapsed_offset_secs: 0,
        };
        let snapshot = to_snapshot(&stored, Duration::ZERO);

        let all = {
            let mut guard = self.lock();
            if guard.vms.contains_key(&stored.id) {
                return Err(CloudVmError::Conflict(format!(
                    "cloud VM `{}` already exists",
                    stored.id
                )));
            }
            guard.vms.insert(
                stored.id.clone(),
                LiveCloudVm {
                    stored,
                    started_at: Instant::now(),
                },
            );
            Self::snapshot_all(&guard)
        };
        self.persist(all).await?;
        Ok(snapshot)
    }

    /// Lists all tracked cloud VMs ordered by identifier.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::Internal`] on storage failure.
    pub async fn list(&self) -> Result<CloudVmsPage, CloudVmError> {
        self.ensure_loaded().await?;
        let guard = self.lock();
        let vms = guard
            .vms
            .values()
            .map(|entry| to_snapshot(&entry.stored, Self::monotonic_now(entry)))
            .collect();
        Ok(CloudVmsPage { vms })
    }

    /// Returns a compact summary for `GET /api/state`, or `None` when no cloud VMs exist.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::Internal`] on storage failure.
    pub async fn state_summary(&self) -> Result<Option<CloudVmStateSummary>, CloudVmError> {
        self.ensure_loaded().await?;
        let guard = self.lock();
        if guard.vms.is_empty() {
            return Ok(None);
        }
        let mut running = 0_u32;
        let mut display_asleep = 0_u32;
        let mut hibernated = 0_u32;
        let mut waking = 0_u32;
        let mut zero_open_ports = true;
        let mut vms = Vec::with_capacity(guard.vms.len());
        for entry in guard.vms.values() {
            let state = entry.stored.machine.state();
            match state {
                VmState::Running => running = running.saturating_add(1),
                VmState::DisplayAsleep => display_asleep = display_asleep.saturating_add(1),
                VmState::Hibernated | VmState::Hibernating => {
                    hibernated = hibernated.saturating_add(1);
                }
                VmState::Waking | VmState::Provisioning => waking = waking.saturating_add(1),
                VmState::Stopping | VmState::Destroyed => {}
            }
            if !entry.stored.profile.public_inbound_ports.is_empty() {
                zero_open_ports = false;
            }
            vms.push(CloudVmBrief {
                id: entry.stored.id.clone(),
                hostname: entry.stored.profile.hostname.clone(),
                state: vm_state_to_api(state),
                has_display: entry.stored.profile.display_sidecar.is_some(),
                active_viewers: entry.stored.machine.active_viewers(),
                zero_open_ports: entry.stored.profile.public_inbound_ports.is_empty(),
                updated_at: ApiTimestamp::from(entry.stored.updated_at.clone()),
            });
        }
        let total = u32::try_from(vms.len()).unwrap_or(u32::MAX);
        Ok(Some(CloudVmStateSummary {
            total,
            running,
            display_asleep,
            hibernated,
            waking,
            zero_open_ports,
            vms,
        }))
    }

    /// Reads one cloud VM snapshot.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::NotFound`] or [`CloudVmError::Internal`].
    pub async fn get(&self, id: &str) -> Result<CloudVmSnapshot, CloudVmError> {
        self.ensure_loaded().await?;
        let guard = self.lock();
        let entry = guard.vms.get(id).ok_or(CloudVmError::NotFound)?;
        Ok(to_snapshot(&entry.stored, Self::monotonic_now(entry)))
    }

    /// Wakes a sleeping or hibernated cloud VM (or keeps an awake VM warm).
    ///
    /// # Errors
    ///
    /// [`CloudVmError::NotFound`], [`CloudVmError::Conflict`], or [`CloudVmError::Internal`].
    pub async fn wake(
        &self,
        id: &str,
        req: CloudVmWakeRequest,
    ) -> Result<CloudVmActionResponse, CloudVmError> {
        self.ensure_loaded().await?;
        let event = match req.reason.unwrap_or(CloudVmWakeReason::KnockToWake) {
            CloudVmWakeReason::KnockToWake => VmEvent::KnockToWake,
            CloudVmWakeReason::ScheduledPreWake => VmEvent::ScheduledPreWake { wake_for: None },
            CloudVmWakeReason::ActiveTask => VmEvent::ActiveTaskStarted,
            CloudVmWakeReason::ViewerAttached => VmEvent::ViewerAttached,
        };
        let (response, all) = {
            let mut guard = self.lock();
            let entry = guard.vms.get_mut(id).ok_or(CloudVmError::NotFound)?;
            let now = Self::monotonic_now(entry);
            let mut transition = entry
                .stored
                .machine
                .handle(event, now)
                .map_err(|err| CloudVmError::Conflict(err.to_string()))?;
            if req.complete_immediately && transition.current == VmState::Waking {
                let done = entry
                    .stored
                    .machine
                    .handle(VmEvent::WakeCompleted, now)
                    .map_err(|err| CloudVmError::Conflict(err.to_string()))?;
                transition.current = done.current;
                transition.commands.extend(done.commands);
            }
            entry.stored.updated_at = self.inner.clock.now().to_string();
            let res = CloudVmActionResponse {
                vm: to_snapshot(&entry.stored, now),
                transition: transition_to_api(&transition),
            };
            (res, Self::snapshot_all(&guard))
        };
        self.persist(all).await?;
        Ok(response)
    }

    /// Triggers display sleep or VM hibernation on a cloud VM.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::NotFound`], [`CloudVmError::Conflict`], or [`CloudVmError::Internal`].
    pub async fn sleep(
        &self,
        id: &str,
        req: CloudVmSleepRequest,
    ) -> Result<CloudVmActionResponse, CloudVmError> {
        self.ensure_loaded().await?;
        let event = match req.mode {
            CloudVmSleepMode::Display => VmEvent::DisplayIdleTimeout,
            CloudVmSleepMode::Hibernate => VmEvent::TrueIdleTimeout,
        };
        let (response, all) = {
            let mut guard = self.lock();
            let entry = guard.vms.get_mut(id).ok_or(CloudVmError::NotFound)?;
            let now = Self::monotonic_now(entry);
            let mut transition = entry
                .stored
                .machine
                .handle(event, now)
                .map_err(|err| CloudVmError::Conflict(err.to_string()))?;
            if req.complete_immediately && transition.current == VmState::Hibernating {
                let done = entry
                    .stored
                    .machine
                    .handle(VmEvent::HibernationCompleted, now)
                    .map_err(|err| CloudVmError::Conflict(err.to_string()))?;
                transition.current = done.current;
                transition.commands.extend(done.commands);
            }
            entry.stored.updated_at = self.inner.clock.now().to_string();
            let res = CloudVmActionResponse {
                vm: to_snapshot(&entry.stored, now),
                transition: transition_to_api(&transition),
            };
            (res, Self::snapshot_all(&guard))
        };
        self.persist(all).await?;
        Ok(response)
    }

    /// Records activity or advances monotonic idle timers on a cloud VM.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::NotFound`], [`CloudVmError::Conflict`], or [`CloudVmError::Internal`].
    pub async fn activity(
        &self,
        id: &str,
        req: CloudVmActivityRequest,
    ) -> Result<CloudVmActionResponse, CloudVmError> {
        self.ensure_loaded().await?;
        let event = match req.kind {
            CloudVmActivityKind::Mutating => VmEvent::Activity(ActivityKind::Mutating),
            CloudVmActivityKind::DisplayInteraction => {
                VmEvent::Activity(ActivityKind::DisplayInteraction)
            }
            CloudVmActivityKind::BackgroundPoll => VmEvent::Activity(ActivityKind::BackgroundPoll),
            CloudVmActivityKind::Tick => VmEvent::Tick,
        };
        let (response, all) = {
            let mut guard = self.lock();
            let entry = guard.vms.get_mut(id).ok_or(CloudVmError::NotFound)?;
            if let Some(advance) = req.advance_seconds {
                entry.stored.elapsed_offset_secs =
                    entry.stored.elapsed_offset_secs.saturating_add(advance);
            }
            let now = Self::monotonic_now(entry);
            let transition = entry
                .stored
                .machine
                .handle(event, now)
                .map_err(|err| CloudVmError::Conflict(err.to_string()))?;
            entry.stored.updated_at = self.inner.clock.now().to_string();
            let res = CloudVmActionResponse {
                vm: to_snapshot(&entry.stored, now),
                transition: transition_to_api(&transition),
            };
            (res, Self::snapshot_all(&guard))
        };
        self.persist(all).await?;
        Ok(response)
    }

    /// Shuts down, destroys, and removes a cloud VM record.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::NotFound`] or [`CloudVmError::Internal`].
    pub async fn delete(&self, id: &str) -> Result<DeleteCloudVmResponse, CloudVmError> {
        self.ensure_loaded().await?;
        let (final_state, all) = {
            let mut guard = self.lock();
            let Some(mut entry) = guard.vms.remove(id) else {
                return Err(CloudVmError::NotFound);
            };
            let now = Self::monotonic_now(&entry);
            if let Err(err) = entry.stored.machine.handle(VmEvent::Shutdown, now) {
                tracing::debug!(vm_id = id, %err, "cloud VM shutdown transition skipped on delete");
            }
            if let Err(err) = entry.stored.machine.handle(VmEvent::DestroyCompleted, now) {
                tracing::debug!(vm_id = id, %err, "cloud VM destroy transition skipped on delete");
            }
            (
                vm_state_to_api(entry.stored.machine.state()),
                Self::snapshot_all(&guard),
            )
        };
        self.persist(all).await?;
        Ok(DeleteCloudVmResponse {
            id: id.to_owned(),
            deleted: true,
            final_state,
        })
    }

    /// Resolves the validated local display endpoint configured on VM `vm_id`, if registered and
    /// configured with a display sidecar.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::BadRequest`] when the stored display sidecar fails endpoint validation, or
    /// [`CloudVmError::Internal`] on storage failure.
    pub async fn display_endpoint_for(
        &self,
        vm_id: &str,
    ) -> Result<Option<DisplayEndpointConfig>, CloudVmError> {
        self.ensure_loaded().await?;
        let guard = self.lock();
        let Some(entry) = guard.vms.get(vm_id) else {
            return Ok(None);
        };
        let Some(ref display) = entry.stored.profile.display_sidecar else {
            return Ok(None);
        };
        display_sidecar_to_screen_endpoint(display)
            .map(Some)
            .map_err(|err| CloudVmError::BadRequest(err.to_string()))
    }

    /// Synchronizes attached/detached live-screen viewer count deltas into the VM's
    /// [`VmSleepMachine`], waking a sleeping display or hibernated VM when a viewer attaches.
    ///
    /// # Errors
    ///
    /// [`CloudVmError::Internal`] on storage failure.
    pub async fn sync_viewer_delta(
        &self,
        vm_id: &str,
        previous: usize,
        current: usize,
    ) -> Result<(), CloudVmError> {
        let events = viewer_count_delta_events(previous, current);
        if events.is_empty() {
            return Ok(());
        }
        self.ensure_loaded().await?;
        let maybe_all = {
            let mut guard = self.lock();
            let Some(entry) = guard.vms.get_mut(vm_id) else {
                return Ok(());
            };
            let now = Self::monotonic_now(entry);
            for ev in events {
                if let Ok(tr) = entry.stored.machine.handle(ev, now)
                    && tr.current == VmState::Waking
                    && let Err(err) = entry.stored.machine.handle(VmEvent::WakeCompleted, now)
                {
                    tracing::debug!(vm_id, %err, "cloud VM wake-complete transition skipped");
                }
            }
            entry.stored.updated_at = self.inner.clock.now().to_string();
            Some(Self::snapshot_all(&guard))
        };
        if let Some(all) = maybe_all {
            self.persist(all).await?;
        }
        Ok(())
    }
}

fn build_profile(req: &CreateCloudVmRequest) -> CloudVmProfile {
    let relay_uplink = build_relay_uplink(&req.relay_uplink);
    let claim = build_claim(&req.claim);
    let volume_encryption = build_encryption(&req.volume_encryption);
    let mut profile = CloudVmProfile::new(&req.hostname, relay_uplink, claim, volume_encryption)
        .with_runner(req.enable_runner)
        .with_block_metadata_service(req.block_metadata_service);
    if let Some(display) = &req.display_sidecar {
        profile = profile.with_display_sidecar(build_display_sidecar(display));
    }
    if let Some(version) = &req.opensecond_version {
        profile = profile.with_version(version);
    }
    // Forward requested inbound ports verbatim so CloudVmProfile::validate rejects any entry.
    profile
        .public_inbound_ports
        .clone_from(&req.public_inbound_ports);
    profile
}

fn build_relay_uplink(cfg: &CloudVmRelayUplink) -> RelayUplinkConfig {
    let mut uplink = RelayUplinkConfig::new(&cfg.endpoint);
    if let Some(key) = &cfg.relay_public_key {
        uplink = uplink.with_public_key(key);
    }
    if let Some(region) = &cfg.region_hint {
        uplink = uplink.with_region_hint(region);
    }
    if let Some(keepalive) = cfg.keepalive_secs {
        uplink.keepalive_secs = keepalive;
    }
    if let Some(max_streams) = cfg.max_streams {
        uplink.max_streams = max_streams;
    }
    uplink
}

fn build_claim(cfg: &CloudVmClaimConfig) -> ClaimBootstrap {
    let delivery = match &cfg.delivery {
        CloudVmClaimDelivery::Stdin => ClaimDelivery::Stdin,
        CloudVmClaimDelivery::SecretFile { path } => {
            ClaimDelivery::SecretFile { path: path.clone() }
        }
        CloudVmClaimDelivery::OneTimeEndpoint { url } => {
            ClaimDelivery::OneTimeEndpoint { url: url.clone() }
        }
    };
    let mut claim = ClaimBootstrap {
        claim_id: cfg.claim_id.clone(),
        delivery,
        ttl_secs: opensecond_provisioner::DEFAULT_CLAIM_TTL_SECS,
    };
    if let Some(ttl) = cfg.ttl_secs {
        claim = claim.with_ttl_secs(ttl);
    }
    claim
}

fn build_encryption(cfg: &CloudVmVolumeEncryption) -> VolumeEncryption {
    match cfg {
        CloudVmVolumeEncryption::KmsManaged {
            key_ref,
            require_boot_verification,
        } => VolumeEncryption::KmsManaged {
            key_ref: key_ref.clone(),
            require_boot_verification: *require_boot_verification,
        },
        CloudVmVolumeEncryption::Luks2KmsUnwrap {
            key_ref,
            mount_path,
        } => VolumeEncryption::Luks2WithKmsUnwrap {
            key_ref: key_ref.clone(),
            mount_path: mount_path.clone(),
        },
        CloudVmVolumeEncryption::Luks2LocalKeyfile => VolumeEncryption::Luks2LocalKeyfile,
    }
}

fn build_display_sidecar(cfg: &CloudVmDisplayConfig) -> DisplaySidecarConfig {
    let bind = match &cfg.bind {
        CloudVmSidecarBind::LoopbackTcp { host, port } => SidecarBind::LoopbackTcp {
            host: host.clone(),
            port: *port,
        },
        CloudVmSidecarBind::UnixSocket { path } => SidecarBind::UnixSocket { path: path.clone() },
    };
    DisplaySidecarConfig {
        bind,
        width: cfg
            .width
            .unwrap_or(opensecond_provisioner::DEFAULT_DISPLAY_WIDTH),
        height: cfg
            .height
            .unwrap_or(opensecond_provisioner::DEFAULT_DISPLAY_HEIGHT),
        max_fps: cfg
            .max_fps
            .unwrap_or(opensecond_provisioner::DEFAULT_DISPLAY_MAX_FPS),
        enable_webrtc: cfg.enable_webrtc,
    }
}

fn build_sleep_config(policy: Option<CloudVmSleepPolicy>, has_display: bool) -> VmSleepConfig {
    let policy = policy.unwrap_or_default();
    VmSleepConfig {
        display_idle_timeout: policy
            .display_idle_timeout_secs
            .map_or(DEFAULT_DISPLAY_IDLE_TIMEOUT, Duration::from_secs),
        true_idle_timeout: policy
            .true_idle_timeout_secs
            .map_or(DEFAULT_TRUE_IDLE_TIMEOUT, Duration::from_secs),
        pre_wake_lead: policy
            .pre_wake_lead_secs
            .map_or(DEFAULT_PRE_WAKE_LEAD, Duration::from_secs),
        has_display,
    }
}

const fn vm_state_to_api(state: VmState) -> CloudVmState {
    match state {
        VmState::Provisioning => CloudVmState::Provisioning,
        VmState::Running => CloudVmState::Running,
        VmState::DisplayAsleep => CloudVmState::DisplayAsleep,
        VmState::Hibernating => CloudVmState::Hibernating,
        VmState::Hibernated => CloudVmState::Hibernated,
        VmState::Waking => CloudVmState::Waking,
        VmState::Stopping => CloudVmState::Stopping,
        VmState::Destroyed => CloudVmState::Destroyed,
    }
}

impl crate::services::execution_gate::LeaseRevoker for CloudVmService {
    fn revoke_for_agent(
        &self,
        agent_id: &opensecond_core::agents::AgentId,
    ) -> futures_util::future::BoxFuture<'_, ()> {
        let agent = agent_id.as_str().to_owned();
        let svc = self.clone();
        Box::pin(async move {
            let prefix = format!("{agent}-");
            let victims: Vec<String> = {
                let guard = svc.lock();
                guard
                    .vms
                    .values()
                    .filter(|entry| {
                        entry.stored.id == agent
                            || entry.stored.id.starts_with(&prefix)
                            || entry.stored.profile.claim.claim_id.starts_with(&prefix)
                    })
                    .filter(|entry| entry.stored.machine.state() == VmState::Running)
                    .map(|entry| entry.stored.id.clone())
                    .collect()
            };
            for vm_id in victims {
                if let Err(err) = svc
                    .sleep(
                        &vm_id,
                        CloudVmSleepRequest {
                            mode: CloudVmSleepMode::Hibernate,
                            complete_immediately: false,
                        },
                    )
                    .await
                {
                    tracing::debug!(vm_id, agent = %agent, %err, "cloud VM hibernate hook skipped");
                }
            }
        })
    }

    fn revoke_for_thread(
        &self,
        thread_id: opensecond_core::RoomId,
    ) -> futures_util::future::BoxFuture<'_, ()> {
        let svc = self.clone();
        Box::pin(async move {
            let marker = format!("thread-{}", thread_id.get());
            let victims: Vec<String> = {
                let guard = svc.lock();
                guard
                    .vms
                    .values()
                    .filter(|entry| {
                        entry.stored.id.contains(&marker)
                            || entry.stored.profile.claim.claim_id.contains(&marker)
                    })
                    .filter(|entry| entry.stored.machine.state() == VmState::Running)
                    .map(|entry| entry.stored.id.clone())
                    .collect()
            };
            for vm_id in victims {
                if let Err(err) = svc
                    .sleep(
                        &vm_id,
                        CloudVmSleepRequest {
                            mode: CloudVmSleepMode::Hibernate,
                            complete_immediately: false,
                        },
                    )
                    .await
                {
                    tracing::debug!(vm_id, thread = thread_id.get(), %err, "cloud VM thread hibernate hook skipped");
                }
            }
        })
    }
}

fn to_snapshot(stored: &StoredCloudVm, now: Duration) -> CloudVmSnapshot {
    let state = stored.machine.state();
    let cfg = stored.machine.config();
    let display = stored.profile.display_sidecar.as_ref();
    CloudVmSnapshot {
        id: stored.id.clone(),
        hostname: stored.profile.hostname.clone(),
        state: vm_state_to_api(state),
        open_inbound_ports: stored.profile.public_inbound_ports.clone(),
        zero_open_ports: stored.profile.public_inbound_ports.is_empty(),
        ssh_disabled: true,
        relay_endpoint: stored.profile.relay_uplink.endpoint.clone(),
        encryption_mode: stored.profile.volume_encryption.as_str().to_owned(),
        has_display: display.is_some(),
        display_bind: display.map(|d| d.bind.as_bind_string()),
        display_width: display.map(|d| d.width),
        display_height: display.map(|d| d.height),
        display_max_fps: display.map(|d| d.max_fps),
        display_webrtc: display.is_some_and(|d| d.enable_webrtc),
        active_tasks: stored.machine.active_tasks(),
        active_viewers: stored.machine.active_viewers(),
        is_billed_compute: state.is_billed_compute(),
        can_hibernate: stored.machine.can_hibernate(now),
        display_idle_timeout_secs: cfg.display_idle_timeout.as_secs(),
        true_idle_timeout_secs: cfg.true_idle_timeout.as_secs(),
        cloud_init_bytes: stored.cloud_init_bytes,
        created_at: ApiTimestamp::from(stored.created_at.clone()),
        updated_at: ApiTimestamp::from(stored.updated_at.clone()),
    }
}

fn transition_to_api(transition: &VmTransition) -> CloudVmTransitionView {
    let mut commands = Vec::new();
    let mut notices = Vec::new();
    for cmd in &transition.commands {
        match cmd {
            VmCommand::SleepDisplay => commands.push("sleep_display".to_owned()),
            VmCommand::SuspendVm => commands.push("suspend_vm".to_owned()),
            VmCommand::ResumeVm { reason } => {
                commands.push(format!("resume_vm:{reason:?}").to_lowercase());
            }
            VmCommand::KeepWarm { reason } => {
                commands.push(format!("keep_warm:{reason:?}").to_lowercase());
            }
            VmCommand::EmitNotice(notice) => notices.push(notice_name(*notice).to_owned()),
        }
    }
    CloudVmTransitionView {
        previous: vm_state_to_api(transition.previous),
        current: vm_state_to_api(transition.current),
        state_changed: transition.state_changed(),
        commands,
        notices,
    }
}

const fn notice_name(notice: VmNotice) -> &'static str {
    match notice {
        VmNotice::Ready => "ready",
        VmNotice::DisplayAsleep => "display_asleep",
        VmNotice::DisplayWoke => "display_woke",
        VmNotice::Hibernating => "hibernating",
        VmNotice::Hibernated => "hibernated",
        VmNotice::Waking { .. } => "waking",
        VmNotice::WakeQueued { .. } => "wake_queued",
        VmNotice::HibernationDeferred { .. } => "hibernation_deferred",
        VmNotice::Stopping => "stopping",
        VmNotice::Destroyed => "destroyed",
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::SystemClock;
    use opensecond_db::Database;

    use super::*;

    async fn make_service() -> (CloudVmService, tempfile::TempDir) {
        let dir = tempfile::TempDir::new().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("test.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        (
            CloudVmService::new(db.settings(), Arc::new(SystemClock)),
            dir,
        )
    }

    fn base_req(id: &str) -> CreateCloudVmRequest {
        CreateCloudVmRequest {
            id: id.to_owned(),
            hostname: "cloud-vm-01".to_owned(),
            relay_uplink: CloudVmRelayUplink {
                endpoint: "wss://relay.opensecond.example/v1/uplink".to_owned(),
                relay_public_key: None,
                region_hint: Some("iad".to_owned()),
                keepalive_secs: Some(30),
                max_streams: Some(128),
            },
            claim: CloudVmClaimConfig {
                claim_id: "claim-abc12345".to_owned(),
                delivery: CloudVmClaimDelivery::Stdin,
                ttl_secs: Some(300),
            },
            volume_encryption: CloudVmVolumeEncryption::Luks2LocalKeyfile,
            display_sidecar: Some(CloudVmDisplayConfig {
                bind: CloudVmSidecarBind::LoopbackTcp {
                    host: "127.0.0.1".to_owned(),
                    port: 8080,
                },
                width: Some(1440),
                height: Some(900),
                max_fps: Some(30),
                enable_webrtc: true,
            }),
            enable_runner: true,
            block_metadata_service: true,
            opensecond_version: None,
            public_inbound_ports: Vec::new(),
            sleep_policy: None,
            start_running: true,
        }
    }

    #[tokio::test]
    async fn rejects_open_inbound_ports_and_duplicate_ids() {
        let (svc, _dir) = make_service().await;
        let mut bad = base_req("vm-bad");
        bad.public_inbound_ports = vec![22];
        assert!(matches!(
            svc.create(bad).await,
            Err(CloudVmError::BadRequest(_))
        ));

        let created = svc.create(base_req("vm-01")).await.unwrap();
        assert!(created.zero_open_ports && created.open_inbound_ports.is_empty());
        assert!(created.cloud_init_bytes > 0);
        assert!(matches!(
            svc.create(base_req("vm-01")).await,
            Err(CloudVmError::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn sleep_wake_viewer_guard_and_delete_lifecycle() {
        let (svc, _dir) = make_service().await;
        svc.create(base_req("vm-01")).await.unwrap();

        let display_asleep = svc
            .sleep(
                "vm-01",
                CloudVmSleepRequest {
                    mode: CloudVmSleepMode::Display,
                    complete_immediately: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(display_asleep.vm.state, CloudVmState::DisplayAsleep);

        // Attaching a viewer wakes a sleeping display and blocks hibernation.
        svc.sync_viewer_delta("vm-01", 0, 1).await.unwrap();
        let vm = svc.get("vm-01").await.unwrap();
        assert_eq!(vm.state, CloudVmState::Running);
        assert_eq!(vm.active_viewers, 1);

        let deferred = svc
            .sleep(
                "vm-01",
                CloudVmSleepRequest {
                    mode: CloudVmSleepMode::Hibernate,
                    complete_immediately: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(deferred.vm.state, CloudVmState::Running);
        assert!(
            deferred
                .transition
                .notices
                .contains(&"hibernation_deferred".to_owned())
        );

        // Detaching allows hibernation, and knock-to-wake resumes.
        svc.sync_viewer_delta("vm-01", 1, 0).await.unwrap();
        let hibernated = svc
            .sleep(
                "vm-01",
                CloudVmSleepRequest {
                    mode: CloudVmSleepMode::Hibernate,
                    complete_immediately: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(hibernated.vm.state, CloudVmState::Hibernated);

        let woke = svc
            .wake("vm-01", CloudVmWakeRequest::default())
            .await
            .unwrap();
        assert_eq!(woke.vm.state, CloudVmState::Running);

        let summary = svc.state_summary().await.unwrap().unwrap();
        assert_eq!(summary.total, 1);
        assert_eq!(summary.running, 1);

        let deleted = svc.delete("vm-01").await.unwrap();
        assert!(deleted.deleted);
        assert_eq!(deleted.final_state, CloudVmState::Destroyed);
        assert!(svc.state_summary().await.unwrap().is_none());
    }
}
