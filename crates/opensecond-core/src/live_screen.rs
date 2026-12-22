//! Live-screen session policy, single-use viewer tokens, and `Selkies` signaling rules.
//!
//! All endpoint validation, `HMAC-SHA256` token signing/verification, replay protection, signaling
//! bounds, and single-controller owner preemption are delegated directly to `opensecond-screen`.

pub use opensecond_screen::{
    AccessMode, AttachedViewer, ControlNoticeKind, ControlNoticePayload, ControlRevokeReason,
    DisplayEndpointConfig, EndpointError, ExpectedTokenScope, HeartbeatPayload, HmacSha256Auth,
    HumanId, IceCandidatePayload, Principal, QualityProfilePayload, ScreenCommand, ScreenError,
    ScreenSessionConfig, ScreenSessionMachine, SdpPayload, SessionError, SessionId,
    SidecarAuthMode, SidecarBind, SidecarState, SignalEnvelope, SignalError, SignalMessage,
    SignedViewerToken, SigningKey, TokenError, TokenId, TokenMac, TokenPolicy, TokenRegistry,
    VideoCodec, ViewerId, ViewerLease, ViewerTokenClaims, ViewportResizePayload, VmId,
    reject_static_basic_auth,
};

/// Canonical human owner identifier used for single-owner OpenSecond installs.
///
/// The literal `"owner"` is guaranteed to satisfy `HumanId`'s ASCII validation rules.
#[must_use]
pub fn default_owner_id() -> HumanId {
    match HumanId::new("owner") {
        Ok(id) => id,
        Err(_unreachable) => unreachable_owner_fallback(),
    }
}

/// Pure fallback kept separate so `default_owner_id` avoids panicking APIs under workspace lints.
#[expect(
    clippy::panic,
    reason = "static ASCII literal \"owner\" is always a valid HumanId"
)]
fn unreachable_owner_fallback() -> HumanId {
    panic!("static literal 'owner' must be a valid HumanId")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_session_enforces_single_use_token_and_owner_preemption() {
        let endpoint = DisplayEndpointConfig::loopback_tcp(8080);
        let vm_id = VmId::new("vm-cloud-01").unwrap();
        let session_id = SessionId::new("sess-01").unwrap();
        let owner = default_owner_id();
        let agent_viewer = ViewerId::new("agent-tab").unwrap();
        let owner_viewer = ViewerId::new("owner-tab").unwrap();

        let auth = HmacSha256Auth::new(SigningKey::new([0x22_u8; 32]).unwrap());
        let policy = TokenPolicy::default();
        let mut registry = TokenRegistry::new(policy).unwrap();

        let owner_token = auth
            .issue(
                ViewerTokenClaims {
                    token_id: TokenId::new("tok-owner-1").unwrap(),
                    vm_id: vm_id.clone(),
                    session_id: session_id.clone(),
                    viewer_id: owner_viewer.clone(),
                    principal: Principal::Human(owner.clone()),
                    mode: AccessMode::Interactive,
                    issued_at: 1_000,
                    expires_at: 1_120,
                },
                &policy,
            )
            .unwrap();

        let scope = ExpectedTokenScope {
            vm_id: vm_id.clone(),
            session_id: session_id.clone(),
            required_mode: AccessMode::ViewOnly,
            expected_viewer_id: Some(owner_viewer.clone()),
        };
        let owner_lease = registry.redeem(&owner_token, &scope, &auth, 1_005).unwrap();
        assert_eq!(
            registry.redeem(&owner_token, &scope, &auth, 1_006),
            Err(TokenError::Replayed {
                token_id: TokenId::new("tok-owner-1").unwrap(),
            })
        );

        let mut session = ScreenSessionMachine::new(ScreenSessionConfig::new(
            vm_id.clone(),
            session_id.clone(),
            owner,
            endpoint,
        ))
        .unwrap();

        session
            .attach_viewer(
                ViewerLease {
                    token_id: TokenId::new("tok-agent-1").unwrap(),
                    vm_id,
                    session_id,
                    viewer_id: agent_viewer.clone(),
                    principal: Principal::agent("assistant").unwrap(),
                    mode: AccessMode::Interactive,
                    issued_at: 1_000,
                    redeemed_at: 1_001,
                    expires_at: 1_120,
                },
                1_001,
            )
            .unwrap();
        session.request_control(&agent_viewer, 1_002).unwrap();
        assert_eq!(session.active_controller(), Some(&agent_viewer));

        session.attach_viewer(owner_lease, 1_005).unwrap();
        let cmds = session.owner_take_control(&owner_viewer, 1_006).unwrap();
        assert!(matches!(
            cmds.as_slice(),
            [
                ScreenCommand::RevokeInputControl {
                    reason: ControlRevokeReason::OwnerPreempted,
                    ..
                },
                ScreenCommand::GrantInputControl { .. }
            ]
        ));
        assert_eq!(session.active_controller(), Some(&owner_viewer));

        let restored = session.release_control_back(&owner_viewer, 1_010).unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(session.active_controller(), Some(&agent_viewer));
    }
}
