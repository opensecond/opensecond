//! Zero-open-ports cloud VM lifecycle calls (`/api/cloud/vms/*`,
//! [`opensecond_api::cloud_vm`]).

use opensecond_api::cloud_vm::{
    CloudVmActionResponse, CloudVmActivityRequest, CloudVmSleepRequest, CloudVmSnapshot,
    CloudVmWakeRequest, CloudVmsPage, CreateCloudVmRequest, DeleteCloudVmResponse,
};
use opensecond_api::paths;

use crate::{Client, Error, exchange};

fn validate_vm_id(id: &str) -> Result<(), Error> {
    if id.is_empty()
        || id.contains("..")
        || id.contains(['/', '\\', '?', '#'])
        || id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(Error::InvalidPath(paths::cloud_vm(id)));
    }
    Ok(())
}

impl Client {
    /// Lists tracked zero-open-ports cloud VMs (`GET /api/cloud/vms`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`] or transport/decode errors.
    pub fn cloud_vms(&self) -> Result<CloudVmsPage, Error> {
        exchange::json(self.get(paths::CLOUD_VMS, "")?)
    }

    /// Registers a validated zero-open-ports cloud VM (`POST /api/cloud/vms`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`] 400/409, or transport/decode errors.
    pub fn create_cloud_vm(
        &self,
        request: &CreateCloudVmRequest,
    ) -> Result<CloudVmSnapshot, Error> {
        exchange::json(self.post(paths::CLOUD_VMS, request)?)
    }

