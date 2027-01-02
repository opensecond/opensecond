//! A hut for the commands' tests: answers from the contract's own fixtures, and a record of
//! what was asked of it.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use opensecond_api::auth::AuthStatus;
use opensecond_api::chat::{ChatMessage, ChatPage, HistoryQuery};
use opensecond_api::connect::MachineIdentity;
use opensecond_api::facts::FactsPage;
use opensecond_api::health::Health;
use opensecond_api::ids::{DeviceId, MessageId, RoomId, TaskId};
use opensecond_api::live::LiveEvent;
use opensecond_api::machines::MachinesPage;
use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DeleteProvisionRunResponse, DestroyProvisionRunRequest,
    DestroyProvisionRunResponse, MintedJoinTransfer, ProvisionArchitecture, ProvisionProgressEvent,
    ProvisionProgressKind, ProvisionProvider, ProvisionProviderCatalog, ProvisionProvidersResponse,
    ProvisionRegionOption, ProvisionRunSnapshot, ProvisionRunsPage, ProvisionSizeOption,
    ProvisionSpecSummary, ProvisionStage, RenderProvisionRequest, RenderProvisionResponse,
};
use opensecond_api::runner::pairing::{RunnerCode, RunnerSource, RunnersPage};
use opensecond_api::spaces::{SpaceView, SpacesPage};
use opensecond_api::state::State;
use opensecond_api::talk::{TalkReply, TalkRequest};
use opensecond_api::task_page::TaskPage;
use opensecond_api::task_search::{FoundTasks, TaskQuery};
use opensecond_api::workspace::{
    MigrationPhase, StartMigrationRequest, TransferCodeRequest, TransferCodeResponse,
    WorkspaceMigrationEvent, WorkspaceMigrationJob,
};
use opensecond_client::{Error, LiveEnd, McpExternalReply};
use opensecond_identity::MachineId;
use serde::de::DeserializeOwned;

use crate::config::Dirs;
use crate::connect::Connector;
use crate::credentials::Keychain;
use crate::hut::Hut;

/// A contract fixture, read as `T`.
pub(crate) fn fixture<T: DeserializeOwned>(name: &str) -> T {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../opensecond-api/tests/fixtures")
        .join(name);
    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
}

/// What the fake holds and heard.
pub(crate) struct Inner {
    pub(crate) signed_in: bool,
    pub(crate) reachable: bool,
    pub(crate) server_time: Option<SystemTime>,
    pub(crate) auth: AuthStatus,
    pub(crate) state: State,
    pub(crate) preferences: opensecond_api::providers::picker::ProviderPreferences,
    pub(crate) pickers:
        std::collections::BTreeMap<RoomId, opensecond_api::providers::picker::PickerPage>,
    pub(crate) picker_changes: Vec<(RoomId, opensecond_api::providers::picker::PickerChange)>,
    pub(crate) pref_changes: Vec<opensecond_api::providers::picker::ProviderPreferences>,
    pub(crate) machines: MachinesPage,
    pub(crate) found: FoundTasks,
    pub(crate) page: TaskPage,
    pub(crate) runners: RunnersPage,
    pub(crate) forgotten: Vec<String>,
    pub(crate) codes_for: Vec<Option<String>>,
    pub(crate) paired: Vec<String>,
    pub(crate) revoked: u32,
    pub(crate) said: Vec<TalkRequest>,
    pub(crate) queries: Vec<TaskQuery>,
    /// The chat after the person's message, as `history` gives it once the answer is in.
    pub(crate) answer: Vec<ChatMessage>,
    /// The live stream's events while it is followed.
    pub(crate) live: Vec<LiveEvent>,
    /// Workspace migrations started against this fake server.
    pub(crate) started_migrations: Vec<StartMigrationRequest>,
    /// Streamed workspace migration events returned by `follow_workspace_migration`.
    pub(crate) migration_events: Vec<WorkspaceMigrationEvent>,
    /// Non-secret summaries of provisioning runs started against this fake server.
    pub(crate) started_provisions: Vec<ProvisionSpecSummary>,
    /// Streamed provisioning progress events returned by `follow_provisioning_run`.
    pub(crate) provision_events: Vec<ProvisionProgressEvent>,
    /// Recorded provisioning destroy/delete calls `(run_id, delete_record)`.
    pub(crate) destroyed_provisions: Vec<(String, bool)>,
    /// Spaces returned by `GET /api/spaces`.
    pub(crate) spaces: SpacesPage,
    /// Facts returned by `GET /api/facts`.
    pub(crate) facts: FactsPage,
    /// Recorded `/mcp/external` requests `(token, body_utf8)`.
    pub(crate) mcp_requests: Vec<(String, String)>,
    /// Queued `/mcp/external` replies (FIFO; default echoes a minimal JSON-RPC OK).
    pub(crate) mcp_replies: std::collections::VecDeque<McpExternalReply>,
}

