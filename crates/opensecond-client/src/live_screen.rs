//! Live-screen session and `Selkies` signaling calls (`/api/screen/sessions/*`,
//! [`opensecond_api::live_screen`]).

use opensecond_api::live_screen::{
    CloseScreenSessionResponse, CreateScreenSessionRequest, CreateScreenSessionResponse,
    ScreenControlActionRequest, ScreenControlActionResponse, ScreenSessionSnapshot,
    ScreenSessionsPage, ScreenSignalRequest, ScreenSignalResponse,
};
use opensecond_api::paths;

use crate::{Client, Error, exchange};

fn validate_session_id(id: &str) -> Result<(), Error> {
    if id.is_empty()
        || id.contains("..")
        || id.contains(['/', '\\', '?', '#'])
        || id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(Error::InvalidPath(paths::screen_session(id)));
    }
    Ok(())
}

impl Client {
    /// Lists live-screen sessions (`GET /api/screen/sessions`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`] or transport/decode errors.
    pub fn screen_sessions(&self) -> Result<ScreenSessionsPage, Error> {
        exchange::json(self.get(paths::SCREEN_SESSIONS, "")?)
    }

    /// Opens a live-screen session and mints a single-use viewer token
    /// (`POST /api/screen/sessions`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`] 400/404, or transport/decode errors.
    pub fn create_screen_session(
        &self,
        request: &CreateScreenSessionRequest,
    ) -> Result<CreateScreenSessionResponse, Error> {
        exchange::json(self.post(paths::SCREEN_SESSIONS, request)?)
    }

