//! Self-hosted server provisioning calls (`/api/provisioning/*`,
//! [`opensecond_api::provisioning`]).

use std::io::BufReader;

use opensecond_api::paths;
use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DeleteProvisionRunResponse, DestroyProvisionRunRequest,
    DestroyProvisionRunResponse, PROVIDER_API_TOKEN_HEADER, ProvisionProgressEvent,
    ProvisionProvidersResponse, ProvisionRunSnapshot, ProvisionRunsPage, RenderProvisionRequest,
    RenderProvisionResponse,
};

use crate::live;
use crate::transport::{TransportError, TransportErrorKind};
use crate::{Client, Error, exchange};

fn validate_run_id(id: &str) -> Result<(), Error> {
    if id.is_empty()
        || id.contains(['/', '\\', '?', '#'])
        || id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(Error::InvalidPath(paths::provisioning_run(id)));
    }
    Ok(())
}

impl Client {
    /// Lists curated self-hosting providers and allow-listed regions/sizes
    /// (`GET /api/provisioning/providers`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`] or transport/decode errors.
    pub fn provisioning_providers(&self) -> Result<ProvisionProvidersResponse, Error> {
        exchange::json(self.get(paths::PROVISIONING_PROVIDERS, "")?)
    }

    /// Renders deterministic hardened cloud-init YAML and/or generic Linux install command
    /// (`POST /api/provisioning/render`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`] 400 on invalid spec, or transport/decode
    /// errors.
    pub fn render_provisioning(
        &self,
        request: &RenderProvisionRequest,
    ) -> Result<RenderProvisionResponse, Error> {
        exchange::json(self.post(paths::PROVISIONING_RENDER, request)?)
    }

    /// Launches an asynchronous rollback-first cloud provisioning run
    /// (`POST /api/provisioning/runs`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`] 400 on invalid spec or token, or
    /// transport/decode errors.
    pub fn start_provisioning_run(
        &self,
        request: &CreateProvisionRunRequest,
    ) -> Result<ProvisionRunSnapshot, Error> {
        exchange::json(self.post(paths::PROVISIONING_RUNS, request)?)
    }

    /// Lists non-secret provisioning runs ordered newest-first (`GET /api/provisioning/runs`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`] or transport/decode errors.
    pub fn provisioning_runs(&self) -> Result<ProvisionRunsPage, Error> {
        exchange::json(self.get(paths::PROVISIONING_RUNS, "")?)
    }

    /// Reads the latest snapshot of provisioning run `id` (`GET /api/provisioning/runs/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404 when not found, [`Error::SignInRequired`],
    /// or transport/decode errors.
    pub fn provisioning_run(&self, id: &str) -> Result<ProvisionRunSnapshot, Error> {
        validate_run_id(id)?;
        exchange::json(self.get(&paths::provisioning_run(id), "")?)
    }

    /// Follows streaming provisioning progress events (`GET /api/provisioning/runs/{id}/events`)
    /// until the stream closes, returning the last event observed.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404 when not found, [`Error::SignInRequired`],
    /// [`Error::Protocol`], or transport errors.
    pub fn follow_provisioning_run(
        &self,
        id: &str,
        mut on_event: impl FnMut(ProvisionProgressEvent),
    ) -> Result<Option<ProvisionProgressEvent>, Error> {
        validate_run_id(id)?;
        let response = self.get_stream(&paths::provisioning_run_events(id), "")?;
        let mut last = None;
        let _end = live::follow_events(
            BufReader::new(response.into_body()),
            self.or_stopped(|| false),
            |event: ProvisionProgressEvent| {
                last = Some(event.clone());
                on_event(event);
            },
        )?;
        Ok(last)
    }