/// The fake hut; its clones share one [`Inner`].
#[derive(Clone)]
pub(crate) struct FakeHut(Arc<Mutex<Inner>>);

impl FakeHut {
    /// A hut this computer isn't signed in to.
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new(Inner {
            signed_in: false,
            reachable: true,
            server_time: Some(SystemTime::now()),
            auth: fixture("auth_status.json"),
            state: fixture("state.json"),
            preferences: sample_preferences(),
            pickers: sample_pickers(),
            picker_changes: Vec::new(),
            pref_changes: Vec::new(),
            machines: fixture("machines.json"),
            found: fixture("tasks_found.json"),
            page: fixture("task_page.json"),
            runners: fixture("runners.json"),
            forgotten: Vec::new(),
            codes_for: Vec::new(),
            paired: Vec::new(),
            revoked: 0,
            said: Vec::new(),
            queries: Vec::new(),
            answer: Vec::new(),
            live: Vec::new(),
            started_migrations: Vec::new(),
            migration_events: default_migration_events(),
            started_provisions: Vec::new(),
            provision_events: default_provision_events(),
            destroyed_provisions: Vec::new(),
            spaces: SpacesPage {
                spaces: vec![
                    SpaceView {
                        id: 1,
                        name: "Personal".to_owned(),
                        kind: "personal".to_owned(),
                        personal: true,
                        slug: Some("personal".to_owned()),
                        description: None,
                        accent: Some("#6366f1".to_owned()),
                        default_model: None,
                        home: Some(1),
                        created_at: opensecond_api::time::Timestamp::new("2026-01-01T00:00:00Z"),
                    },
                    SpaceView {
                        id: 2,
                        name: "Work".to_owned(),
                        kind: "shared".to_owned(),
                        personal: false,
                        slug: Some("work".to_owned()),
                        description: Some("Shared engineering projects".to_owned()),
                        accent: Some("#10b981".to_owned()),
                        default_model: None,
                        home: Some(2),
                        created_at: opensecond_api::time::Timestamp::new("2026-01-02T00:00:00Z"),
                    },
                ],
            },
            facts: FactsPage {
                facts: Vec::new(),
                lessons: Vec::new(),
                trials: Vec::new(),
            },
            mcp_requests: Vec::new(),
            mcp_replies: std::collections::VecDeque::new(),
        })))
    }

    /// A hut this computer is signed in to.
    pub(crate) fn signed_in() -> Self {
        let fake = Self::new();
        fake.inner().signed_in = true;
        fake
    }

    /// What it holds, to change or read.
    pub(crate) fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The codes it was paired with.
    pub(crate) fn paired_with(&self) -> Vec<String> {
        self.inner().paired.clone()
    }

    /// How many devices it signed out.
    pub(crate) fn revoked(&self) -> u32 {
        self.inner().revoked
    }
}

