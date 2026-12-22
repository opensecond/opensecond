//! Zero-open-ports cloud VM profile and two-stage sleep lifecycle rules.
//!
//! All profile validation, deterministic cloud-init rendering, and idle/sleep state-machine
//! transitions are delegated directly to `opensecond-provisioner` (`CloudVmProfile`,
//! `VmSleepMachine`). This module adds only thin composition helpers linking display sidecar
//! configuration and viewer counts to `opensecond-screen`.

pub use opensecond_provisioner::{
    ActivityKind, CLOUD_VM_OPEN_TCP_PORTS, ClaimBootstrap, ClaimDelivery, CloudVmProfile,
    DEFAULT_DISPLAY_IDLE_TIMEOUT, DEFAULT_PRE_WAKE_LEAD, DEFAULT_TRUE_IDLE_TIMEOUT,
    DisplaySidecarConfig, KeepWarmReason, RelayUplinkConfig, SidecarBind, VmCommand, VmEvent,
    VmNotice, VmSleepConfig, VmSleepError, VmSleepMachine, VmState, VmTransition, VolumeEncryption,
    WakeReason, render_cloud_vm_cloud_init,
};

/// Maps a [`DisplaySidecarConfig`] from `opensecond-provisioner` onto a validated
/// [`opensecond_screen::DisplayEndpointConfig`].
///
/// # Errors
///
/// Returns [`opensecond_screen::EndpointError`] when the bind target, geometry, or frame rate
/// violates `opensecond-screen`'s local-only sidecar policy.
pub fn display_sidecar_to_screen_endpoint(
    cfg: &DisplaySidecarConfig,
) -> Result<opensecond_screen::DisplayEndpointConfig, opensecond_screen::EndpointError> {
    let bind = match &cfg.bind {
        SidecarBind::LoopbackTcp { host, port } => opensecond_screen::SidecarBind::LoopbackTcp {
            host: host.clone(),
            port: *port,
        },
        SidecarBind::UnixSocket { path } => {
            opensecond_screen::SidecarBind::UnixSocket { path: path.clone() }
        }
    };
    let endpoint = opensecond_screen::DisplayEndpointConfig {
        bind,
        width: cfg.width,
        height: cfg.height,
        max_fps: cfg.max_fps,
        enable_webrtc: cfg.enable_webrtc,
        auth_mode: opensecond_screen::SidecarAuthMode::EphemeralRelayToken,
    };
    endpoint.validate()?;
    Ok(endpoint)
}

/// Converts a viewer-count transition emitted by `ScreenCommand::ReportActiveViewers` into the
/// matching sequence of [`VmEvent::ViewerAttached`] or [`VmEvent::ViewerDetached`] events for
/// [`VmSleepMachine`].
#[must_use]
pub fn viewer_count_delta_events(previous: usize, current: usize) -> Vec<VmEvent> {
    match current.cmp(&previous) {
        std::cmp::Ordering::Greater => vec![VmEvent::ViewerAttached; current - previous],
        std::cmp::Ordering::Less => vec![VmEvent::ViewerDetached; previous - current],
        std::cmp::Ordering::Equal => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn sample_profile() -> CloudVmProfile {
        CloudVmProfile::new(
            "cloud-vm-01",
            RelayUplinkConfig::new("wss://relay.opensecond.example/v1/uplink"),
            ClaimBootstrap::stdin("claim-abc12345"),
            VolumeEncryption::Luks2LocalKeyfile,
        )
        .with_display_sidecar(DisplaySidecarConfig::loopback_tcp(8080))
    }

    #[test]
    fn cloud_vm_profile_enforces_zero_open_ports() {
        assert_eq!(CLOUD_VM_OPEN_TCP_PORTS, [] as [u16; 0]);

        let profile = sample_profile();
        assert!(profile.validate().is_ok());
        let yaml = render_cloud_vm_cloud_init(&profile).unwrap();
        assert!(yaml.contains("OPENSECOND_INBOUND_MODE=none"));
        assert!(yaml.contains("\"deny\"") || yaml.contains("'deny'") || yaml.contains("deny"));
        assert!(
            yaml.contains("\"incoming\"")
                || yaml.contains("'incoming'")
                || yaml.contains("incoming")
        );
        assert!(!yaml.contains("ufw allow"));
        assert!(!yaml.contains("\"allow\", \"in\""));

        let mut bad = profile;
        bad.public_inbound_ports.push(22);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn display_sidecar_maps_to_validated_screen_endpoint() {
        let loopback = DisplaySidecarConfig::loopback_tcp(8080);
        let mapped = display_sidecar_to_screen_endpoint(&loopback).unwrap();
        assert_eq!(mapped.bind.as_bind_string(), "127.0.0.1:8080");
        assert_eq!(
            mapped.auth_mode,
            opensecond_screen::SidecarAuthMode::EphemeralRelayToken
        );

        let unix = DisplaySidecarConfig::unix_socket("/run/opensecond/display-01.sock");
        let mapped_unix = display_sidecar_to_screen_endpoint(&unix).unwrap();
        assert_eq!(
            mapped_unix.bind.as_bind_string(),
            "unix:///run/opensecond/display-01.sock"
        );

        let bad = DisplaySidecarConfig {
            bind: SidecarBind::LoopbackTcp {
                host: "0.0.0.0".to_owned(),
                port: 8080,
            },
            ..loopback
        };
        assert!(display_sidecar_to_screen_endpoint(&bad).is_err());
    }

    #[test]
    fn viewer_count_deltas_compose_with_vm_sleep_machine() {
        assert_eq!(
            viewer_count_delta_events(0, 2),
            vec![VmEvent::ViewerAttached, VmEvent::ViewerAttached]
        );
        assert_eq!(
            viewer_count_delta_events(2, 1),
            vec![VmEvent::ViewerDetached]
        );
        assert_eq!(viewer_count_delta_events(1, 1), [] as [VmEvent; 0]);

        let mut vm = VmSleepMachine::running(VmSleepConfig::default(), Duration::ZERO).unwrap();
        let display_sleep = vm
            .handle(VmEvent::DisplayIdleTimeout, Duration::from_secs(120))
            .unwrap();
        assert_eq!(display_sleep.current, VmState::DisplayAsleep);

        for ev in viewer_count_delta_events(0, 1) {
            vm.handle(ev, Duration::from_secs(125)).unwrap();
        }
        assert_eq!(vm.state(), VmState::Running);
        assert_eq!(vm.active_viewers(), 1);
    }
}
