//! Sealed workspace transfer codes and streaming migration progress calls
//! ([`opensecond_api::workspace`]).

use std::io::BufReader;

use opensecond_api::paths;
use opensecond_api::workspace::{
    StartMigrationRequest, TransferCodeRequest, TransferCodeResponse, WorkspaceMigrationEvent,
    WorkspaceMigrationJob,
};

use crate::live;
use crate::{Client, Error, exchange};

fn validate_migration_id(id: &str) -> Result<(), Error> {
    if id.is_empty()
        || id.contains(['/', '\\', '?', '#'])
        || id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(Error::InvalidPath(paths::workspace_migration(id)));
    }
    Ok(())
}

impl Client {
    /// Mints a short-lived, single-use transfer code bound to an ephemeral AEAD key
    /// (`POST /api/workspace/transfer-code`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`] 400 on invalid TTL/URL, or transport/decode
    /// errors.
    pub fn create_workspace_transfer_code(
        &self,
        request: &TransferCodeRequest,
    ) -> Result<TransferCodeResponse, Error> {
        exchange::json(self.post(paths::WORKSPACE_TRANSFER_CODE, request)?)
    }

    /// Starts an asynchronous workspace pull, restore, and optional primary promotion job
    /// (`POST /api/workspace/migrations`).
    ///
    /// # Errors
    ///
    /// [`Error::SignInRequired`], [`Error::Status`] 400 on malformed transfer code or relay
    /// parameters, or transport/decode errors.
    pub fn start_workspace_migration(
        &self,
        request: &StartMigrationRequest,
    ) -> Result<WorkspaceMigrationJob, Error> {
        exchange::json(self.post(paths::WORKSPACE_MIGRATIONS, request)?)
    }

    /// Reads the latest snapshot of migration job `id` (`GET /api/workspace/migrations/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404 when not found, [`Error::SignInRequired`],
    /// or transport/decode errors.
    pub fn workspace_migration(&self, id: &str) -> Result<WorkspaceMigrationJob, Error> {
        validate_migration_id(id)?;
        exchange::json(self.get(&paths::workspace_migration(id), "")?)
    }

    /// Follows streaming migration progress events (`GET /api/workspace/migrations/{id}/events`)
    /// until the stream ends or a terminal phase arrives, returning the last event observed.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPath`], [`Error::Status`] 404 when not found, [`Error::SignInRequired`],
    /// [`Error::Protocol`], or transport errors.
    pub fn follow_workspace_migration(
        &self,
        id: &str,
        mut on_event: impl FnMut(WorkspaceMigrationEvent),
    ) -> Result<Option<WorkspaceMigrationEvent>, Error> {
        validate_migration_id(id)?;
        let response = self.get_stream(&paths::workspace_migration_events(id), "")?;
        let mut last = None;
        let _end = live::follow_events(
            BufReader::new(response.into_body()),
            self.or_stopped(|| false),
            |event: WorkspaceMigrationEvent| {
                last = Some(event.clone());
                on_event(event);
            },
        )?;
        Ok(last)
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, SystemTime};