/// A connector whose every client is `fake`, with its folder at `dir` and no keychain.
pub(crate) fn connector_with(dir: &Path, fake: &FakeHut) -> Connector {
    let fake = fake.clone();
    Connector::with_open(Dirs::at(dir), Keychain::none(), move |_, _| {
        Ok(Box::new(fake.clone()) as Box<dyn Hut>)
    })
}

/// A message in a room's chat.
pub(crate) fn message(id: i64, mine: bool, text: &str) -> ChatMessage {
    let mut message: ChatMessage = fixture::<ChatPage>("history.json").chat.remove(0);
    message.id = MessageId::new(id);
    message.mine = mine;
    message.event = false;
    message.text = text.to_owned();
    message
}

fn unreachable() -> Error {
    Error::Status {
        status: 503,
        message: Some("down".to_owned()),
    }
}

impl Hut for FakeHut {
    fn address(&self) -> String {
        "https://hut.example.com".to_owned()
    }

    fn health(&self, _within: Duration) -> Result<Health, Error> {
        if self.inner().reachable {
            Ok(fixture("health.json"))
        } else {
            Err(unreachable())
        }
    }

    fn server_time(&self, _within: Duration) -> Result<Option<SystemTime>, Error> {
        let inner = self.inner();
        if inner.reachable {
            Ok(inner.server_time)
        } else {
            Err(unreachable())
        }
    }

    fn is_signed_in(&self) -> bool {
        self.inner().signed_in
    }

    fn device(&self) -> Option<DeviceId> {
        self.inner().signed_in.then(|| DeviceId::new(7))
    }

    fn pair(&self, code: &str) -> Result<(), Error> {
        let mut inner = self.inner();
        inner.paired.push(code.to_owned());
        inner.signed_in = true;
        Ok(())
    }

    fn pair_with_machine(
        &self,
        code: &str,
        _machine: &MachineId,
    ) -> Result<MachineIdentity, Error> {
        self.inner().paired.push(code.to_owned());
        Err(Error::WrongMachine)
    }

    fn auth_status(&self) -> Result<AuthStatus, Error> {
        let inner = self.inner();
        let mut auth = inner.auth.clone();
        auth.signed_in = inner.signed_in;
        if !inner.signed_in {
            auth.version = None;
        }
        Ok(auth)
    }

    fn state(&self, _room: RoomId) -> Result<State, Error> {
        Ok(self.inner().state.clone())
    }

    fn provider_preferences(
        &self,
    ) -> Result<opensecond_api::providers::picker::ProviderPreferences, Error> {
        Ok(self.inner().preferences.clone())
    }

    fn save_provider_preferences(
        &self,
        prefs: &opensecond_api::providers::picker::ProviderPreferences,
    ) -> Result<opensecond_api::providers::picker::ProviderPreferences, Error> {
        let mut inner = self.inner();
        inner.preferences = prefs.clone();
        inner.pref_changes.push(prefs.clone());
        Ok(inner.preferences.clone())
    }

    fn picker(&self, room: RoomId) -> Result<opensecond_api::providers::picker::PickerPage, Error> {
        let inner = self.inner();
        Ok(inner
            .pickers
            .get(&room)
            .cloned()
            .unwrap_or_else(default_picker_page))
    }

    fn change_picker(
        &self,
        room: RoomId,
        change: &opensecond_api::providers::picker::PickerChange,
    ) -> Result<opensecond_api::providers::picker::PickerPage, Error> {
        let mut inner = self.inner();
        inner.picker_changes.push((room, change.clone()));
        let mut page = inner
            .pickers
            .get(&room)
            .cloned()
            .unwrap_or_else(default_picker_page);
        if let Some(sel) = &change.selection {
            page.selection = Some(sel.clone());
        }
        inner.pickers.insert(room, page.clone());
        Ok(page)
    }

    fn machines(&self) -> Result<MachinesPage, Error> {
        Ok(self.inner().machines.clone())
    }

    fn find_tasks(&self, query: &TaskQuery) -> Result<FoundTasks, Error> {
        let mut inner = self.inner();
        inner.queries.push(query.clone());
        Ok(inner.found.clone())
    }

