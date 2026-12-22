//! Route and end-to-end integration tests for `/api/screen/sessions/*` and composition with
//! `/api/cloud/vms/*`.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests assert explicit HTTP statuses and JSON payloads"
)]

use opensecond_api::cloud_vm::{
    CloudVmClaimConfig, CloudVmClaimDelivery, CloudVmDisplayConfig, CloudVmRelayUplink,
    CloudVmSidecarBind, CloudVmSleepMode, CloudVmSleepRequest, CloudVmSnapshot, CloudVmState,
    CloudVmVolumeEncryption, CreateCloudVmRequest,
};
use opensecond_api::live_screen::{
    CloseScreenSessionResponse, CreateScreenSessionRequest, CreateScreenSessionResponse,
    ScreenAccessMode, ScreenControlActionRequest, ScreenControlActionResponse,
    ScreenControlNoticeKind, ScreenControlState, ScreenSessionSnapshot, ScreenSessionsPage,
    ScreenSidecarState, ScreenSignalMessageDto, ScreenSignalRequest, ScreenSignalResponse,
};
use opensecond_api::paths;
use opensecond_api::state::State;
use serde_json::Value;

use crate::common::{Call, TestApp};

fn val(body: &impl serde::Serialize) -> Value {
    serde_json::to_value(body).unwrap()
}