    /// Reads one live-screen session snapshot (`GET /api/screen/sessions/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn screen_session(&self, id: &str) -> Result<ScreenSessionSnapshot, Error> {
        validate_session_id(id)?;
        exchange::json(self.get(&paths::screen_session(id), "")?)
    }

    /// Redeems a single-use viewer token and sends a validated `Selkies` signaling message
    /// (`POST /api/screen/sessions/{id}/signal`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/401/403/404/409, [`Error::SignInRequired`],
    /// or transport/decode errors.
    pub fn send_screen_signal(
        &self,
        id: &str,
        request: &ScreenSignalRequest,
    ) -> Result<ScreenSignalResponse, Error> {
        validate_session_id(id)?;
        exchange::json(self.post(&paths::screen_session_signal(id), request)?)
    }

    /// Immediately takes input control as the human owner
    /// (`POST /api/screen/sessions/{id}/takeover`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/401/403/404/409, [`Error::SignInRequired`],
    /// or transport/decode errors.
    pub fn takeover_screen_session(
        &self,
        id: &str,
        request: &ScreenControlActionRequest,
    ) -> Result<ScreenControlActionResponse, Error> {
        validate_session_id(id)?;
        exchange::json(self.post(&paths::screen_session_takeover(id), request)?)
    }

    /// Releases human-owner input control back to the previously preempted controller
    /// (`POST /api/screen/sessions/{id}/handback`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 400/403/404/409, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn handback_screen_session(
        &self,
        id: &str,
        request: &ScreenControlActionRequest,
    ) -> Result<ScreenControlActionResponse, Error> {
        validate_session_id(id)?;
        exchange::json(self.post(&paths::screen_session_handback(id), request)?)
    }

    /// Closes a live-screen session (`DELETE /api/screen/sessions/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404, [`Error::SignInRequired`], or
    /// transport/decode errors.
    pub fn close_screen_session(&self, id: &str) -> Result<CloseScreenSessionResponse, Error> {
        validate_session_id(id)?;
        exchange::json(self.delete(&paths::screen_session(id))?)
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, SystemTime};

    use opensecond_api::auth::{AccessToken, RefreshToken};
    use opensecond_api::ids::InstallId;
    use opensecond_api::live_screen::{
        LIVE_SCREEN_TRANSPORT, ScreenAccessMode, ScreenControlState, ScreenPrincipalDto,
        ScreenPrincipalKind, ScreenSidecarState, ScreenSignalMessageDto,
        ScreenViewerTokenClaimsDto, SignedViewerTokenDto,
    };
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

    fn sample_session(
        control_state: ScreenControlState,
        sidecar_state: ScreenSidecarState,
    ) -> ScreenSessionSnapshot {
        ScreenSessionSnapshot {
            id: "sess-1".to_owned(),
            vm_id: "vm-cloud-01".to_owned(),
            owner: "owner".to_owned(),
            sidecar_state,
            display_bind: "127.0.0.1:8080".to_owned(),
            width: 1440,
            height: 900,
            max_fps: 30,
            enable_webrtc: true,
            control_state,
            active_controller: (control_state == ScreenControlState::OwnerInControl)
                .then(|| "owner-tab".to_owned()),
            active_controller_principal: None,
            preempted_controller: None,
            active_viewer_count: usize::from(sidecar_state == ScreenSidecarState::Running),
            max_concurrent_viewers: 4,
            viewers: Vec::new(),
            created_at: Timestamp::new("2026-12-22T12:00:00.000Z"),
            updated_at: Timestamp::new("2026-12-22T12:00:00.000Z"),
        }
    }

    fn sample_token() -> SignedViewerTokenDto {
        SignedViewerTokenDto {
            claims: ScreenViewerTokenClaimsDto {
                token_id: "tok-1".to_owned(),
                vm_id: "vm-cloud-01".to_owned(),
                session_id: "sess-1".to_owned(),
                viewer_id: "owner-tab".to_owned(),
                principal: ScreenPrincipalDto {
                    kind: ScreenPrincipalKind::Human,
                    id: "owner".to_owned(),
                },
                mode: ScreenAccessMode::Interactive,
                issued_at: 1_000,
                expires_at: 1_120,
            },
            mac: "aa".repeat(32),
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "single sequential HTTP fixture verifies all seven Live Screen client endpoints"
    )]
    fn live_screen_client_methods_roundtrip() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let base_url = format!("http://{addr}");

        let handle = thread::spawn(move || {
            for _ in 0..7 {
                let req = server.recv().unwrap();
                let body = match (req.method(), req.url()) {
                    (&Method::Post, "/api/screen/sessions") => {
                        serde_json::to_string(&CreateScreenSessionResponse {
                            session: sample_session(
                                ScreenControlState::Observing,
                                ScreenSidecarState::Stopped,
                            ),
                            viewer_token: sample_token(),
                            signaling_endpoint: "/api/screen/sessions/sess-1/signal".to_owned(),
                            transport: LIVE_SCREEN_TRANSPORT.to_owned(),
                        })
                        .unwrap()
                    }
                    (&Method::Get, "/api/screen/sessions") => {
                        serde_json::to_string(&ScreenSessionsPage {
                            sessions: vec![sample_session(
                                ScreenControlState::Observing,
                                ScreenSidecarState::Stopped,
                            )],
                        })
                        .unwrap()
                    }
                    (&Method::Get, "/api/screen/sessions/sess-1") => serde_json::to_string(
                        &sample_session(ScreenControlState::Observing, ScreenSidecarState::Stopped),
                    )
                    .unwrap(),
                    (&Method::Post, "/api/screen/sessions/sess-1/signal") => {
                        serde_json::to_string(&ScreenSignalResponse {
                            accepted: true,
                            seq: 1,
                            token_redeemed: true,
                            session: sample_session(
                                ScreenControlState::Observing,
                                ScreenSidecarState::Running,
                            ),
                            reply: Some(ScreenSignalMessageDto::Answer {
                                sdp: "v=0\r\ns=selkies\r\n".to_owned(),
                            }),
                            notices: Vec::new(),
                        })
                        .unwrap()
                    }
                    (&Method::Post, "/api/screen/sessions/sess-1/takeover") => {
                        serde_json::to_string(&ScreenControlActionResponse {
                            session: sample_session(
                                ScreenControlState::OwnerInControl,
                                ScreenSidecarState::Running,
                            ),
                            notices: Vec::new(),
                        })
                        .unwrap()
                    }
                    (&Method::Post, "/api/screen/sessions/sess-1/handback") => {
                        serde_json::to_string(&ScreenControlActionResponse {
                            session: sample_session(
                                ScreenControlState::Observing,
                                ScreenSidecarState::Running,
                            ),
                            notices: Vec::new(),
                        })
                        .unwrap()
                    }
                    (&Method::Delete, "/api/screen/sessions/sess-1") => {
                        serde_json::to_string(&CloseScreenSessionResponse {
                            id: "sess-1".to_owned(),
                            closed: true,
                            session: sample_session(
                                ScreenControlState::Observing,
                                ScreenSidecarState::Closed,
                            ),
                            notices: Vec::new(),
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
            .create_screen_session(&CreateScreenSessionRequest {
                vm_id: "vm-cloud-01".to_owned(),
                viewer_id: Some("owner-tab".to_owned()),
                mode: ScreenAccessMode::Interactive,
                ttl_secs: Some(120),
                display_bind: Some("127.0.0.1:8080".to_owned()),
                width: None,
                height: None,
                max_fps: None,
                enable_webrtc: true,
                max_concurrent_viewers: None,
                attach_agent_viewer_id: None,
                agent_starts_in_control: false,
            })
            .unwrap();
        assert_eq!(created.transport, LIVE_SCREEN_TRANSPORT);
        assert_eq!(client.screen_sessions().unwrap().sessions.len(), 1);
        assert_eq!(client.screen_session("sess-1").unwrap().id, "sess-1");

        let sig = client
            .send_screen_signal(
                "sess-1",
                &ScreenSignalRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: Some(created.viewer_token),
                    seq: 1,
                    sent_at: Some(1_005),
                    message: ScreenSignalMessageDto::Offer {
                        sdp: "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n".to_owned(),
                    },
                },
            )
            .unwrap();
        assert!(sig.accepted && sig.token_redeemed);

        let took = client
            .takeover_screen_session(
                "sess-1",
                &ScreenControlActionRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: None,
                },
            )
            .unwrap();
        assert_eq!(
            took.session.control_state,
            ScreenControlState::OwnerInControl
        );

        let back = client
            .handback_screen_session(
                "sess-1",
                &ScreenControlActionRequest {
                    viewer_id: "owner-tab".to_owned(),
                    viewer_token: None,
                },
            )
            .unwrap();
        assert_eq!(back.session.control_state, ScreenControlState::Observing);
        assert!(client.close_screen_session("sess-1").unwrap().closed);
        assert!(client.screen_session("../bad").is_err());

        handle.join().unwrap();
    }
}