    fn task(&self, id: TaskId) -> Result<TaskPage, Error> {
        let inner = self.inner();
        if inner.page.task.id == id {
            Ok(inner.page.clone())
        } else {
            Err(Error::Status {
                status: 404,
                message: Some("No such task.".to_owned()),
            })
        }
    }

    fn talk(&self, request: &TalkRequest) -> Result<TalkReply, Error> {
        self.inner().said.push(request.clone());
        Ok(TalkReply {
            ok: true,
            started: true,
            id: Some(MessageId::new(100)),
            client_id: None,
            queued: None,
            scheduled_id: None,
        })
    }

    fn history(&self, _query: &HistoryQuery) -> Result<ChatPage, Error> {
        let mut page: ChatPage = fixture("history.json");
        page.chat = self.inner().answer.clone();
        Ok(page)
    }

    fn follow_live(
        &self,
        _room: RoomId,
        stop: &mut dyn FnMut() -> bool,
        on_event: &mut dyn FnMut(LiveEvent),
    ) -> Result<LiveEnd, Error> {
        let events = self.inner().live.clone();
        for event in events {
            if stop() {
                return Ok(LiveEnd::Stopped);
            }
            on_event(event);
        }
        Ok(LiveEnd::Closed)
    }

    fn runner_pair_code(&self, server: Option<&str>) -> Result<RunnerCode, Error> {
        self.inner().codes_for.push(server.map(str::to_owned));
        Ok(fixture("runner_code.json"))
    }

    fn runners(&self) -> Result<RunnersPage, Error> {
        Ok(self.inner().runners.clone())
    }

    fn forget_runner(&self, name: &str) -> Result<(), Error> {
        let mut inner = self.inner();
        let paired = inner
            .runners
            .runners
            .iter()
            .any(|row| row.name == name && row.source == RunnerSource::Paired);
        if !paired {
            return Err(Error::Status {
                status: 404,
                message: Some("No paired runner has that name.".to_owned()),
            });
        }
        inner.forgotten.push(name.to_owned());
        Ok(())
    }

    fn revoke_device(&self, _device: DeviceId) -> Result<(), Error> {
        self.inner().revoked += 1;
        Ok(())
    }

    fn sign_out_here(&self) -> Result<(), Error> {
        self.inner().signed_in = false;
        Ok(())
    }

    fn create_workspace_transfer_code(
        &self,
        request: &TransferCodeRequest,
    ) -> Result<TransferCodeResponse, Error> {
        Ok(TransferCodeResponse {
            code: "oswt_fake_code_123456".to_owned(),
            expires_at: "2099-01-01T00:00:00Z".to_owned(),
            source_url: request
                .source_url
                .clone()
                .unwrap_or_else(|| "https://hut.example.com".to_owned()),
            source_machine_id: None,
            fingerprint: "0123456789abcdef".to_owned(),
            include_machine_key: request.include_machine_key.unwrap_or(false),
        })
    }

    fn start_workspace_migration(
        &self,
        request: &StartMigrationRequest,
    ) -> Result<WorkspaceMigrationJob, Error> {
        self.inner().started_migrations.push(request.clone());
        Ok(WorkspaceMigrationJob {
            id: "mig_fake_1".to_owned(),
            phase: MigrationPhase::Preparing,
            bytes_transferred: 0,
            total_bytes: None,
            message: "Validating transfer ticket".to_owned(),
            source_url: request.source_url.clone(),
            source_machine_id: None,
            target_machine_id: None,
            promote_primary: request.promote_primary,
            started_at: "2026-12-17T12:00:00Z".to_owned(),
            updated_at: "2026-12-17T12:00:00Z".to_owned(),
            finished_at: None,
            error: None,
            manifest: None,
        })
    }

