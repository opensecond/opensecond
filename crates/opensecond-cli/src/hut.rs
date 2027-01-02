//! What the commands ask of a hut's server: the client calls they use, behind a trait so the
//! commands are tested against a fake.

use std::time::{Duration, SystemTime};

use opensecond_api::auth::AuthStatus;
use opensecond_api::chat::{ChatPage, HistoryQuery};
use opensecond_api::connect::MachineIdentity;
use opensecond_api::facts::FactsPage;
use opensecond_api::health::Health;
use opensecond_api::ids::DeviceId;
use opensecond_api::ids::RoomId;
use opensecond_api::ids::TaskId;
use opensecond_api::live::LiveEvent;
use opensecond_api::machines::MachinesPage;
use opensecond_api::providers::picker::{PickerChange, PickerPage, ProviderPreferences};
use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DeleteProvisionRunResponse, DestroyProvisionRunRequest,
    DestroyProvisionRunResponse, ProvisionProgressEvent, ProvisionProvidersResponse,
    ProvisionRunSnapshot, ProvisionRunsPage, RenderProvisionRequest, RenderProvisionResponse,
};
use opensecond_api::runner::pairing::{RunnerCode, RunnersPage};
use opensecond_api::spaces::SpacesPage;
use opensecond_api::state::State;
use opensecond_api::talk::{TalkReply, TalkRequest};
use opensecond_api::task_page::TaskPage;
use opensecond_api::task_search::{FoundTasks, TaskQuery};
use opensecond_api::workspace::{
    StartMigrationRequest, TransferCodeRequest, TransferCodeResponse, WorkspaceMigrationEvent,
    WorkspaceMigrationJob,
};
use opensecond_client::{Client, Error, LiveEnd, McpExternalReply, StatePoll, StateReply};
use opensecond_identity::MachineId;