    /// Reads one cloud VM snapshot (`GET /api/cloud/vms/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn cloud_vm(&self, id: &str) -> Result<CloudVmSnapshot, Error> {
        validate_vm_id(id)?;
        exchange::json(self.get(&paths::cloud_vm(id), "")?)
    }

    /// Wakes a sleeping or hibernated cloud VM (`POST /api/cloud/vms/{id}/wake`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/404/409, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn wake_cloud_vm(
        &self,
        id: &str,
        request: &CloudVmWakeRequest,
    ) -> Result<CloudVmActionResponse, Error> {
        validate_vm_id(id)?;
        exchange::json(self.post(&paths::cloud_vm_wake(id), request)?)
    }

    /// Requests display sleep or VM hibernation (`POST /api/cloud/vms/{id}/sleep`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/404/409, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn sleep_cloud_vm(
        &self,
        id: &str,
        request: &CloudVmSleepRequest,
    ) -> Result<CloudVmActionResponse, Error> {
        validate_vm_id(id)?;
        exchange::json(self.post(&paths::cloud_vm_sleep(id), request)?)
    }

    /// Records activity or ticks idle timers (`POST /api/cloud/vms/{id}/activity`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/404/409, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn cloud_vm_activity(
        &self,
        id: &str,
        request: &CloudVmActivityRequest,
    ) -> Result<CloudVmActionResponse, Error> {
        validate_vm_id(id)?;
        exchange::json(self.post(&paths::cloud_vm_activity(id), request)?)
    }

    /// Shuts down and removes a cloud VM (`DELETE /api/cloud/vms/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn delete_cloud_vm(&self, id: &str) -> Result<DeleteCloudVmResponse, Error> {
        validate_vm_id(id)?;
        exchange::json(self.delete(&paths::cloud_vm(id))?)
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, SystemTime};

    use opensecond_api::auth::{AccessToken, RefreshToken};
    use opensecond_api::cloud_vm::{
        CloudVmActivityKind, CloudVmClaimConfig, CloudVmClaimDelivery, CloudVmRelayUplink,
        CloudVmSleepMode, CloudVmState, CloudVmTransitionView, CloudVmVolumeEncryption,
        CloudVmWakeReason,
    };
    use opensecond_api::ids::InstallId;
    use opensecond_api::time::Timestamp;
    use tiny_http::{Header, Method, Response, Server};

    use crate::{ClientConfig, MemorySessionStore, Session, SessionTokens};

    use super::*;

    fn signed_in_store() -> MemorySessionStore {
        MemorySessionStore::with_session(Session {
            install: InstallId::new("zr-test-install"),
            tokens: Some(SessionTokens {
                access: AccessToken::new("access-test-token"),
                refresh: RefreshToken::new("refresh-test-token"),
                device: None,
                access_expires: SystemTime::now() + Duration::from_secs(3600),
            }),
        })
    }

    fn sample_vm(state: CloudVmState) -> CloudVmSnapshot {
        CloudVmSnapshot {
            id: "vm-cloud-01".to_owned(),
            hostname: "cloud-vm-01".to_owned(),
            state,
            open_inbound_ports: Vec::new(),
            zero_open_ports: true,
            ssh_disabled: true,
            relay_endpoint: "wss://relay.opensecond.example/v1/uplink".to_owned(),
            encryption_mode: "luks2_local_keyfile".to_owned(),
            has_display: true,
            display_bind: Some("127.0.0.1:8080".to_owned()),
            display_width: Some(1440),
            display_height: Some(900),
            display_max_fps: Some(30),
            display_webrtc: true,
            active_tasks: 0,
            active_viewers: 0,
            is_billed_compute: state != CloudVmState::Hibernated,
            can_hibernate: state == CloudVmState::Running,
            display_idle_timeout_secs: 120,
            true_idle_timeout_secs: 900,
            cloud_init_bytes: 2048,
            created_at: Timestamp::new("2026-12-22T12:00:00.000Z"),
            updated_at: Timestamp::new("2026-12-22T12:00:00.000Z"),
        }
    }

    fn action_reply(previous: CloudVmState, current: CloudVmState) -> CloudVmActionResponse {
        CloudVmActionResponse {
            vm: sample_vm(current),
            transition: CloudVmTransitionView {
                previous,
                current,
                state_changed: previous != current,
                commands: Vec::new(),
                notices: Vec::new(),
            },
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "single sequential HTTP fixture verifies all seven Cloud VM client endpoints"
    )]
    fn cloud_vm_client_methods_roundtrip() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let base_url = format!("http://{addr}");

        let handle = thread::spawn(move || {
            for _ in 0..7 {
                let req = server.recv().unwrap();
                let body = match (req.method(), req.url()) {
                    (&Method::Post, "/api/cloud/vms")
                    | (&Method::Get, "/api/cloud/vms/vm-cloud-01") => {
                        serde_json::to_string(&sample_vm(CloudVmState::Running)).unwrap()
                    }
                    (&Method::Get, "/api/cloud/vms") => serde_json::to_string(&CloudVmsPage {
                        vms: vec![sample_vm(CloudVmState::Running)],
                    })
                    .unwrap(),
                    (&Method::Post, "/api/cloud/vms/vm-cloud-01/sleep") => serde_json::to_string(
                        &action_reply(CloudVmState::Running, CloudVmState::Hibernated),
                    )
                    .unwrap(),
                    (&Method::Post, "/api/cloud/vms/vm-cloud-01/wake") => serde_json::to_string(
                        &action_reply(CloudVmState::Hibernated, CloudVmState::Running),
                    )
                    .unwrap(),
                    (&Method::Post, "/api/cloud/vms/vm-cloud-01/activity") => {
                        serde_json::to_string(&action_reply(
                            CloudVmState::Running,
                            CloudVmState::Running,
                        ))
                        .unwrap()
                    }
                    (&Method::Delete, "/api/cloud/vms/vm-cloud-01") => {
                        serde_json::to_string(&DeleteCloudVmResponse {
                            id: "vm-cloud-01".to_owned(),
                            deleted: true,
                            final_state: CloudVmState::Destroyed,
                        })
                        .unwrap()
                    }
                    other => panic!("unexpected request: {other:?}"),
                };
                let res = Response::from_string(body)
                    .with_status_code(200)
                    .with_header(Header::from_bytes("Content-Type", "application/json").unwrap());
                req.respond(res).unwrap();
            }
        });

        let client =
            Client::new(&ClientConfig::new(&base_url).unwrap(), signed_in_store()).unwrap();

        let created = client
            .create_cloud_vm(&CreateCloudVmRequest {
                id: "vm-cloud-01".to_owned(),
                hostname: "cloud-vm-01".to_owned(),
                relay_uplink: CloudVmRelayUplink {
                    endpoint: "wss://relay.opensecond.example/v1/uplink".to_owned(),
                    relay_public_key: None,
                    region_hint: None,
                    keepalive_secs: None,
                    max_streams: None,
                },
                claim: CloudVmClaimConfig {
                    claim_id: "claim-abc12345".to_owned(),
                    delivery: CloudVmClaimDelivery::Stdin,
                    ttl_secs: None,
                },
                volume_encryption: CloudVmVolumeEncryption::Luks2LocalKeyfile,
                display_sidecar: None,
                enable_runner: true,
                block_metadata_service: true,
                opensecond_version: None,
                public_inbound_ports: Vec::new(),
                sleep_policy: None,
                start_running: true,
            })
            .unwrap();
        assert!(created.zero_open_ports);
        assert_eq!(client.cloud_vms().unwrap().vms.len(), 1);
        assert_eq!(client.cloud_vm("vm-cloud-01").unwrap().id, "vm-cloud-01");
        assert_eq!(
            client
                .sleep_cloud_vm(
                    "vm-cloud-01",
                    &CloudVmSleepRequest {
                        mode: CloudVmSleepMode::Hibernate,
                        complete_immediately: true,
                    },
                )
                .unwrap()
                .vm
                .state,
            CloudVmState::Hibernated
        );
        assert_eq!(
            client
                .wake_cloud_vm(
                    "vm-cloud-01",
                    &CloudVmWakeRequest {
                        reason: Some(CloudVmWakeReason::KnockToWake),
                        complete_immediately: true,
                    },
                )
                .unwrap()
                .vm
                .state,
            CloudVmState::Running
        );
        assert!(
            client
                .cloud_vm_activity(
                    "vm-cloud-01",
                    &CloudVmActivityRequest {
                        kind: CloudVmActivityKind::Mutating,
                        advance_seconds: None,
                    },
                )
                .is_ok()
        );
        assert!(client.delete_cloud_vm("vm-cloud-01").unwrap().deleted);
        assert!(client.cloud_vm("../bad").is_err());

        handle.join().unwrap();
    }
}