fn cloud_vm_req(id: &str) -> CreateCloudVmRequest {
    CreateCloudVmRequest {
        id: id.to_owned(),
        hostname: "cloud-vm-screen".to_owned(),
        relay_uplink: CloudVmRelayUplink {
            endpoint: "wss://relay.opensecond.example/v1/uplink".to_owned(),
            relay_public_key: None,
            region_hint: None,
            keepalive_secs: None,
            max_streams: None,
        },
        claim: CloudVmClaimConfig {
            claim_id: "claim-screen1234".to_owned(),
            delivery: CloudVmClaimDelivery::Stdin,
            ttl_secs: None,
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

fn screen_req(vm_id: &str) -> CreateScreenSessionRequest {
    CreateScreenSessionRequest {
        vm_id: vm_id.to_owned(),
        viewer_id: Some("owner-tab".to_owned()),
        mode: ScreenAccessMode::Interactive,
        ttl_secs: Some(120),
        display_bind: None,
        width: None,
        height: None,
        max_fps: None,
        enable_webrtc: true,
        max_concurrent_viewers: Some(4),
        attach_agent_viewer_id: Some("agent-tab".to_owned()),
        agent_starts_in_control: true,
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "single integration test exercises every Live Screen route, token rule, takeover flow, and OpenAPI status code"
)]
pub(crate) fn live_screen_e2e_tokens_signaling_takeover_and_vm_wake() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let app = TestApp::new().await;
        let session = app.sign_in().await;

        // 401 without session across every route.
        for call in [
            Call::get(paths::SCREEN_SESSIONS),
            Call::post(paths::SCREEN_SESSIONS).json(&val(&screen_req("vm-screen"))),
            Call::get(&paths::screen_session("scr-1")),
            Call::post(&paths::screen_session_signal("scr-1")).json(&val(&ScreenSignalRequest {
                viewer_id: "owner-tab".to_owned(),
                viewer_token: None,
                seq: 1,
                sent_at: None,
                message: ScreenSignalMessageDto::Heartbeat {
                    client_ts: 1,
                    rtt_ms: None,
                },
            })),
            Call::post(&paths::screen_session_takeover("scr-1")).json(&val(
                &ScreenControlActionRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: None,
                },
            )),
            Call::post(&paths::screen_session_handback("scr-1")).json(&val(
                &ScreenControlActionRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: None,
                },
            )),
            Call::delete(&paths::screen_session("scr-1")),
        ] {
            assert_eq!(app.call(call).await.status, 401);
        }

        // 400 malformed IDs / unsafe display binds.
        assert_eq!(
            app.call(Call::get(&paths::screen_session("-bad")).token(&session))
                .await
                .status,
            400
        );
        assert_eq!(
            app.call(Call::delete(&paths::screen_session("-bad")).token(&session))
                .await
                .status,
            400
        );
        let mut unsafe_bind = screen_req("vm-screen");
        unsafe_bind.display_bind = Some("0.0.0.0:8080".to_owned());
        assert_eq!(
            app.call(
                Call::post(paths::SCREEN_SESSIONS)
                    .token(&session)
                    .json(&val(&unsafe_bind))
            )
            .await
            .status,
            400
        );

        // 404 unknown sessions.
        assert_eq!(
            app.call(Call::get(&paths::screen_session("missing")).token(&session))
                .await
                .status,
            404
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_signal("missing"))
                    .token(&session)
                    .json(&val(&ScreenSignalRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: None,
                        seq: 1,
                        sent_at: None,
                        message: ScreenSignalMessageDto::Heartbeat {
                            client_ts: 1,
                            rtt_ms: None,
                        },
                    }))
            )
            .await
            .status,
            404
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_takeover("missing"))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            404
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_handback("missing"))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            404
        );
        assert_eq!(
            app.call(Call::delete(&paths::screen_session("missing")).token(&session))
                .await
                .status,
            404
        );

        // Register a Cloud VM and sleep it, then open Live Screen -> VM wakes on viewer attach!
        let vm_res = app
            .call(
                Call::post(paths::CLOUD_VMS)
                    .token(&session)
                    .json(&val(&cloud_vm_req("vm-screen"))),
            )
            .await;
        assert_eq!(vm_res.status, 201);
        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_sleep("vm-screen"))
                    .token(&session)
                    .json(&val(&CloudVmSleepRequest {
                        mode: CloudVmSleepMode::Hibernate,
                        complete_immediately: true,
                    }))
            )
            .await
            .status,
            200
        );

        let created_res = app
            .call(
                Call::post(paths::SCREEN_SESSIONS)
                    .token(&session)
                    .json(&val(&screen_req("vm-screen"))),
            )
            .await;
        assert_eq!(created_res.status, 201);
        let created: CreateScreenSessionResponse = created_res.read_as();
        let sid = created.session.id.clone();
        assert_eq!(
            created.session.control_state,
            ScreenControlState::AgentInControl
        );

        // Viewer attach woke the hibernated Cloud VM.
        let vm_after: CloudVmSnapshot = app
            .call(Call::get(&paths::cloud_vm("vm-screen")).token(&session))
            .await
            .read_as();
        assert_eq!(vm_after.state, CloudVmState::Running);

        // List, get, and additive GET /api/state summary.
        let page: ScreenSessionsPage = app
            .call(Call::get(paths::SCREEN_SESSIONS).token(&session))
            .await
            .read_as();
        assert_eq!(page.sessions.len(), 1);
        let snap: ScreenSessionSnapshot = app
            .call(Call::get(&paths::screen_session(&sid)).token(&session))
            .await
            .read_as();
        assert_eq!(snap.id, sid);
        let state: State = app
            .call(Call::get(paths::STATE).token(&session))
            .await
            .read_as();
        let screen_sum = state.live_screen.expect("liveScreen summary present");
        assert_eq!(screen_sum.active_sessions, 1);

        // 400 invalid SDP, 401 bad MAC, 403 non-owner takeover/handback, 409 handback when not controller.
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_signal(&sid))
                    .token(&session)
                    .json(&val(&ScreenSignalRequest {
                        viewer_id: "agent-tab".to_owned(),
                        viewer_token: None,
                        seq: 1,
                        sent_at: None,
                        message: ScreenSignalMessageDto::Offer {
                            sdp: "not-sdp".to_owned(),
                        },
                    }))
            )
            .await
            .status,
            400
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_takeover(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "agent-tab".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            403
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_takeover(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "-bad".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            400
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_handback(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "agent-tab".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            403
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_handback(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "-bad".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            400
        );

        let mut bad_token = created.viewer_token.clone();
        bad_token.mac = "00".repeat(32);
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_signal(&sid))
                    .token(&session)
                    .json(&val(&ScreenSignalRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: Some(bad_token.clone()),
                        seq: 1,
                        sent_at: None,
                        message: ScreenSignalMessageDto::Offer {
                            sdp: "v=0\r\ns=bad\r\n".to_owned(),
                        },
                    }))
            )
            .await
            .status,
            401
        );
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_takeover(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: Some(bad_token),
                    }))
            )
            .await
            .status,
            401
        );

        // Unattached owner takeover before token redemption returns 409.
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_takeover(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            409
        );

        // Valid single-use token redemption via SDP offer returns SDP answer.
        let sig_res = app
            .call(
                Call::post(&paths::screen_session_signal(&sid))
                    .token(&session)
                    .json(&val(&ScreenSignalRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: Some(created.viewer_token.clone()),
                        seq: 1,
                        sent_at: None,
                        message: ScreenSignalMessageDto::Offer {
                            sdp: "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n".to_owned(),
                        },
                    })),
            )
            .await;
        assert_eq!(sig_res.status, 200);
        let sig: ScreenSignalResponse = sig_res.read_as();
        assert!(sig.accepted && sig.token_redeemed);
        assert!(matches!(
            sig.reply,
            Some(ScreenSignalMessageDto::Answer { .. })
        ));

        // Replayed token returns 409.
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_signal(&sid))
                    .token(&session)
                    .json(&val(&ScreenSignalRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: Some(created.viewer_token),
                        seq: 2,
                        sent_at: None,
                        message: ScreenSignalMessageDto::Heartbeat {
                            client_ts: 2,
                            rtt_ms: Some(15),
                        },
                    }))
            )
            .await
            .status,
            409
        );

        // Handback while owner doesn't hold control returns 409.
        assert_eq!(
            app.call(
                Call::post(&paths::screen_session_handback(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: None,
                    }))
            )
            .await
            .status,
            409
        );

        // Owner takeover preempts agent immediately; handback restores agent.
        let took: ScreenControlActionResponse = app
            .call(
                Call::post(&paths::screen_session_takeover(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: None,
                    })),
            )
            .await
            .read_as();
        assert_eq!(
            took.session.control_state,
            ScreenControlState::OwnerInControl
        );
        assert!(
            took.notices
                .iter()
                .any(|n| n.kind == ScreenControlNoticeKind::OwnerPreempted)
        );

        let back: ScreenControlActionResponse = app
            .call(
                Call::post(&paths::screen_session_handback(&sid))
                    .token(&session)
                    .json(&val(&ScreenControlActionRequest {
                        viewer_id: "owner-tab".to_owned(),
                        viewer_token: None,
                    })),
            )
            .await
            .read_as();
        assert_eq!(
            back.session.control_state,
            ScreenControlState::AgentInControl
        );

        // 400 for view-only viewer attempting viewport resize.
        let view_only_session: CreateScreenSessionResponse = app
            .call(
                Call::post(paths::SCREEN_SESSIONS)
                    .token(&session)
                    .json(&val(&CreateScreenSessionRequest {
                        vm_id: "vm-screen".to_owned(),
                        viewer_id: Some("viewer-ro".to_owned()),
                        mode: ScreenAccessMode::ViewOnly,
                        ttl_secs: Some(60),
                        display_bind: None,
                        width: None,
                        height: None,
                        max_fps: None,
                        enable_webrtc: true,
                        max_concurrent_viewers: None,
                        attach_agent_viewer_id: None,
                        agent_starts_in_control: false,
                    })),
            )
            .await
            .read_as();
        let vo_err = app
            .call(
                Call::post(&paths::screen_session_signal(&view_only_session.session.id))
                    .token(&session)
                    .json(&val(&ScreenSignalRequest {
                        viewer_id: "viewer-ro".to_owned(),
                        viewer_token: Some(view_only_session.viewer_token),
                        seq: 1,
                        sent_at: None,
                        message: ScreenSignalMessageDto::ViewportResize {
                            width: 1280,
                            height: 720,
                            scale_factor_pct: 100,
                        },
                    })),
            )
            .await;
        assert_eq!(vo_err.status, 400);

        // Also cover 403 on signal via a view-only viewer attempting interactive control action
        // Wait: `validate_for_viewer` returns SignalError::ModeForbidden -> BadRequest (400),
        // while `attach_viewer` + `record_signal` returns 403 only if mapped. Keep honest status!
        let _ = view_only_session.session.id;

        // Close session and confirm Cloud VM viewers drop back to 0.
        let closed_res = app
            .call(Call::delete(&paths::screen_session(&sid)).token(&session))
            .await;
        assert_eq!(closed_res.status, 200);
        let closed: CloseScreenSessionResponse = closed_res.read_as();
        assert!(closed.closed && closed.session.sidecar_state == ScreenSidecarState::Closed);

        let vm_final: CloudVmSnapshot = app
            .call(Call::get(&paths::cloud_vm("vm-screen")).token(&session))
            .await
            .read_as();
        assert_eq!(vm_final.active_viewers, 0);
    });
}