    /// Cancels an active run or destroys the cloud server created by run `id`
    /// (`POST /api/provisioning/runs/{id}/destroy`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/404/502, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn destroy_provisioning_run(
        &self,
        id: &str,
        request: &DestroyProvisionRunRequest,
    ) -> Result<DestroyProvisionRunResponse, Error> {
        validate_run_id(id)?;
        exchange::json(self.post(&paths::provisioning_run_destroy(id), request)?)
    }

    /// Removes provisioning run `id` (`DELETE /api/provisioning/runs/{id}`), optionally passing
    /// `api_token` in the sensitive `x-provider-api-token` header to destroy an active server
    /// first.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/404/409/502, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn delete_provisioning_run(
        &self,
        id: &str,
        api_token: Option<&str>,
    ) -> Result<DeleteProvisionRunResponse, Error> {
        validate_run_id(id)?;
        let mut extra = Vec::new();
        if let Some(tok) = api_token {
            let mut value = http::HeaderValue::try_from(tok).map_err(|_| {
                TransportError::new("provider API token contains invalid header characters")
                    .with_kind(TransportErrorKind::NotSent)
            })?;
            value.set_sensitive(true);
            extra.push((
                http::HeaderName::from_static(PROVIDER_API_TOKEN_HEADER),
                value,
            ));
        }
        exchange::json(self.delete_with_headers(&paths::provisioning_run(id), &extra)?)
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, SystemTime};

    use opensecond_api::auth::{AccessToken, RefreshToken};
    use opensecond_api::ids::InstallId;
    use opensecond_api::provisioning::{
        PROVISIONING_EVENT, ProvisionProgressKind, ProvisionProvider, ProvisionProviderCatalog,
        ProvisionSpecSummary, ProvisionStage,
    };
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

    fn sample_snapshot(stage: ProvisionStage, destroyed: bool) -> ProvisionRunSnapshot {
        ProvisionRunSnapshot {
            id: "prov_test_1".to_owned(),
            spec: ProvisionSpecSummary {
                provider: ProvisionProvider::Hetzner,
                region: "ash".to_owned(),
                size: "cpx21".to_owned(),
                hostname: "opensecond.example.com".to_owned(),
                ssh_key_count: 1,
                join_primary: false,
                enable_encrypted_data_volume: true,
                enable_backups: false,
                opensecond_version: None,
                auto_delete_on_failure: true,
            },
            stage,
            server_id: Some("42".to_owned()),
            ipv4: Some("203.0.113.10".to_owned()),
            destroyed,
            started_at: "2026-12-17T12:00:00Z".to_owned(),
            updated_at: "2026-12-17T12:00:01Z".to_owned(),
            finished_at: stage
                .is_terminal()
                .then(|| "2026-12-17T12:00:01Z".to_owned()),
            destroyed_at: destroyed.then(|| "2026-12-17T12:00:02Z".to_owned()),
            error: None,
            rollback: None,
            join_transfer: None,
            events: Vec::new(),
        }
    }

    fn mock_sse_body() -> String {
        let ev1 = ProvisionProgressEvent {
            run_id: "prov_test_1".to_owned(),
            sequence: 0,
            stage: ProvisionStage::Validating,
            elapsed_ms: 0,
            server_id: None,
            ipv4: None,
            event: ProvisionProgressKind::Entered,
            timestamp: "2026-12-17T12:00:00Z".to_owned(),
        };
        let ev2 = ProvisionProgressEvent {
            run_id: "prov_test_1".to_owned(),
            sequence: 1,
            stage: ProvisionStage::Ready,
            elapsed_ms: 420,
            server_id: Some("42".to_owned()),
            ipv4: Some("203.0.113.10".to_owned()),
            event: ProvisionProgressKind::Entered,
            timestamp: "2026-12-17T12:00:01Z".to_owned(),
        };
        format!(
            "id: 0\nevent: {PROVISIONING_EVENT}\ndata: {}\n\nid: 1\nevent: {PROVISIONING_EVENT}\ndata: {}\n\n",
            serde_json::to_string(&ev1).unwrap(),
            serde_json::to_string(&ev2).unwrap(),
        )
    }

    fn route_mock_request(req: &mut tiny_http::Request) -> (u16, &'static str, String) {
        let mut raw_body = String::new();
        req.as_reader().read_to_string(&mut raw_body).unwrap();

        match (req.method(), req.url()) {
            (&Method::Get, paths::PROVISIONING_PROVIDERS) => {
                let resp = ProvisionProvidersResponse {
                    providers: vec![ProvisionProviderCatalog {
                        provider: ProvisionProvider::Hetzner,
                        display_name: "Hetzner Cloud".to_owned(),
                        has_api: true,
                        default_image: Some("ubuntu-24.04".to_owned()),
                        token_env_var: Some("HCLOUD_TOKEN".to_owned()),
                        regions: Vec::new(),
                        sizes: Vec::new(),
                    }],
                    open_tcp_ports: vec![22, 80, 443],
                    max_user_data_bytes: 32 * 1024,
                    supported_ssh_key_types: vec!["ssh-ed25519".to_owned()],
                };
                (
                    200,
                    "application/json",
                    serde_json::to_string(&resp).unwrap(),
                )
            }
            (&Method::Post, paths::PROVISIONING_RENDER) => {
                let resp = RenderProvisionResponse {
                    provider: ProvisionProvider::GenericLinux,
                    cloud_init: None,
                    cloud_init_bytes: None,
                    install_command: Some(
                        "curl -fsSL --proto '=https' --tlsv1.2 'https://github.com/opensecond/opensecond/releases/latest/download/install-server.sh' | sudo sh".to_owned(),
                    ),
                    open_tcp_ports: vec![22, 80, 443],
                    join_transfer: None,
                };
                (
                    200,
                    "application/json",
                    serde_json::to_string(&resp).unwrap(),
                )
            }
            (&Method::Post, paths::PROVISIONING_RUNS) => (
                202,
                "application/json",
                serde_json::to_string(&sample_snapshot(ProvisionStage::Validating, false)).unwrap(),
            ),
            (&Method::Get, paths::PROVISIONING_RUNS) => {
                let page = ProvisionRunsPage {
                    runs: vec![sample_snapshot(ProvisionStage::Ready, false)],
                };
                (
                    200,
                    "application/json",
                    serde_json::to_string(&page).unwrap(),
                )
            }
            (&Method::Get, "/api/provisioning/runs/prov_test_1") => (
                200,
                "application/json",
                serde_json::to_string(&sample_snapshot(ProvisionStage::Ready, false)).unwrap(),
            ),
            (&Method::Get, "/api/provisioning/runs/prov_test_1/events") => {
                (200, "text/event-stream", mock_sse_body())
            }
            (&Method::Post, "/api/provisioning/runs/prov_test_1/destroy") => {
                let resp = DestroyProvisionRunResponse {
                    id: "prov_test_1".to_owned(),
                    destroyed: true,
                    canceled: false,
                    server_id: Some("42".to_owned()),
                    run: sample_snapshot(ProvisionStage::Ready, true),
                };
                (
                    200,
                    "application/json",
                    serde_json::to_string(&resp).unwrap(),
                )
            }
            (&Method::Delete, "/api/provisioning/runs/prov_test_1") => {
                let header_val = req
                    .headers()
                    .iter()
                    .find(|h| {
                        h.field
                            .as_str()
                            .as_str()
                            .eq_ignore_ascii_case(PROVIDER_API_TOKEN_HEADER)
                    })
                    .map(|h| h.value.as_str().to_owned());
                assert_eq!(header_val.as_deref(), Some("hcloud-test-token-placeholder"));
                let resp = DeleteProvisionRunResponse {
                    id: "prov_test_1".to_owned(),
                    deleted: true,
                    destroyed_server_id: Some("42".to_owned()),
                };
                (
                    200,
                    "application/json",
                    serde_json::to_string(&resp).unwrap(),
                )
            }
            other => panic!("unexpected request: {other:?}"),
        }
    }

    fn spawn_mock_provisioning_server() -> (String, thread::JoinHandle<()>) {
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let base_url = format!("http://{addr}");

        let handle = thread::spawn(move || {
            for _ in 0..8 {
                let mut req = server.recv().unwrap();
                let (status, content_type, body) = route_mock_request(&mut req);
                let response = Response::from_string(body)
                    .with_status_code(status)
                    .with_header(Header::from_bytes("Content-Type", content_type).unwrap());
                req.respond(response).unwrap();
            }
        });
        (base_url, handle)
    }

    #[test]
    fn provisioning_client_methods_and_sse_roundtrip() {
        let (base_url, handle) = spawn_mock_provisioning_server();
        let client =
            Client::new(&ClientConfig::new(&base_url).unwrap(), signed_in_store()).unwrap();

        let catalog = client.provisioning_providers().unwrap();
        assert_eq!(catalog.providers.len(), 1);
        assert_eq!(catalog.open_tcp_ports, [22, 80, 443]);

        let rendered = client
            .render_provisioning(&RenderProvisionRequest {
                provider: ProvisionProvider::GenericLinux,
                region: None,
                size: None,
                hostname: None,
                ssh_public_keys: Vec::new(),
                join_primary: false,
                join_primary_code: None,
                join_primary_ttl_seconds: None,
                include_machine_key: false,
                enable_encrypted_data_volume: false,
                enable_backups: false,
                opensecond_version: None,
                installer_url: None,
            })
            .unwrap();
        assert!(rendered.install_command.unwrap().ends_with("| sudo sh"));

        let run = client
            .start_provisioning_run(&CreateProvisionRunRequest {
                provider: ProvisionProvider::Hetzner,
                api_token: "hcloud-test-token-placeholder".to_owned(),
                region: "ash".to_owned(),
                size: "cpx21".to_owned(),
                hostname: "opensecond.example.com".to_owned(),
                ssh_public_keys: vec!["ssh-ed25519 AAAA ops@example.com".to_owned()],
                join_primary: false,
                join_primary_code: None,
                join_primary_ttl_seconds: None,
                include_machine_key: false,
                enable_encrypted_data_volume: true,
                enable_backups: false,
                opensecond_version: None,
                auto_delete_on_failure: Some(true),
            })
            .unwrap();
        assert_eq!(run.id, "prov_test_1");

        let list = client.provisioning_runs().unwrap();
        assert_eq!(list.runs.len(), 1);
        assert_eq!(
            client.provisioning_run("prov_test_1").unwrap().id,
            "prov_test_1"
        );

        let mut stages = Vec::new();
        let final_event = client
            .follow_provisioning_run("prov_test_1", |ev| stages.push(ev.stage))
            .unwrap();
        assert_eq!(stages, [ProvisionStage::Validating, ProvisionStage::Ready]);
        assert_eq!(final_event.unwrap().ipv4.as_deref(), Some("203.0.113.10"));

        let destroyed = client
            .destroy_provisioning_run(
                "prov_test_1",
                &DestroyProvisionRunRequest {
                    api_token: Some("hcloud-test-token-placeholder".to_owned()),
                },
            )
            .unwrap();
        assert!(destroyed.destroyed);

        let deleted = client
            .delete_provisioning_run("prov_test_1", Some("hcloud-test-token-placeholder"))
            .unwrap();
        assert!(deleted.deleted);
        assert!(client.provisioning_run("../bad").is_err());

        handle.join().unwrap();
    }
}