/// A hut's server, as the commands use it.
pub(crate) trait Hut: Send + Sync {
    /// Its address.
    fn address(&self) -> String;
    /// Whether it answers, within `within`.
    fn health(&self, within: Duration) -> Result<Health, Error>;
    /// Its clock, by its `Date` header.
    fn server_time(&self, within: Duration) -> Result<Option<SystemTime>, Error>;
    /// Whether this computer holds a session for it.
    fn is_signed_in(&self) -> bool;
    /// This device's row, while signed in.
    fn device(&self) -> Option<DeviceId>;
    /// Trades a pairing code for a session.
    fn pair(&self, code: &str) -> Result<(), Error>;
    /// Trades a pairing link's code, kept only when the answer is the named machine's.
    fn pair_with_machine(&self, code: &str, machine: &MachineId) -> Result<MachineIdentity, Error>;
    /// The sign-in state, and whether this session is a signed-in device's.
    fn auth_status(&self) -> Result<AuthStatus, Error>;
    /// A room's whole state.
    fn state(&self, room: RoomId) -> Result<State, Error>;
    /// Server-synced provider preferences (defaults, favorites, model order).
    fn provider_preferences(&self) -> Result<ProviderPreferences, Error>;
    /// Saves server-synced provider preferences.
    fn save_provider_preferences(
        &self,
        prefs: &ProviderPreferences,
    ) -> Result<ProviderPreferences, Error>;
    /// A room's composer picker (available instances, models, current selection).
    fn picker(&self, room: RoomId) -> Result<PickerPage, Error>;
    /// Updates a room's composer picker selection/preferences.
    fn change_picker(&self, room: RoomId, change: &PickerChange) -> Result<PickerPage, Error>;
    /// The machines page: every hut and its runner.
    fn machines(&self) -> Result<MachinesPage, Error>;
    /// Tasks from the whole list.
    fn find_tasks(&self, query: &TaskQuery) -> Result<FoundTasks, Error>;
    /// One task's page.
    fn task(&self, id: TaskId) -> Result<TaskPage, Error>;
    /// Says something in a room.
    fn talk(&self, request: &TalkRequest) -> Result<TalkReply, Error>;
    /// A page of a room's chat.
    fn history(&self, query: &HistoryQuery) -> Result<ChatPage, Error>;
    /// Follows a room's live stream until `stop` says so or it ends.
    fn follow_live(
        &self,
        room: RoomId,
        stop: &mut dyn FnMut() -> bool,
        on_event: &mut dyn FnMut(LiveEvent),
    ) -> Result<LiveEnd, Error>;
    /// A one-time code a new runner pairs with, and the lines that install it.
    fn runner_pair_code(&self, server: Option<&str>) -> Result<RunnerCode, Error>;
    /// Every runner the server knows: the configured ones, then the paired ones.
    fn runners(&self) -> Result<RunnersPage, Error>;
    /// Forgets the paired runner `name`.
    fn forget_runner(&self, name: &str) -> Result<(), Error>;
    /// Signs a device out on the server.
    fn revoke_device(&self, device: DeviceId) -> Result<(), Error>;
    /// Forgets this device's session here.
    fn sign_out_here(&self) -> Result<(), Error>;
    /// Mints a single-use workspace transfer code for promoting another machine.
    fn create_workspace_transfer_code(
        &self,
        request: &TransferCodeRequest,
    ) -> Result<TransferCodeResponse, Error>;
    /// Starts an asynchronous workspace pull, restore, and primary-promotion job.
    fn start_workspace_migration(
        &self,
        request: &StartMigrationRequest,
    ) -> Result<WorkspaceMigrationJob, Error>;
    /// Reads a workspace migration job snapshot.
    fn workspace_migration(&self, id: &str) -> Result<WorkspaceMigrationJob, Error>;
    /// Follows SSE progress events for migration job `id`.
    fn follow_workspace_migration(
        &self,
        id: &str,
        on_event: &mut dyn FnMut(WorkspaceMigrationEvent),
    ) -> Result<Option<WorkspaceMigrationEvent>, Error>;
    /// Lists curated open-core provisioning providers, allow-listed regions, and sizes.
    fn provisioning_providers(&self) -> Result<ProvisionProvidersResponse, Error>;
    /// Renders deterministic cloud-init YAML and/or generic Linux install command.
    fn render_provisioning(
        &self,
        request: &RenderProvisionRequest,
    ) -> Result<RenderProvisionResponse, Error>;
    /// Starts an asynchronous rollback-first cloud provisioning run.
    fn start_provisioning_run(
        &self,
        request: &CreateProvisionRunRequest,
    ) -> Result<ProvisionRunSnapshot, Error>;
    /// Lists non-secret provisioning runs ordered newest-first.
    fn provisioning_runs(&self) -> Result<ProvisionRunsPage, Error>;
    /// Reads one provisioning run snapshot by `id`.
    fn provisioning_run(&self, id: &str) -> Result<ProvisionRunSnapshot, Error>;
    /// Follows SSE progress events for provisioning run `id`.
    fn follow_provisioning_run(
        &self,
        id: &str,
        on_event: &mut dyn FnMut(ProvisionProgressEvent),
    ) -> Result<Option<ProvisionProgressEvent>, Error>;
    /// Cancels an active run or destroys its created cloud server.
    fn destroy_provisioning_run(
        &self,
        id: &str,
        request: &DestroyProvisionRunRequest,
    ) -> Result<DestroyProvisionRunResponse, Error>;
    /// Removes a provisioning run record, optionally destroying its server first.
    fn delete_provisioning_run(
        &self,
        id: &str,
        api_token: Option<&str>,
    ) -> Result<DeleteProvisionRunResponse, Error>;
    /// Every Space on this server, Personal Space first (`GET /api/spaces`).
    fn spaces(&self) -> Result<SpacesPage, Error>;
    /// Stored facts and trial rules (`GET /api/facts`).
    fn facts(&self) -> Result<FactsPage, Error>;
    /// Sends one raw JSON-RPC 2.0 MCP message to `POST /mcp/external` with an inbound token.
    fn mcp_external(&self, token: &str, body: &[u8]) -> Result<McpExternalReply, Error>;
    /// Authenticated `GET` to `/api/plugins/<id>/*` returning JSON.
    fn plugin_get_json(&self, path: &str, query: &str) -> Result<serde_json::Value, Error>;
    /// Authenticated `GET` to `/api/plugins/<id>/*` returning UTF-8 text.
    fn plugin_get_text(&self, path: &str, query: &str) -> Result<String, Error>;
    /// Authenticated `POST` to `/api/plugins/<id>/*` with a JSON body.
    fn plugin_post_json(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, Error>;
    /// Authenticated `PATCH` to `/api/plugins/<id>/*` with a JSON body.
    fn plugin_patch_json(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, Error>;
}

impl Hut for Client {
    fn address(&self) -> String {
        self.base_url().into_owned()
    }

    fn health(&self, within: Duration) -> Result<Health, Error> {
        Client::health(self, within)
    }

    fn server_time(&self, within: Duration) -> Result<Option<SystemTime>, Error> {
        Client::server_time(self, within)
    }

    fn is_signed_in(&self) -> bool {
        Client::is_signed_in(self)
    }

    fn device(&self) -> Option<DeviceId> {
        Client::device(self)
    }

    fn pair(&self, code: &str) -> Result<(), Error> {
        Client::pair(self, code)
    }

    fn pair_with_machine(&self, code: &str, machine: &MachineId) -> Result<MachineIdentity, Error> {
        Client::pair_with_machine(self, code, machine)
    }

    fn auth_status(&self) -> Result<AuthStatus, Error> {
        Client::auth_status(self)
    }

    fn state(&self, room: RoomId) -> Result<State, Error> {
        match Client::state(self, &StatePoll::new(room))? {
            StateReply::Fresh { state, .. } => Ok(*state),
            StateReply::SignInRequired => Err(Error::SignInRequired),
            // Only a poll that holds a state hears it is unchanged, and this one holds none.
            _ => Err(Error::Status {
                status: 304,
                message: Some("the server sent no state".to_owned()),
            }),
        }
    }

    fn provider_preferences(&self) -> Result<ProviderPreferences, Error> {
        Client::provider_preferences(self)
    }

    fn save_provider_preferences(
        &self,
        prefs: &ProviderPreferences,
    ) -> Result<ProviderPreferences, Error> {
        Client::save_provider_preferences(self, prefs)
    }

    fn picker(&self, room: RoomId) -> Result<PickerPage, Error> {
        Client::picker(self, room)
    }

    fn change_picker(&self, room: RoomId, change: &PickerChange) -> Result<PickerPage, Error> {
        Client::change_picker(self, room, change)
    }

    fn machines(&self) -> Result<MachinesPage, Error> {
        Client::machines(self)
    }

    fn find_tasks(&self, query: &TaskQuery) -> Result<FoundTasks, Error> {
        Client::find_tasks(self, query)
    }

    fn task(&self, id: TaskId) -> Result<TaskPage, Error> {
        Client::task(self, id)
    }

    fn talk(&self, request: &TalkRequest) -> Result<TalkReply, Error> {
        Client::talk(self, request)
    }

    fn history(&self, query: &HistoryQuery) -> Result<ChatPage, Error> {
        Client::history(self, query)
    }

    fn follow_live(
        &self,
        room: RoomId,
        stop: &mut dyn FnMut() -> bool,
        on_event: &mut dyn FnMut(LiveEvent),
    ) -> Result<LiveEnd, Error> {
        Client::follow_live(self, room, stop, on_event)
    }

    fn runner_pair_code(&self, server: Option<&str>) -> Result<RunnerCode, Error> {
        Client::runner_pair_code(self, server)
    }

    fn runners(&self) -> Result<RunnersPage, Error> {
        Client::runners(self)
    }

    fn forget_runner(&self, name: &str) -> Result<(), Error> {
        Client::forget_runner(self, name)
    }

    fn revoke_device(&self, device: DeviceId) -> Result<(), Error> {
        Client::revoke_device(self, device)
    }

    fn sign_out_here(&self) -> Result<(), Error> {
        Client::sign_out_here(self)
    }

    fn create_workspace_transfer_code(
        &self,
        request: &TransferCodeRequest,
    ) -> Result<TransferCodeResponse, Error> {
        Client::create_workspace_transfer_code(self, request)
    }

    fn start_workspace_migration(
        &self,
        request: &StartMigrationRequest,
    ) -> Result<WorkspaceMigrationJob, Error> {
        Client::start_workspace_migration(self, request)
    }

    fn workspace_migration(&self, id: &str) -> Result<WorkspaceMigrationJob, Error> {
        Client::workspace_migration(self, id)
    }

    fn follow_workspace_migration(
        &self,
        id: &str,
        on_event: &mut dyn FnMut(WorkspaceMigrationEvent),
    ) -> Result<Option<WorkspaceMigrationEvent>, Error> {
        Client::follow_workspace_migration(self, id, on_event)
    }

    fn provisioning_providers(&self) -> Result<ProvisionProvidersResponse, Error> {
        Client::provisioning_providers(self)
    }

    fn render_provisioning(
        &self,
        request: &RenderProvisionRequest,
    ) -> Result<RenderProvisionResponse, Error> {
        Client::render_provisioning(self, request)
    }

    fn start_provisioning_run(
        &self,
        request: &CreateProvisionRunRequest,
    ) -> Result<ProvisionRunSnapshot, Error> {
        Client::start_provisioning_run(self, request)
    }

    fn provisioning_runs(&self) -> Result<ProvisionRunsPage, Error> {
        Client::provisioning_runs(self)
    }

    fn provisioning_run(&self, id: &str) -> Result<ProvisionRunSnapshot, Error> {
        Client::provisioning_run(self, id)
    }

    fn follow_provisioning_run(
        &self,
        id: &str,
        on_event: &mut dyn FnMut(ProvisionProgressEvent),
    ) -> Result<Option<ProvisionProgressEvent>, Error> {
        Client::follow_provisioning_run(self, id, on_event)
    }

    fn destroy_provisioning_run(
        &self,
        id: &str,
        request: &DestroyProvisionRunRequest,
    ) -> Result<DestroyProvisionRunResponse, Error> {
        Client::destroy_provisioning_run(self, id, request)
    }

    fn delete_provisioning_run(
        &self,
        id: &str,
        api_token: Option<&str>,
    ) -> Result<DeleteProvisionRunResponse, Error> {
        Client::delete_provisioning_run(self, id, api_token)
    }

    fn spaces(&self) -> Result<SpacesPage, Error> {
        Client::spaces(self)
    }

    fn facts(&self) -> Result<FactsPage, Error> {
        Client::facts(self)
    }

    fn mcp_external(&self, token: &str, body: &[u8]) -> Result<McpExternalReply, Error> {
        Client::mcp_external(self, token, body)
    }

    fn plugin_get_json(&self, path: &str, query: &str) -> Result<serde_json::Value, Error> {
        Client::plugin_get_json(self, path, query)
    }

    fn plugin_get_text(&self, path: &str, query: &str) -> Result<String, Error> {
        Client::plugin_get_text(self, path, query)
    }

    fn plugin_post_json(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, Error> {
        Client::plugin_post_json(self, path, body)
    }

    fn plugin_patch_json(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, Error> {
        Client::plugin_patch_json(self, path, body)
    }
}