    fn workspace_migration(&self, id: &str) -> Result<WorkspaceMigrationJob, Error> {
        Ok(WorkspaceMigrationJob {
            id: id.to_owned(),
            phase: MigrationPhase::Completed,
            bytes_transferred: 2048,
            total_bytes: Some(2048),
            message: "Completed".to_owned(),
            source_url: "https://hut.example.com".to_owned(),
            source_machine_id: None,
            target_machine_id: None,
            promote_primary: true,
            started_at: "2026-12-17T12:00:00Z".to_owned(),
            updated_at: "2026-12-17T12:00:03Z".to_owned(),
            finished_at: Some("2026-12-17T12:00:03Z".to_owned()),
            error: None,
            manifest: None,
        })
    }

    fn follow_workspace_migration(
        &self,
        _id: &str,
        on_event: &mut dyn FnMut(WorkspaceMigrationEvent),
    ) -> Result<Option<WorkspaceMigrationEvent>, Error> {
        let events = self.inner().migration_events.clone();
        let mut last = None;
        for ev in events {
            last = Some(ev.clone());
            on_event(ev);
        }
        Ok(last)
    }

    fn provisioning_providers(&self) -> Result<ProvisionProvidersResponse, Error> {
        Ok(sample_provision_providers())
    }

    fn render_provisioning(
        &self,
        request: &RenderProvisionRequest,
    ) -> Result<RenderProvisionResponse, Error> {
        let code = if request.join_primary {
            Some("oswt_fake_join_12345678".to_owned())
        } else {
            request.join_primary_code.clone()
        };
        let join_transfer = request.join_primary.then(|| MintedJoinTransfer {
            expires_at: "2099-01-01T00:00:00Z".to_owned(),
            source_url: "https://hut.example.com".to_owned(),
            fingerprint: "0123456789abcdef".to_owned(),
            include_machine_key: request.include_machine_key,
        });
        let install_command = (request.provider == ProvisionProvider::GenericLinux).then(|| {
            let suffix = code
                .as_deref()
                .map_or_else(String::new, |c| format!(" -s -- --join-primary '{c}'"));
            format!(
                "curl -fsSL --proto '=https' --tlsv1.2 'https://github.com/opensecond/opensecond/releases/latest/download/install-server.sh' | sudo sh{suffix}"
            )
        });
        let cloud_init = (request.provider != ProvisionProvider::GenericLinux
            || request.hostname.is_some())
        .then(|| {
            let host = request
                .hostname
                .as_deref()
                .unwrap_or("opensecond.example.com");
            let join_line = code.as_deref().map_or_else(String::new, |c| {
                format!("\n# OPENSECOND_JOIN_PRIMARY='{c}'")
            });
            format!("#cloud-config\nhostname: \"{host}\"\nssh_pwauth: false{join_line}\n")
        });
        Ok(RenderProvisionResponse {
            provider: request.provider,
            cloud_init_bytes: cloud_init.as_ref().map(String::len),
            cloud_init,
            install_command,
            open_tcp_ports: vec![22, 80, 443],
            join_transfer,
        })
    }

    fn start_provisioning_run(
        &self,
        request: &CreateProvisionRunRequest,
    ) -> Result<ProvisionRunSnapshot, Error> {
        let summary = ProvisionSpecSummary {
            provider: request.provider,
            region: request.region.clone(),
            size: request.size.clone(),
            hostname: request.hostname.clone(),
            ssh_key_count: request.ssh_public_keys.len(),
            join_primary: request.join_primary || request.join_primary_code.is_some(),
            enable_encrypted_data_volume: request.enable_encrypted_data_volume,
            enable_backups: request.enable_backups,
            opensecond_version: request.opensecond_version.clone(),
            auto_delete_on_failure: request.auto_delete_on_failure.unwrap_or(true),
        };
        self.inner().started_provisions.push(summary.clone());
        Ok(sample_provision_snapshot(
            "prov_fake_1",
            summary,
            ProvisionStage::Validating,
            false,
        ))
    }