    use opensecond_api::auth::{AccessToken, RefreshToken};
    use opensecond_api::ids::InstallId;
    use opensecond_api::workspace::{
        MigrationPhase, TransferCodeResponse, WORKSPACE_MIGRATION_EVENT, WorkspaceMigrationEvent,
        WorkspaceMigrationJob,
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

    fn spawn_mock_workspace_server() -> (String, thread::JoinHandle<()>, TransferCodeResponse) {
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let base_url = format!("http://{addr}");

        let code_resp = TransferCodeResponse {
            code: "oswt_test_code_123456".to_owned(),
            expires_at: "2026-12-17T12:00:00Z".to_owned(),
            source_url: "https://source.example.com".to_owned(),
            source_machine_id: None,
            fingerprint: "0123456789abcdef".to_owned(),
            include_machine_key: false,
        };
        let job = WorkspaceMigrationJob {
            id: "mig_abc123".to_owned(),
            phase: MigrationPhase::Preparing,
            bytes_transferred: 0,
            total_bytes: None,
            message: "Validating ticket".to_owned(),
            source_url: "https://source.example.com".to_owned(),
            source_machine_id: None,
            target_machine_id: None,
            promote_primary: true,
            started_at: "2026-12-17T12:00:00Z".to_owned(),
            updated_at: "2026-12-17T12:00:00Z".to_owned(),
            finished_at: None,
            error: None,
            manifest: None,
        };
        let ev1 = WorkspaceMigrationEvent {
            id: "mig_abc123".to_owned(),
            seq: 1,
            phase: MigrationPhase::Preparing,
            bytes_transferred: 0,
            total_bytes: Some(1024),
            message: "Preparing".to_owned(),
            timestamp: "2026-12-17T12:00:00Z".to_owned(),
            error: None,
        };
        let ev2 = WorkspaceMigrationEvent {
            id: "mig_abc123".to_owned(),
            seq: 2,
            phase: MigrationPhase::Completed,
            bytes_transferred: 1024,
            total_bytes: Some(1024),
            message: "Completed".to_owned(),
            timestamp: "2026-12-17T12:00:02Z".to_owned(),
            error: None,
        };

        let code_json = serde_json::to_string(&code_resp).unwrap();
        let job_json = serde_json::to_string(&job).unwrap();
        let sse_body = format!(
            "id: 1\nevent: {WORKSPACE_MIGRATION_EVENT}\ndata: {}\n\n\
             id: 2\nevent: {WORKSPACE_MIGRATION_EVENT}\ndata: {}\n\n",
            serde_json::to_string(&ev1).unwrap(),
            serde_json::to_string(&ev2).unwrap(),
        );

        let handle = thread::spawn(move || {
            for _ in 0..4 {
                let req = server.recv().unwrap();
                match (req.method(), req.url()) {
                    (&Method::Post, p) if p == paths::WORKSPACE_TRANSFER_CODE => {
                        let resp = Response::from_string(code_json.clone()).with_header(
                            Header::from_bytes("Content-Type", "application/json").unwrap(),
                        );
                        req.respond(resp).unwrap();
                    }
                    (&Method::Post, p) if p == paths::WORKSPACE_MIGRATIONS => {
                        let resp = Response::from_string(job_json.clone())
                            .with_status_code(202)
                            .with_header(
                                Header::from_bytes("Content-Type", "application/json").unwrap(),
                            );
                        req.respond(resp).unwrap();
                    }
                    (&Method::Get, "/api/workspace/migrations/mig_abc123") => {
                        let resp = Response::from_string(job_json.clone()).with_header(
                            Header::from_bytes("Content-Type", "application/json").unwrap(),
                        );
                        req.respond(resp).unwrap();
                    }
                    (&Method::Get, "/api/workspace/migrations/mig_abc123/events") => {
                        let resp = Response::from_string(sse_body.clone()).with_header(
                            Header::from_bytes("Content-Type", "text/event-stream").unwrap(),
                        );
                        req.respond(resp).unwrap();
                    }
                    (m, u) => panic!("unexpected {m} {u}"),
                }
            }
        });
        (base_url, handle, code_resp)
    }

    #[test]
    fn workspace_transfer_code_start_poll_and_follow_sse_round_trip() {
        let (base_url, handle, code_resp) = spawn_mock_workspace_server();

        let config = ClientConfig::new(&base_url).unwrap();
        let client = Client::new(&config, signed_in_store()).unwrap();

        let created = client
            .create_workspace_transfer_code(&TransferCodeRequest::default())
            .unwrap();
        assert_eq!(created.code, code_resp.code);

        let started = client
            .start_workspace_migration(&StartMigrationRequest {
                code: "oswt_test_code_123456".to_owned(),
                source_url: "https://source.example.com".to_owned(),
                promote_primary: true,
                restore_machine_key: false,
                directory_url: None,
                relay_domain: None,
                account_token: None,
            })
            .unwrap();
        assert_eq!(started.id, "mig_abc123");

        let fetched = client.workspace_migration("mig_abc123").unwrap();
        assert_eq!(fetched.id, "mig_abc123");

        let mut seen = Vec::new();
        let last = client
            .follow_workspace_migration("mig_abc123", |ev| seen.push(ev))
            .unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].phase, MigrationPhase::Preparing);
        assert_eq!(seen[1].phase, MigrationPhase::Completed);
        assert_eq!(last.unwrap().phase, MigrationPhase::Completed);

        assert!(matches!(
            client.workspace_migration("../bad"),
            Err(Error::InvalidPath(_))
        ));

        handle.join().unwrap();
    }
}
