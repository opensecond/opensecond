//! A hut for the commands' tests: answers from the contract's own fixtures, and a record of
//! what was asked of it.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use opensecond_api::auth::AuthStatus;
use opensecond_api::chat::{ChatMessage, ChatPage, HistoryQuery};
use opensecond_api::connect::MachineIdentity;
use opensecond_api::health::Health;
use opensecond_api::ids::{DeviceId, MessageId, RoomId, TaskId};
use opensecond_api::live::LiveEvent;
use opensecond_api::machines::MachinesPage;
use opensecond_api::runner::pairing::{RunnerCode, RunnerSource, RunnersPage};
use opensecond_api::state::State;
use opensecond_api::talk::{TalkReply, TalkRequest};
use opensecond_api::task_page::TaskPage;
use opensecond_api::task_search::{FoundTasks, TaskQuery};
use opensecond_api::workspace::{
    MigrationPhase, StartMigrationRequest, TransferCodeRequest, TransferCodeResponse,
    WorkspaceMigrationEvent, WorkspaceMigrationJob,
};
use opensecond_client::{Error, LiveEnd};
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
            queued: None,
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