    fn provisioning_runs(&self) -> Result<ProvisionRunsPage, Error> {
        let summary = sample_provision_summary();
        Ok(ProvisionRunsPage {
            runs: vec![sample_provision_snapshot(
                "prov_fake_1",
                summary,
                ProvisionStage::Ready,
                false,
            )],
        })
    }

    fn provisioning_run(&self, id: &str) -> Result<ProvisionRunSnapshot, Error> {
        Ok(sample_provision_snapshot(
            id,
            sample_provision_summary(),
            ProvisionStage::Ready,
            false,
        ))
    }

    fn follow_provisioning_run(
        &self,
        _id: &str,
        on_event: &mut dyn FnMut(ProvisionProgressEvent),
    ) -> Result<Option<ProvisionProgressEvent>, Error> {
        let events = self.inner().provision_events.clone();
        let mut last = None;
        for ev in events {
            last = Some(ev.clone());
            on_event(ev);
        }
        Ok(last)
    }

    fn destroy_provisioning_run(
        &self,
        id: &str,
        _request: &DestroyProvisionRunRequest,
    ) -> Result<DestroyProvisionRunResponse, Error> {
        self.inner()
            .destroyed_provisions
            .push((id.to_owned(), false));
        Ok(DestroyProvisionRunResponse {
            id: id.to_owned(),
            destroyed: true,
            canceled: false,
            server_id: Some("9001".to_owned()),
            run: sample_provision_snapshot(
                id,
                sample_provision_summary(),
                ProvisionStage::Ready,
                true,
            ),
        })
    }

    fn delete_provisioning_run(
        &self,
        id: &str,
        _api_token: Option<&str>,
    ) -> Result<DeleteProvisionRunResponse, Error> {
        self.inner()
            .destroyed_provisions
            .push((id.to_owned(), true));
        Ok(DeleteProvisionRunResponse {
            id: id.to_owned(),
            deleted: true,
            destroyed_server_id: Some("9001".to_owned()),
        })
    }

    fn spaces(&self) -> Result<SpacesPage, Error> {
        Ok(self.inner().spaces.clone())
    }

    fn facts(&self) -> Result<FactsPage, Error> {
        Ok(self.inner().facts.clone())
    }

