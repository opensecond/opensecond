//! Route and lifecycle integration tests for `/api/cloud/vms/*`.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests assert explicit HTTP statuses and JSON payloads"
)]

use opensecond_api::cloud_vm::{
    CloudVmActionResponse, CloudVmActivityKind, CloudVmActivityRequest, CloudVmClaimConfig,
    CloudVmClaimDelivery, CloudVmDisplayConfig, CloudVmRelayUplink, CloudVmSidecarBind,
    CloudVmSleepMode, CloudVmSleepRequest, CloudVmSnapshot, CloudVmState, CloudVmVolumeEncryption,
    CloudVmWakeReason, CloudVmWakeRequest, CloudVmsPage, CreateCloudVmRequest,
    DeleteCloudVmResponse,
};
use opensecond_api::paths;
use opensecond_api::state::State;
use serde_json::{Value, json};

use crate::common::{Call, TestApp};

fn val(body: &impl serde::Serialize) -> Value {
    serde_json::to_value(body).unwrap()
}

fn sample_request(id: &str, ports: Vec<u16>) -> CreateCloudVmRequest {
    CreateCloudVmRequest {
        id: id.to_owned(),
        hostname: "cloud-vm-01".to_owned(),
        relay_uplink: CloudVmRelayUplink {
            endpoint: "wss://relay.opensecond.example/v1/uplink".to_owned(),
            relay_public_key: None,
            region_hint: Some("iad".to_owned()),
            keepalive_secs: Some(30),
            max_streams: Some(256),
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
        public_inbound_ports: ports,
        sleep_policy: None,
        start_running: true,
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "single integration test exercises every Cloud VM route and OpenAPI status code"
)]
pub(crate) fn cloud_vm_lifecycle_and_zero_open_ports() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let app = TestApp::new().await;
        let session = app.sign_in().await;

        // 401 without session across every route.
        for call in [
            Call::get(paths::CLOUD_VMS),
            Call::post(paths::CLOUD_VMS).json(&val(&sample_request("vm-01", vec![]))),
            Call::get(&paths::cloud_vm("vm-01")),
            Call::post(&paths::cloud_vm_wake("vm-01")).json(&val(&CloudVmWakeRequest::default())),
            Call::post(&paths::cloud_vm_sleep("vm-01")).json(&val(&CloudVmSleepRequest::default())),
            Call::post(&paths::cloud_vm_activity("vm-01")).json(&val(&CloudVmActivityRequest {
                kind: CloudVmActivityKind::Mutating,
                advance_seconds: None,
            })),
            Call::delete(&paths::cloud_vm("vm-01")),
        ] {
            assert_eq!(app.call(call).await.status, 401);
        }

        // 400 when any inbound port is requested.
        let bad_port = app
            .call(
                Call::post(paths::CLOUD_VMS)
                    .token(&session)
                    .json(&val(&sample_request("vm-bad", vec![22]))),
            )
            .await;
        assert_eq!(bad_port.status, 400);

        // 404 on unknown VM.
        assert_eq!(
            app.call(Call::get(&paths::cloud_vm("missing")).token(&session))
                .await
                .status,
            404
        );
        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_wake("missing"))
                    .token(&session)
                    .json(&val(&CloudVmWakeRequest::default()))
            )
            .await
            .status,
            404
        );
        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_sleep("missing"))
                    .token(&session)
                    .json(&val(&CloudVmSleepRequest::default()))
            )
            .await
            .status,
            404
        );
        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_activity("missing"))
                    .token(&session)
                    .json(&val(&CloudVmActivityRequest {
                        kind: CloudVmActivityKind::Tick,
                        advance_seconds: None,
                    }))
            )
            .await
            .status,
            404
        );
        assert_eq!(
            app.call(Call::delete(&paths::cloud_vm("missing")).token(&session))
                .await
                .status,
            404
        );

        // 400 malformed bodies for wake / sleep / activity.
        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_wake("vm-01"))
                    .token(&session)
                    .json(&json!({ "reason": "not_a_reason" }))
            )
            .await
            .status,
            400
        );
        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_sleep("vm-01"))
                    .token(&session)
                    .json(&json!({ "mode": "deep_freeze" }))
            )
            .await
            .status,
            400
        );
        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_activity("vm-01"))
                    .token(&session)
                    .json(&json!({ "kind": "unknown" }))
            )
            .await
            .status,
            400
        );

        // 201 create + 409 duplicate.
        let created = app
            .call(
                Call::post(paths::CLOUD_VMS)
                    .token(&session)
                    .json(&val(&sample_request("vm-01", vec![]))),
            )
            .await;
        assert_eq!(created.status, 201);
        let vm: CloudVmSnapshot = created.read_as();
        assert!(vm.zero_open_ports && vm.open_inbound_ports.is_empty());
        assert_eq!(
            app.call(
                Call::post(paths::CLOUD_VMS)
                    .token(&session)
                    .json(&val(&sample_request("vm-01", vec![])))
            )
            .await
            .status,
            409
        );

        // 200 list, get, and additive GET /api/state summary.
        let list: CloudVmsPage = app
            .call(Call::get(paths::CLOUD_VMS).token(&session))
            .await
            .read_as();
        assert_eq!(list.vms.len(), 1);
        let got = app
            .call(Call::get(&paths::cloud_vm("vm-01")).token(&session))
            .await;
        assert_eq!(got.status, 200);
        let state: State = app
            .call(Call::get(paths::STATE).token(&session))
            .await
            .read_as();
        let summary = state.cloud_vms.expect("cloudVms summary present");
        assert_eq!(summary.total, 1);
        assert_eq!(summary.running, 1);
        assert!(summary.zero_open_ports);

        // Display sleep -> hibernate -> 409 mutating activity while hibernated -> wake.
        let d_sleep: CloudVmActionResponse = app
            .call(
                Call::post(&paths::cloud_vm_sleep("vm-01"))
                    .token(&session)
                    .json(&val(&CloudVmSleepRequest {
                        mode: CloudVmSleepMode::Display,
                        complete_immediately: true,
                    })),
            )
            .await
            .read_as();
        assert_eq!(d_sleep.vm.state, CloudVmState::DisplayAsleep);

        let h_sleep: CloudVmActionResponse = app
            .call(
                Call::post(&paths::cloud_vm_sleep("vm-01"))
                    .token(&session)
                    .json(&val(&CloudVmSleepRequest {
                        mode: CloudVmSleepMode::Hibernate,
                        complete_immediately: true,
                    })),
            )
            .await
            .read_as();
        assert_eq!(h_sleep.vm.state, CloudVmState::Hibernated);

        assert_eq!(
            app.call(
                Call::post(&paths::cloud_vm_activity("vm-01"))
                    .token(&session)
                    .json(&val(&CloudVmActivityRequest {
                        kind: CloudVmActivityKind::Mutating,
                        advance_seconds: None,
                    }))
            )
            .await
            .status,
            409
        );

        let woke: CloudVmActionResponse = app
            .call(
                Call::post(&paths::cloud_vm_wake("vm-01"))
                    .token(&session)
                    .json(&val(&CloudVmWakeRequest {
                        reason: Some(CloudVmWakeReason::KnockToWake),
                        complete_immediately: true,
                    })),
            )
            .await
            .read_as();
        assert_eq!(woke.vm.state, CloudVmState::Running);

        let tick: CloudVmActionResponse = app
            .call(
                Call::post(&paths::cloud_vm_activity("vm-01"))
                    .token(&session)
                    .json(&val(&CloudVmActivityRequest {
                        kind: CloudVmActivityKind::Tick,
                        advance_seconds: Some(121),
                    })),
            )
            .await
            .read_as();
        assert_eq!(tick.vm.state, CloudVmState::DisplayAsleep);

        let deleted = app
            .call(Call::delete(&paths::cloud_vm("vm-01")).token(&session))
            .await;
        assert_eq!(deleted.status, 200);
        let body: DeleteCloudVmResponse = deleted.read_as();
        assert!(body.deleted && body.final_state == CloudVmState::Destroyed);
    });
}