    fn mcp_external(&self, token: &str, body: &[u8]) -> Result<McpExternalReply, Error> {
        let mut inner = self.inner();
        let body_str = String::from_utf8_lossy(body).into_owned();
        inner.mcp_requests.push((token.to_owned(), body_str));
        if let Some(reply) = inner.mcp_replies.pop_front() {
            return Ok(reply);
        }
        let req: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{ "type": "text", "text": "{\"ok\":true}" }],
                "isError": false
            }
        });
        Ok(McpExternalReply {
            status: 200,
            body: serde_json::to_vec(&payload).unwrap_or_default(),
        })
    }

    fn plugin_get_json(&self, _path: &str, _query: &str) -> Result<serde_json::Value, Error> {
        Ok(serde_json::json!({
            "summary": { "running": 0, "waiting": 0, "machinesOn": 0, "machinesTotal": 0, "alerts": [] },
            "machines": [],
            "running": [],
            "waiting": [],
            "lanes": [],
            "history": [],
        }))
    }

    fn plugin_get_text(&self, _path: &str, _query: &str) -> Result<String, Error> {
        Ok(String::new())
    }

    fn plugin_post_json(
        &self,
        _path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, Error> {
        Ok(body.clone())
    }

    fn plugin_patch_json(
        &self,
        _path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, Error> {
        Ok(body.clone())
    }
}

fn sample_provision_summary() -> ProvisionSpecSummary {
    ProvisionSpecSummary {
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
    }
}

fn sample_provision_snapshot(
    id: &str,
    spec: ProvisionSpecSummary,
    stage: ProvisionStage,
    destroyed: bool,
) -> ProvisionRunSnapshot {
    ProvisionRunSnapshot {
        id: id.to_owned(),
        spec,
        stage,
        server_id: Some("9001".to_owned()),
        ipv4: Some("203.0.113.10".to_owned()),
        destroyed,
        started_at: "2026-12-17T12:00:00Z".to_owned(),
        updated_at: "2026-12-17T12:00:03Z".to_owned(),
        finished_at: stage
            .is_terminal()
            .then(|| "2026-12-17T12:00:03Z".to_owned()),
        destroyed_at: destroyed.then(|| "2026-12-17T12:00:04Z".to_owned()),
        error: None,
        rollback: None,
        join_transfer: None,
        events: Vec::new(),
    }
}

fn sample_provision_providers() -> ProvisionProvidersResponse {
    ProvisionProvidersResponse {
        providers: vec![
            ProvisionProviderCatalog {
                provider: ProvisionProvider::DigitalOcean,
                display_name: "DigitalOcean".to_owned(),
                has_api: true,
                default_image: Some("ubuntu-24-04-x64".to_owned()),
                token_env_var: Some("DO_API_TOKEN".to_owned()),
                regions: vec![ProvisionRegionOption {
                    id: "nyc3".to_owned(),
                    name: "New York 3".to_owned(),
                    available: true,
                }],
                sizes: vec![ProvisionSizeOption {
                    id: "s-2vcpu-4gb".to_owned(),
                    name: "Basic 2 vCPU / 4 GiB".to_owned(),
                    vcpus: 2,
                    memory_mb: 4096,
                    disk_gb: 80,
                    architecture: ProvisionArchitecture::X86_64,
                    regions: vec!["nyc3".to_owned()],
                    available: true,
                }],
            },
            ProvisionProviderCatalog {
                provider: ProvisionProvider::Hetzner,
                display_name: "Hetzner Cloud".to_owned(),
                has_api: true,
                default_image: Some("ubuntu-24.04".to_owned()),
                token_env_var: Some("HCLOUD_TOKEN".to_owned()),
                regions: vec![ProvisionRegionOption {
                    id: "ash".to_owned(),
                    name: "Ashburn, VA".to_owned(),
                    available: true,
                }],
                sizes: vec![ProvisionSizeOption {
                    id: "cpx21".to_owned(),
                    name: "CPX21".to_owned(),
                    vcpus: 3,
                    memory_mb: 4096,
                    disk_gb: 80,
                    architecture: ProvisionArchitecture::X86_64,
                    regions: vec!["ash".to_owned()],
                    available: true,
                }],
            },
            ProvisionProviderCatalog {
                provider: ProvisionProvider::GenericLinux,
                display_name: "Generic Linux".to_owned(),
                has_api: false,
                default_image: None,
                token_env_var: None,
                regions: Vec::new(),
                sizes: Vec::new(),
            },
        ],
        open_tcp_ports: vec![22, 80, 443],
        max_user_data_bytes: 32 * 1024,
        supported_ssh_key_types: vec!["ssh-ed25519".to_owned()],
    }
}

fn default_provision_events() -> Vec<ProvisionProgressEvent> {
    vec![
        ProvisionProgressEvent {
            run_id: "prov_fake_1".to_owned(),
            sequence: 0,
            stage: ProvisionStage::Validating,
            elapsed_ms: 0,
            server_id: None,
            ipv4: None,
            event: ProvisionProgressKind::Entered,
            timestamp: "2026-12-17T12:00:00Z".to_owned(),
        },
        ProvisionProgressEvent {
            run_id: "prov_fake_1".to_owned(),
            sequence: 1,
            stage: ProvisionStage::CreatingServer,
            elapsed_ms: 50,
            server_id: None,
            ipv4: None,
            event: ProvisionProgressKind::Entered,
            timestamp: "2026-12-17T12:00:01Z".to_owned(),
        },
        ProvisionProgressEvent {
            run_id: "prov_fake_1".to_owned(),
            sequence: 2,
            stage: ProvisionStage::Ready,
            elapsed_ms: 300,
            server_id: Some("9001".to_owned()),
            ipv4: Some("203.0.113.10".to_owned()),
            event: ProvisionProgressKind::Entered,
            timestamp: "2026-12-17T12:00:03Z".to_owned(),
        },
    ]
}

fn default_migration_events() -> Vec<WorkspaceMigrationEvent> {
    vec![
        WorkspaceMigrationEvent {
            id: "mig_fake_1".to_owned(),
            seq: 1,
            phase: MigrationPhase::Preparing,
            bytes_transferred: 0,
            total_bytes: None,
            message: "Preparing".to_owned(),
            timestamp: "2026-12-17T12:00:00Z".to_owned(),
            error: None,
        },
        WorkspaceMigrationEvent {
            id: "mig_fake_1".to_owned(),
            seq: 2,
            phase: MigrationPhase::Promoting,
            bytes_transferred: 2048,
            total_bytes: Some(2048),
            message: "Promoting primary".to_owned(),
            timestamp: "2026-12-17T12:00:02Z".to_owned(),
            error: None,
        },
        WorkspaceMigrationEvent {
            id: "mig_fake_1".to_owned(),
            seq: 3,
            phase: MigrationPhase::Completed,
            bytes_transferred: 2048,
            total_bytes: Some(2048),
            message: "Completed".to_owned(),
            timestamp: "2026-12-17T12:00:03Z".to_owned(),
            error: None,
        },
    ]
}

fn sample_preferences() -> opensecond_api::providers::picker::ProviderPreferences {
    opensecond_api::providers::picker::ProviderPreferences {
        default_chat: Some(opensecond_api::providers::picker::ModelSelection {
            instance_id: "claude-default".to_owned(),
            model: "claude-opus-5-5".to_owned(),
            options: Vec::new(),
            mode: None,
        }),
        ..Default::default()
    }
}

fn default_picker_page() -> opensecond_api::providers::picker::PickerPage {
    use opensecond_api::providers::picker::{PickerInstance, PickerModel, PickerPage};
    use opensecond_api::providers::{AccessMode, ProviderAuth, ProviderDriver};

    PickerPage {
        instances: vec![
            PickerInstance {
                id: "claude-default".to_owned(),
                driver: ProviderDriver::Claude,
                device: "server".to_owned(),
                label: "Claude".to_owned(),
                initials: "CL".to_owned(),
                accent: None,
                auth: ProviderAuth::Authenticated,
                available: true,
                why: None,
                models: vec![PickerModel {
                    id: "claude-opus-5-5".to_owned(),
                    name: "Claude Opus 5.5".to_owned(),
                    short_name: "Opus 5.5".to_owned(),
                    is_default: true,
                    options: Vec::new(),
                }],
                modes: Vec::new(),
            },
            PickerInstance {
                id: "acp".to_owned(),
                driver: ProviderDriver::Acp,
                device: "server".to_owned(),
                label: "Gemini ACP".to_owned(),
                initials: "GA".to_owned(),
                accent: None,
                auth: ProviderAuth::Authenticated,
                available: true,
                why: None,
                models: vec![PickerModel {
                    id: "gemini-pro-orchestrator-neon".to_owned(),
                    name: "Gemini Neon".to_owned(),
                    short_name: "Neon".to_owned(),
                    is_default: true,
                    options: Vec::new(),
                }],
                modes: Vec::new(),
            },
        ],
        pools: Vec::new(),
        favorites: Vec::new(),
        model_order: std::collections::BTreeMap::new(),
        hidden_models: Vec::new(),
        selection: None,
        ceiling: AccessMode::from("auto"),
    }
}

fn sample_pickers()
-> std::collections::BTreeMap<RoomId, opensecond_api::providers::picker::PickerPage> {
    let mut map = std::collections::BTreeMap::new();
    let mut room2 = default_picker_page();
    room2.selection = Some(opensecond_api::providers::picker::ModelSelection {
        instance_id: "acp".to_owned(),
        model: "gemini-pro-orchestrator-neon".to_owned(),
        options: Vec::new(),
        mode: None,
    });
    map.insert(RoomId::new(2), room2);
    map
}
