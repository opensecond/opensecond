//! The routes of the contract, relative to the server's base URL.

/// `POST`: trade a one-time pairing code for a device session.
pub const PAIR: &str = "/api/auth/pair";
/// `POST`: make a one-time pairing code (a signed-in device or the server's key only).
pub const PAIR_NEW: &str = "/api/auth/pair/new";
/// `POST`: a new access token for a refresh token (which turns over).
pub const REFRESH: &str = "/api/auth/refresh";
/// `GET`: the sign-in mode, and whether this request's session is a signed-in device's.
pub const AUTH_STATUS: &str = "/api/auth/status";
/// `GET`: what the server has set up, item by item ([`crate::setup::SetupPage`]), for a
/// signed-in device.
pub const SETUP: &str = "/api/setup";
/// `GET`: the model provider saved for the agent ([`crate::agent_provider::AgentProvider`]);
/// `PUT`: check one and save it ([`crate::agent_provider::ProviderRequest`]); `DELETE`: remove
/// it. A signed-in device only.
pub const AGENT_PROVIDER: &str = "/api/agent/provider";
/// `POST`: check a provider ([`crate::agent_provider::ProviderRequest`]) and list its models
/// ([`crate::agent_provider::ProviderTest`]), saving nothing. A signed-in device only.
pub const AGENT_PROVIDER_TEST: &str = "/api/agent/provider/test";
/// `GET`: live detection and authentication status of the Claude Code CLI on the server host
/// ([`crate::agent_provider::ClaudeCliStatus`]). Optional query parameters `binaryPath` and
/// `configDir` probe a candidate executable or `CLAUDE_CONFIG_DIR` before saving. A signed-in
/// device only.
pub const AGENT_PROVIDER_CLAUDE: &str = "/api/agent/provider/claude";
/// `GET`: every provider instance on every device, with its health
/// ([`crate::providers::ProvidersPage`]); `POST`: add one on a device
/// ([`crate::providers::ProviderCreate`]). A signed-in device only.
pub const PROVIDERS: &str = "/api/providers";
/// `PATCH`: change one instance's label, accent or enabled switch
/// ([`crate::providers::ProviderPatch`]); `PUT`: change its whole configuration
/// ([`crate::providers::ProviderWrite`]), both answered with the instance
/// ([`crate::providers::ProviderInstance`]); `DELETE`: remove it and its secrets. One is
/// [`provider`]. A signed-in device only.
pub const PROVIDER: &str = "/api/providers/{device}/{id}";
/// `GET`: search the host-compatible ACP Registry catalog
/// ([`crate::providers::registry::AcpRegistryQuery`] →
/// [`crate::providers::registry::AcpRegistryPage`]). A signed-in device only.
pub const ACP_REGISTRY: &str = "/api/acp-registry";
/// `POST`: Proof-gated (`install_agent`) installation of an ACP Registry agent onto `device`
/// ([`crate::providers::registry::RegistryInstallRequest`] →
/// [`crate::providers::registry::RegistryInstallReply`]). A signed-in device only.
pub const PROVIDER_REGISTRY_INSTALL: &str = "/api/providers/{device}/registry";
/// `POST`: Proof-gated (`install_agent`) version update of an installed ACP Registry agent
/// ([`crate::providers::registry::RegistryUpdateRequest`] →
/// [`crate::providers::registry::RegistryInstallReply`]). A signed-in device only.
pub const PROVIDER_REGISTRY_UPDATE: &str = "/api/providers/{device}/{id}/update";
/// `GET`: owner-synced provider preferences (favorites, model order, hidden models, default chat/tasks
/// models) ([`crate::providers::picker::ProviderPreferences`]); `PUT`: save them. A signed-in
/// device only.
pub const PROVIDER_PREFERENCES: &str = "/api/providers/preferences";
/// `GET`: unified failover pools ([`crate::pools::PoolsPage`]); `POST`: create a pool
/// ([`crate::pools::PoolWrite`] → [`crate::pools::PoolView`]). A signed-in device only.
pub const POOLS: &str = "/api/pools";
/// `GET`: one pool ([`crate::pools::PoolView`]); `PUT`: update it ([`crate::pools::PoolWrite`]);
/// `DELETE`: remove it. A signed-in device only.
pub const POOL: &str = "/api/pools/{id}";
/// `GET`: structured failover history timeline ([`crate::pools::FailoverHistoryQuery`] →
/// [`crate::pools::FailoverHistoryPage`]). A signed-in device only.
pub const POOL_FAILOVER_HISTORY: &str = "/api/pools/failover-history";
/// `GET`: the agent tool permission mode (`full`, `web_and_tools`, `strict`) and effective CLI
/// flags ([`crate::agent_permissions::AgentPermissions`]); `PUT`: update the persisted mode
/// ([`crate::agent_permissions::AgentPermissionsRequest`]). A signed-in device only.
pub const AGENT_PERMISSIONS: &str = "/api/agent/permissions";
/// `GET`: the waitlists and whether the owner is on each ([`crate::waitlist::Waitlists`]).
pub const WAITLISTS: &str = "/api/waitlist";
/// `PUT`: join a waitlist ([`crate::waitlist::Waitlist`]); `{list}` is its id. A signed-in
/// device only.
pub const WAITLIST: &str = "/api/waitlist/{list}";
/// `POST`: where the server pushes this phone's alerts ([`crate::push::PushRegistration`]).
pub const DEVICES: &str = "/api/devices";
/// `POST`: where the server pushes this iPhone's live activities
/// ([`crate::live_activity::LiveActivityRegistration`]); `DELETE ?activityKey=`: forgets a token.
pub const LIVE_ACTIVITY: &str = "/api/push/live-activity";
/// `GET`: a one-time secret link's page; `POST`: its form. `{token}` is the link's token.
pub const SECRET_PAGE: &str = "/s/{token}";
/// `GET ?room=`: everything the app shows for a room (with `ETag`).
pub const STATE: &str = "/api/state";
/// `GET ?since=&rooms=&limit=`: monotonic cursor delta sync envelope (with weak `ETag`).
pub const SYNC: &str = "/api/sync";
/// `GET ?room=&before=&after=`: a page of a room's chat.
pub const HISTORY: &str = "/api/history";
/// `GET ?room=`: the reply as it is being written, as server-sent events.
pub const LIVE: &str = "/api/live";
/// `PUT`: updates the focused room on an active multiplexed Home SSE `v=5` stream.
pub const LIVE_FOCUS: &str = "/api/live/focus";
/// `POST`: say something in a room.
pub const TALK: &str = "/api/talk";
/// `POST ?name=`: store a file for the chat, the raw file as the body
/// ([`crate::uploads::UploadQuery`]).
pub const UPLOADS: &str = "/api/uploads";
/// `POST`: append one byte chunk to a resumable upload; `GET /api/uploads/chunks/{upload_id}`
/// reports the current server offset.
pub const UPLOADS_CHUNKS: &str = "/api/uploads/chunks";
/// `GET`: a stored file, by the `url` of its [`crate::chat::ChatFile`] (this prefix and the stored
/// name), with byte ranges.
pub const FILES: &str = "/uploads/";
/// `GET`: whether the server answers, and how late its runtime is (no sign-in).
pub const HEALTH: &str = "/health";
/// `GET`: how late the server's runtime is, and the work that held it.
pub const LOOP: &str = "/api/loop";
/// `POST`: the room's messages have been seen.
pub const SEEN: &str = "/api/seen";
/// `GET`: the machines that run sessions, their capacity and warnings.
pub const MACHINES: &str = "/api/machines";
/// `GET`: the theme; `POST`: change it.
pub const THEME: &str = "/api/theme";
/// `GET`: the ember's name; `POST`: change it ([`crate::ember_name`]).
pub const EMBER_NAME: &str = "/api/ember/name";
/// `POST`: the person's changes, one route for all of them
/// ([`crate::settings::SettingsAction`]).
pub const SETTINGS: &str = "/api/settings";
/// `POST`: the MCP endpoint a room's agent session calls, with the room's agent token. The
/// path is in [`crate::wire`].
pub const MCP_ROOM: &str = crate::wire::mcp::ROOM_PATH;

/// `POST`: the MCP endpoint a room's session on a hut calls, with the token made for that room
/// on that hut (ADR 0038). The path is in [`crate::wire`].
pub const MCP_HUT: &str = crate::wire::mcp::HUT_PATH;

/// `GET`: a room's target, what it runs on now and the huts to choose from; `POST`: change it
/// ([`crate::room_target`]). `{id}` is the room.
pub const ROOM_TARGET: &str = "/api/rooms/{id}/target";

/// `POST`: clear a room's kept session and context window so the next turn starts afresh.
/// `{id}` is the room. A signed-in device only.
pub const ROOM_SESSION_RESET: &str = "/api/rooms/{id}/session/reset";

/// `PATCH`: update a top-level room or channel's name, description, Space, legacy project link, or
/// archive state ([`crate::rooms::RoomUpdateRequest`] → [`crate::rooms::RoomUpdateResponse`]).
/// `DELETE`: permanently delete a channel and its bounded child task threads (never Main, a
/// configured agent's room, or a family room). `{id}` is the room. A signed-in device only.
pub const ROOM: &str = "/api/rooms/{id}";

/// Deprecated compatibility route for a room's model picker
/// ([`crate::providers::picker::PickerPage`], [`crate::providers::picker::PickerChange`]).
/// Backed by Agent Brain / Space `ComputePolicy` resolution. `{id}` is the room. A signed-in
/// device only.
pub const ROOM_PICKER: &str = "/api/rooms/{id}/picker";

/// `POST`: a new Channel, `#` public or `🔒` private, with its Agents ([`crate::scopes`]).
pub const CHANNELS: &str = "/api/channels";

/// `GET`: a room as a Scope: its Space, visibility, Agents, star and external connections
/// ([`crate::scopes`]). `{id}` is the room.
pub const ROOM_SCOPE: &str = "/api/rooms/{id}/scope";

/// `PUT`: a Scope's whole roster of Agents and their modes ([`crate::scopes`]);
/// [`ROOM_ROSTER`] is the canonical Space-isolated roster endpoint.
pub const ROOM_AGENTS: &str = "/api/rooms/{id}/agents";

/// `PUT`: replace a Scope's Agent roster with strict Space and principal isolation
/// ([`crate::scopes::RosterChange`] → [`crate::scopes::ScopeView`]).
pub const ROOM_ROSTER: &str = "/api/rooms/{id}/roster";

/// `POST`: invite an Agent into a bounded Thread or Task as an isolated `thread_guest`
/// ([`crate::scopes::NewThreadGuest`] → [`crate::scopes::ScopeView`]).
pub const ROOM_GUESTS: &str = "/api/rooms/{id}/guests";

/// `GET`: complete Group Info payload including Space metadata, group brief, members,
/// notification/mute state, and counts ([`crate::scopes::GroupInfoResponse`]).
pub const ROOM_INFO: &str = "/api/rooms/{id}/info";

/// `POST`: add one or more same-Space or cross-Space Guest agents to a group channel
/// ([`crate::scopes::AddGroupMembersRequest`] → [`crate::scopes::GroupMemberMutationResponse`]).
pub const ROOM_MEMBERS: &str = "/api/rooms/{id}/members";

/// `PATCH`: update a group member's participation mode or past-history sharing;
/// `DELETE`: remove the member from the group channel ([`crate::scopes`]).
pub const ROOM_MEMBER: &str = "/api/rooms/{id}/members/{agent_id}";

/// `GET ?q=`: grouped `@mention` candidates (`inGroup` vs `canAdd` for 1-tap add)
/// ([`crate::scopes::MentionCandidatesResponse`]).
pub const ROOM_MENTION_CANDIDATES: &str = "/api/rooms/{id}/mention-candidates";

/// `PUT`: star a Scope; `DELETE`: unstar it ([`crate::scopes`]).
pub const ROOM_STAR: &str = "/api/rooms/{id}/star";

/// `POST`: let someone from outside the Space into a Scope ([`crate::scopes`]).
pub const ROOM_EXTERNAL: &str = "/api/rooms/{id}/external";

/// `DELETE`: take an external connection back ([`crate::scopes`]). `{id}` is the connection.
pub const EXTERNAL_CONNECTION: &str = "/api/external/{id}";

/// `GET`: a room's notification preferences; `PATCH`: update them
/// ([`crate::room_notifications`]). `{id}` is the room.
pub const ROOM_NOTIFICATIONS: &str = "/api/rooms/{id}/notifications";

/// `GET`: an answer's whole trace ([`crate::trace::MessageTrace`]). `{id}` is the message.
pub const MESSAGE_TRACE: &str = "/api/messages/{id}/trace";

/// `POST`: branch a room message into a task and its anchored thread
/// ([`crate::task_thread::BranchTaskRequest`]). `{id}` is the message.
pub const MESSAGE_BRANCH: &str = "/api/messages/{id}/branch";

/// `POST`: pin a message in its room; `DELETE`: unpin it ([`crate::chat::PinMessageReply`]).
/// `{id}` is the message.
pub const MESSAGE_PIN: &str = "/api/messages/{id}/pin";

/// `POST`: start a task the assistant proposed in room `{id}`
/// ([`crate::proposals::ProposalReply`]); starting one already started answers it as it is.
pub const ROOM_PROPOSAL_START: &str = "/api/rooms/{id}/proposals/{proposal_id}/start";

/// `POST`: set aside a task the assistant proposed in room `{id}`
/// ([`crate::proposals::ProposalReply`]); a started one stays started.
pub const ROOM_PROPOSAL_DISMISS: &str = "/api/rooms/{id}/proposals/{proposal_id}/dismiss";

/// `POST`: send a steering message from a task thread's composer
/// ([`crate::task_thread::ThreadSteerRequest`]). `{id}` is the thread room.
pub const ROOM_STEER: &str = "/api/rooms/{id}/steer";

/// `GET`: a node's card ([`crate::node::NodeCardResponse`]); `PUT`: set it
/// ([`crate::node::SetNodeCardRequest`] → [`crate::node::NodeCard`]). `{id}` is the room.
pub const ROOM_CARD: &str = "/api/rooms/{id}/card";

/// `GET`: a node's sideways links ([`crate::node::NodeLinksResponse`]); `POST`: create or update
/// one ([`crate::node::SetNodeLinkRequest`] → [`crate::node::SetNodeLinkReply`]). `{id}` is the
/// room.
pub const ROOM_LINKS: &str = "/api/rooms/{id}/links";

/// `DELETE`: remove a sideways link (`{id}` is the room, `{link_id}` is the link row id).
pub const ROOM_LINK: &str = "/api/rooms/{id}/links/{link_id}";

/// The instance `id` on `device` ([`PROVIDER`]). A runner's name and an instance's id need no
/// escaping (letters, digits, `-` and `_`).
#[must_use]
pub fn provider(device: &str, id: &str) -> String {
    format!("{PROVIDERS}/{device}/{id}")
}

/// Proof-gated ACP Registry install route for `device` ([`PROVIDER_REGISTRY_INSTALL`]).
#[must_use]
pub fn provider_registry_install(device: &str) -> String {
    format!("{PROVIDERS}/{device}/registry")
}

/// Proof-gated ACP Registry update route for `id` on `device` ([`PROVIDER_REGISTRY_UPDATE`]).
#[must_use]
pub fn provider_registry_update(device: &str, id: &str) -> String {
    format!("{PROVIDERS}/{device}/{id}/update")
}

/// The target of room `id`.
#[must_use]
pub fn room_target(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/target")
}

/// The route of room `id` ([`ROOM`]).
#[must_use]
pub fn room(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}")
}

/// The Scope view route of room `id` ([`ROOM_SCOPE`]).
#[must_use]
pub fn room_scope(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/scope")
}

/// The canonical Space-isolated roster route of room `id` ([`ROOM_ROSTER`]).
#[must_use]
pub fn room_roster(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/roster")
}

/// The bounded-Thread guest invitation route of room `id` ([`ROOM_GUESTS`]).
#[must_use]
pub fn room_guests(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/guests")
}

/// The complete Group Info route of room `id` ([`ROOM_INFO`]).
#[must_use]
pub fn room_info(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/info")
}

/// The group members collection route of room `id` ([`ROOM_MEMBERS`]).
#[must_use]
pub fn room_members(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/members")
}

/// The individual group member route for `agent_id` in room `id` ([`ROOM_MEMBER`]).
#[must_use]
pub fn room_member(id: crate::ids::RoomId, agent_id: &str) -> String {
    format!("/api/rooms/{id}/members/{agent_id}")
}

/// The grouped `@mention` candidates route of room `id` ([`ROOM_MENTION_CANDIDATES`]).
#[must_use]
pub fn room_mention_candidates(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/mention-candidates")
}

/// Guided engine setup on the runner `machine` ([`RUNNER_SETUP_ENGINE`]).
#[must_use]
pub fn runner_setup_engine(machine: &str) -> String {
    format!("/api/runners/{machine}/setup-engine")
}

/// The guided setup job `job` on `machine` ([`RUNNER_SETUP_ENGINE_JOB`]).
#[must_use]
pub fn runner_setup_engine_job(machine: &str, job: &str) -> String {
    format!("/api/runners/{machine}/setup-engine/{job}")
}

/// The picker route of room `id`.
#[must_use]
pub fn room_picker(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/picker")
}

/// [`ROOM_SESSION_RESET`] for room `id`.
#[must_use]
pub fn room_session_reset(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/session/reset")
}

/// `GET`: every Space ([`crate::spaces::SpacesPage`]); `POST`: a new one
/// ([`crate::spaces::SpaceWrite`] → [`crate::spaces::SpaceView`]). A signed-in device only.
pub const SPACES: &str = "/api/spaces";
/// `PATCH`: change a Space ([`crate::spaces::SpacePatch`]); `DELETE`: remove it (never the
/// Personal Space). A signed-in device only.
pub const SPACE: &str = "/api/spaces/{id}";
/// `GET`: every connection and the week's numbers ([`crate::connections::ConnectionsPage`]).
/// A signed-in device only.
pub const CONNECTIONS: &str = "/api/connections";
/// `GET`: one connection ([`crate::connections::ConnectionView`]); `PATCH`: change it
/// ([`crate::connections::ConnectionPatch`]); `DELETE`: disconnect it (its ledger stays).
pub const CONNECTION: &str = "/api/connections/{id}";
/// `GET`: one connection's action ledger, newest first
/// ([`crate::connections::ConnectionActivityPage`]).
pub const CONNECTION_ACTIVITY: &str = "/api/connections/{id}/activity";
/// `GET`: what waits on one connection: its dependency links
/// ([`crate::connections::ConnectionDependenciesPage`]).
pub const CONNECTION_DEPENDENCIES: &str = "/api/connections/{id}/dependencies";
/// `GET`: server-sent `connection.changed`, `connection.removed`, `connection.flow`,
/// `connection.auth_expired` and `connection.recovered` events
/// ([`crate::connections::ConnectionEvent`]).
pub const CONNECTION_EVENTS: &str = "/api/connections/events";
/// `POST`: start signing the connection in again ([`crate::connections::ConnectionFlow`]).
pub const CONNECTION_REAUTH: &str = "/api/connections/{id}/reauth";
/// `POST`: start signing in a new app connection ([`crate::connections::ConnectionStart`]).
pub const CONNECTION_OAUTH_START: &str = "/api/connections/oauth/start";
/// `GET`: where a provider sends the owner's browser back after a sign-in. No token: the
/// flow's one-time state is the proof.
pub const CONNECTION_OAUTH_CALLBACK: &str = "/api/connections/oauth/callback";
/// `GET`: one sign-in flow ([`crate::connections::ConnectionFlow`]).
pub const CONNECTION_FLOW: &str = "/api/connections/flows/{flowId}";
/// `POST`: what an MCP server is and offers, nothing saved ([`crate::connections::McpProbe`]).
pub const CONNECTION_MCP_PROBE: &str = "/api/connections/mcp/probe";
/// `POST`: add an MCP server ([`crate::connections::McpAddRequest`]).
pub const CONNECTION_MCP: &str = "/api/connections/mcp";
/// `POST`: connect an app-password `IMAP`/`SMTP` mailbox ([`crate::connections::ImapConnectRequest`]).
pub const CONNECTION_IMAP: &str = "/api/connections/imap";
/// `GET`/`PUT`/`PATCH`: a connector's multi-account routing rules
/// ([`crate::connections::ConnectorRoutingView`]).
pub const CONNECTOR_ROUTING: &str = "/api/connections/connectors/{connector}/routing";

/// The Space `id` ([`SPACE`]).
#[must_use]
pub fn space(id: i64) -> String {
    format!("{SPACES}/{id}")
}

/// The connection `id` ([`CONNECTION`]).
#[must_use]
pub fn connection(id: &str) -> String {
    format!("{CONNECTIONS}/{id}")
}

/// Signing the connection `id` in again ([`CONNECTION_REAUTH`]).
#[must_use]
pub fn connection_reauth(id: &str) -> String {
    format!("{CONNECTIONS}/{id}/reauth")
}

/// The sign-in flow `id` ([`CONNECTION_FLOW`]).
#[must_use]
pub fn connection_flow(id: &str) -> String {
    format!("{CONNECTIONS}/flows/{id}")
}

/// What waits on the connection `id` ([`CONNECTION_DEPENDENCIES`]).
#[must_use]
pub fn connection_dependencies(id: &str) -> String {
    format!("{CONNECTIONS}/{id}/dependencies")
}

/// The connection `id`'s activity ([`CONNECTION_ACTIVITY`]).
#[must_use]
pub fn connection_activity(id: &str) -> String {
    format!("{CONNECTIONS}/{id}/activity")
}

/// The connector `connector`'s multi-account routing rules ([`CONNECTOR_ROUTING`]).
#[must_use]
pub fn connector_routing(connector: &str) -> String {
    format!("{CONNECTIONS}/connectors/{connector}/routing")
}

/// The pool `id` ([`POOL`]).
#[must_use]
pub fn pool(id: &str) -> String {
    format!("{POOLS}/{id}")
}

/// The notification preferences route of room `id`.
#[must_use]
pub fn room_notifications(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/notifications")
}

/// The card route of room `id`.
#[must_use]
pub fn room_card(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/card")
}

/// The sideways links route of room `id`.
#[must_use]
pub fn room_links(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/links")
}

/// The sideways link delete route for room `id` and `link_id`.
#[must_use]
pub fn room_link(id: crate::ids::RoomId, link_id: i64) -> String {
    format!("/api/rooms/{id}/links/{link_id}")
}

/// The branch route of message `id`.
#[must_use]
pub fn message_branch(id: crate::ids::MessageId) -> String {
    format!("/api/messages/{id}/branch")
}

/// The pin route of message `id`.
#[must_use]
pub fn message_pin(id: crate::ids::MessageId) -> String {
    format!("/api/messages/{id}/pin")
}

/// The start route of proposal `proposal` in room `id`.
#[must_use]
pub fn room_proposal_start(id: crate::ids::RoomId, proposal: crate::ids::ProposalId) -> String {
    format!("/api/rooms/{id}/proposals/{proposal}/start")
}

/// The dismiss route of proposal `proposal` in room `id`.
#[must_use]
pub fn room_proposal_dismiss(id: crate::ids::RoomId, proposal: crate::ids::ProposalId) -> String {
    format!("/api/rooms/{id}/proposals/{proposal}/dismiss")
}

/// The steering route of thread room `id`.
#[must_use]
pub fn room_steer(id: crate::ids::RoomId) -> String {
    format!("/api/rooms/{id}/steer")
}

/// The trace of message `id`.
#[must_use]
pub fn message_trace(id: crate::ids::MessageId) -> String {
    format!("/api/messages/{id}/trace")
}

/// `POST`: the MCP endpoint the runners' sessions call, with the runner sessions' token: a
/// task's plan and the task. The path is in [`crate::wire`].
pub const MCP_RUNNER: &str = crate::wire::mcp::RUNNER_PATH;

/// `GET`: the owner's Mac, as its row shows it: online, locked, idle ([`crate::mac::MacStatus`]).
pub const MAC: &str = "/api/mac";
/// `POST`: lock the Mac's screen now.
pub const MAC_LOCK: &str = "/api/mac/lock";
/// `GET`: the server's backup, a `.tar.gz` of a consistent snapshot of its database and the
/// files it keeps.
pub const BACKUP: &str = "/api/backup";
/// `POST`: mint a short-lived, single-use workspace transfer code
/// ([`crate::workspace::TransferCodeRequest`] → [`crate::workspace::TransferCodeResponse`]).
pub const WORKSPACE_TRANSFER_CODE: &str = "/api/workspace/transfer-code";
/// `POST`: stream an end-to-end AEAD-encrypted workspace archive
/// ([`crate::workspace::WorkspaceExportRequest`]).
pub const WORKSPACE_EXPORT: &str = "/api/workspace/export";
/// `POST`: decrypt, verify, and atomically restore an encrypted workspace archive
/// ([`crate::workspace::WorkspaceRestoreResponse`]).
pub const WORKSPACE_RESTORE: &str = "/api/workspace/restore";
/// `POST`: sign a primary handover statement or commit local source demotion
/// ([`crate::workspace::WorkspaceHandoverRequest`] → [`crate::workspace::WorkspaceHandoverResponse`]).
pub const WORKSPACE_HANDOVER: &str = "/api/workspace/handover";
/// `POST`: start an asynchronous workspace pull, atomic restore, and optional primary promotion
/// ([`crate::workspace::StartMigrationRequest`] → [`crate::workspace::WorkspaceMigrationJob`]).
pub const WORKSPACE_MIGRATIONS: &str = "/api/workspace/migrations";
/// `GET`: snapshot of a workspace migration job ([`crate::workspace::WorkspaceMigrationJob`]).
pub const WORKSPACE_MIGRATION: &str = "/api/workspace/migrations/{id}";
/// `GET`: SSE stream of structured workspace migration progress events
/// ([`crate::workspace::WorkspaceMigrationEvent`]).
pub const WORKSPACE_MIGRATION_EVENTS: &str = "/api/workspace/migrations/{id}/events";
/// `POST`: start or stop recording a call on the Mac ([`crate::calls::RecordCallRequest`]).
pub const CALLS_RECORD: &str = "/api/calls/record";
/// `POST ?name=&words=`: speech to text, the raw recording as the body
/// ([`crate::transcribe::TranscribeQuery`]).
pub const TRANSCRIBE: &str = "/api/transcribe";
/// `GET`: the MCP servers and skills with their switches; `POST`: switch one, or reconnect a
/// server ([`crate::switches::SwitchAction`]).
pub const SWITCHES: &str = "/api/switches";
/// `GET`: what the assistant knows about the person, and its rules on trial.
pub const FACTS: &str = "/api/facts";
/// `GET ?id=<fact id>`: the pieces of the record that say what a fact says, which "Forget
/// everywhere" offers to take out with it ([`crate::facts::ForgetPreview`]).
pub const FACT_FORGET: &str = "/api/facts/forget";
/// `GET`: everything the assistant keeps about the person, as one zip: the context folder (one
/// file per fact, the profile) and `memory.json` (notes, corrections, rules).
pub const MEMORY_EXPORT: &str = "/api/memory/export";
/// `POST`: pair, rename, unpair or pause a Chrome profile ([`crate::chrome::ChromeAction`]).
pub const CHROME: &str = "/api/chrome";
/// `GET`: locally discovered Chrome/Chromium/Brave/Arc browser profiles cross-referenced with
/// paired Chrome extension profiles ([`crate::chrome::DiscoveredChromeProfilesPage`]).
pub const CHROME_DISCOVERED: &str = "/api/chrome/discovered";
/// `GET ?q=&limit=&...`: tasks from the whole list ([`crate::task_search::TaskQuery`]);
/// `GET /{id}`: one task's page ([`crate::task_page::TaskPage`]); `PATCH /{id}`: the person
/// renames it ([`crate::task_rename::RenameTask`]); `POST /{id}/message`: the person writes on
/// `POST /{id}/message`: the person writes on it ([`crate::task_message::TaskMessageRequest`]).
pub const TASKS: &str = "/api/tasks";
/// `POST`: the tasks a filter keeps, sorted, with each value's count
/// ([`crate::task_filter::TaskQueryRequest`] → [`crate::task_filter::TaskQueryAnswer`]).
pub const TASKS_QUERY: &str = "/api/tasks/query";
/// `POST`: plain words read as a filter to offer ([`crate::task_filter::ParseRequest`] →
/// [`crate::task_filter::ParsedFilter`]).
pub const TASKS_PARSE: &str = "/api/tasks/parse";
/// `GET`: the built-in and saved views ([`crate::task_filter::TaskViews`]); `POST`: save one
/// ([`crate::task_filter::NewTaskView`]).
pub const TASK_VIEWS: &str = "/api/task-views";
/// `PATCH`: change a saved view ([`crate::task_filter::TaskViewPatch`]); `DELETE`: drop it.
pub const TASK_VIEW: &str = "/api/task-views/{id}";
/// `GET ?device=`: the live view of the assistant's browser, its address and sign-in
/// ([`crate::browser::BrowserSessionQuery`]).
pub const BROWSER_SESSION: &str = "/api/browser/session";
/// `POST`: take the assistant's browser over, give it back, or drive its toolbar
/// ([`crate::browser::BrowserInput`]).
pub const BROWSER_INPUT: &str = "/api/browser/input";
/// `POST ?name=`: a file for the page's file field, the raw file as the body
/// ([`crate::uploads::UploadQuery`]).
pub const BROWSER_UPLOAD: &str = "/api/browser/upload";
/// `GET`: the latest picture of the browser's page (JPEG); 404 while the person drives.
pub const BROWSER_FRAME: &str = "/api/browser/frame.jpg";

/// `GET`: the page of task `id`; `PATCH`: rename it.
#[must_use]
pub fn task(id: crate::ids::TaskId) -> String {
    format!("{TASKS}/{id}")
}

/// `PATCH` or `DELETE`: saved view `id`.
#[must_use]
pub fn task_view(id: i64) -> String {
    format!("{TASK_VIEWS}/{id}")
}

/// `POST`: a message on task `id`.
#[must_use]
pub fn task_message(id: crate::ids::TaskId) -> String {
    format!("{TASKS}/{id}/message")
}

/// `GET ?task=&room=&direct`: the sessions on the runners; `POST`: open one of the person's own
/// ([`crate::runner::new_session::OpenSession`]). One session's routes are under it
/// ([`session`]).
pub const RUNNER_SESSIONS: &str = "/api/runner/sessions";
/// `GET ?machine=&path=`: a runner machine's folders, for a new session
/// ([`crate::runner::new_session::FolderQuery`]).
pub const RUNNER_FOLDERS: &str = "/api/runner/folders";
/// `GET ?machine=&cwd=`: a repository's branches on a runner machine, for a new session's
/// worktree ([`crate::runner::new_session::BranchQuery`]).
pub const RUNNER_BRANCHES: &str = "/api/runner/branches";

/// `GET`: the runners the server knows ([`crate::runner::pairing::RunnersPage`]). One
/// paired runner is [`runner`].
pub const RUNNERS: &str = "/api/runners";
/// `POST`: guided setup of an engine on the runner `machine`
/// ([`crate::engine_setup::EngineSetupRequest`]), answered with its job.
pub const RUNNER_SETUP_ENGINE: &str = "/api/runners/{machine}/setup-engine";
/// `GET`: a guided setup job ([`crate::engine_setup::EngineSetupJob`]).
pub const RUNNER_SETUP_ENGINE_JOB: &str = "/api/runners/{machine}/setup-engine/{job_id}";
/// `GET`/`PUT`: how the built-in services run their model calls
/// ([`crate::builtin_ai::BuiltinAiView`]).
pub const BUILTIN_AI: &str = "/api/settings/builtin-ai";
/// `POST`: tries a built-in AI choice on a sample message
/// ([`crate::builtin_ai::BuiltinAiTestResult`]).
pub const BUILTIN_AI_TEST: &str = "/api/settings/builtin-ai/test";
/// `GET`/`PUT`: which inbound chats and sources stay local-only, local-only rooms, and explicit
/// room overrides ([`crate::intake_privacy::IntakePrivacyView`]).
pub const INTAKE_PRIVACY: &str = "/api/privacy/intake";
/// `GET`: the gates' receipts with the numbers behind each ([`crate::lab::LabTrace`]),
/// developer mode's Lab.
pub const LAB_TRACE: &str = "/api/lab/trace";
/// `GET`/`POST`: the owner's verdicts on receipts ([`crate::lab::LabLabels`],
/// [`crate::lab::LabLabelRequest`]).
pub const LAB_LABELS: &str = "/api/lab/labels";
/// `GET`: the window measured, against an equal-budget random baseline
/// ([`crate::lab::LabScoreboard`]).
pub const LAB_SCOREBOARD: &str = "/api/lab/scoreboard";
/// `POST`: the window's receipts decided again under candidate thresholds, changing nothing
/// ([`crate::lab::LabReplay`]).
pub const LAB_REPLAY: &str = "/api/lab/replay";
/// `PUT`: the app's fresh sign-in for Ember Lite, held in memory
/// ([`crate::engine_setup::LiteTokenRequest`]).
pub const LITE_TOKEN: &str = "/api/account/lite-token";
/// `POST`: a one-time code a new runner pairs with
/// ([`crate::runner::pairing::RunnerCode`]), for a signed-in device.
pub const RUNNER_CODES: &str = "/api/runners/codes";
/// `GET`: a runner's own connection to the server, a WebSocket opened with its token
/// ([`crate::runner::link`]).
pub const RUNNER_CONNECT: &str = crate::runner::link::CONNECT_PATH;
/// `POST`: a new runner trades a one-time code for its token
/// ([`crate::runner::pairing::PairRunner`]); no session, the code is the proof.
pub const RUNNER_PAIR: &str = "/api/runner/pair";

/// `DELETE`: forget the paired runner `name` (a name
/// [`is_runner_name`](crate::runner::pairing::is_runner_name) takes, so it needs no escaping).
#[must_use]
pub fn runner(name: &str) -> String {
    format!("{RUNNERS}/{name}")
}

/// One route of session `id`: `transcript`, `live`, `send`, `stop`, `interrupt`, `settings` or
/// `task` (see [`crate::runner`]).
#[must_use]
pub fn session(id: &crate::ids::SessionId, route: SessionRoute) -> String {
    format!("{RUNNER_SESSIONS}/{id}/{}", route.as_str())
}

/// A route of one session ([`session`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionRoute {
    /// `GET`: its transcript.
    Transcript,
    /// `GET`: its live stream.
    Live,
    /// `POST`: the person's message.
    Send,
    /// `POST`: stop it, what is queued too.
    Stop,
    /// `POST`: stop the running turn only.
    Interrupt,
    /// `POST`: its model and effort.
    Settings,
    /// `POST`: move it to another task ([`crate::runner::actions::MoveSession`]).
    Task,
    /// `POST`: promote an untracked session into a task thread ([`crate::task_thread::TrackSessionRequest`]).
    Track,
}

impl SessionRoute {
    /// The route's last part.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transcript => "transcript",
            Self::Live => "live",
            Self::Send => "send",
            Self::Stop => "stop",
            Self::Interrupt => "interrupt",
            Self::Settings => "settings",
            Self::Task => "task",
            Self::Track => "track",
        }
    }
}

/// `GET`: every place the assistant works and connection it reads through, live
/// ([`crate::environments::EnvPage`]).
pub const ENVIRONMENTS: &str = "/api/environments";
/// `POST`: one of those rows' actions: look again, a re-pair or sign-in link, start, unlink
/// ([`crate::environments::EnvActionRequest`]).
pub const ENVIRONMENTS_CHECK: &str = "/api/environments/check";
/// `POST`: check every Claude account's use now ([`crate::usage::UsageCheckReply`]).
pub const USAGE_CHECK: &str = "/api/usage/check";
/// `GET ?fresh=1`: the background jobs on the machines ([`crate::jobs::JobsPage`]).
pub const JOBS: &str = "/api/jobs";

/// `POST`: stop a job, or clear a failed one ([`crate::jobs::JobActionRequest`]).
#[must_use]
pub fn job_action(action: crate::jobs::JobAction) -> String {
    format!("{JOBS}/{}", action.as_str())
}

/// `GET`: the Dark room; `POST`: a message, answered as server-sent events; `DELETE`: clear it.
pub const DARK: &str = "/api/dark";

/// `GET`: everything with a next run ([`crate::scheduled::ScheduledPage`]).
pub const SCHEDULED: &str = "/api/scheduled";

/// `GET ?from=&to=`: the calendar for a range of days ([`crate::calendar::CalendarQuery`],
/// [`crate::calendar::CalendarPage`]).
pub const CALENDAR: &str = "/api/calendar";

/// `GET`: every quick note ([`crate::notes::NotesPage`]); `POST`: one saved
/// ([`crate::notes::NoteSave`]).
pub const NOTES: &str = "/api/notes";

/// The release feeds and their payloads: `GET /v{format}/{platform}` a feed
/// ([`release_feed`]), `GET /files/{name}` a payload, sent as it is (never compressed).
pub const RELEASES: &str = "/api/releases";

/// `GET`: the release feed of `platform` in `format` (`404` when nothing is published).
#[must_use]
pub fn release_feed(format: u32, platform: &crate::releases::Platform) -> String {
    format!("{RELEASES}/v{format}/{platform}")
}
/// `GET`: the Goals Compass ([`crate::goals::GoalCompass`]).
pub const GOALS_COMPASS: &str = "/api/goals/compass";
/// `PATCH`: a goal's title, rank, deadline or snooze ([`crate::goals::GoalPatch`]).
pub const GOAL: &str = "/api/goals/{id}";
/// `GET`, `POST`, `PUT`, `DELETE`: a goal's links to Spaces, Channels and task subtrees
/// ([`crate::goals::GoalLinks`]).
pub const GOAL_LINKS: &str = "/api/goals/{id}/links";
/// `POST`: snooze a goal's drift nudges ([`crate::goals::SnoozeNudge`]).
pub const GOAL_NUDGE_SNOOZE: &str = "/api/goals/{id}/nudge/snooze";

/// The path of the goal `id`'s links.
#[must_use]
pub fn goal_links(id: crate::ids::GoalId) -> String {
    format!("/api/goals/{}/links", id.get())
}

/// `GET`: one task with its history, subtasks, findings, links and runs. `{id}` is its number.
pub const TASK: &str = "/api/tasks/{id}";
/// `POST`: the person's reply on a task's page ([`crate::task_message::TaskMessageRequest`]).
pub const TASK_MESSAGE: &str = "/api/tasks/{id}/message";
/// `GET`: a file a task produced, in byte ranges.
pub const ARTIFACT: &str = "/api/artifacts/{id}";
/// `GET`: a small JPEG of a picture or a video a task produced.
pub const ARTIFACT_THUMB: &str = "/api/artifacts/{id}/thumb";
/// `POST`: a program tells the assistant something ([`crate::wake::EventRequest`]).
pub const EVENTS: &str = "/api/events";

/// `POST ?call=&track=&last=`: one track of a recorded call, its audio as the body
/// ([`crate::calls::TrackQuery`]).
pub const CALLS_IN: &str = "/api/calls/in";
/// `POST ?call=&track=&t=`: a few seconds of a call being recorded, for its live transcript
/// ([`crate::calls::ChunkQuery`]).
pub const CALLS_LIVE: &str = "/api/calls/live";
/// `GET`: the latest calls.
pub const CALLS: &str = "/api/calls";
/// `GET`: a call's transcript, as Markdown. `{id}` is the call's id.
pub const CALL_TRANSCRIPT: &str = "/api/calls/{id}/transcript";
/// `GET`: a call's live lines and the copilot's hints. `{id}` is the call's id.
pub const CALL_LIVE: &str = "/api/calls/{id}/live";
/// `POST`: a key for one voice call with the assistant.
pub const VOICE_SESSION: &str = "/api/voice/session";
/// `POST`: the voice call asks the assistant ([`crate::voice::VoiceAsk`]).
pub const VOICE_ASK: &str = "/api/voice/ask";
/// `POST`: the voice call ended ([`crate::voice::VoiceDone`]).
pub const VOICE_DONE: &str = "/api/voice/done";
/// `POST`: the phone's daily health summaries ([`crate::health_data::HealthUpload`]). Not to be
/// confused with [`HEALTH`], the server's own health.
pub const HEALTH_DAYS: &str = "/api/health";
/// `POST`: the Mac helper's screen-time totals ([`crate::health_data::ScreenTimeUpload`]).
pub const SCREENTIME: &str = "/api/screentime";
/// `GET`, upgraded: the browser extension's WebSocket.
pub const CHROME_WS: &str = "/api/chrome/ws";
/// `GET`: the page a Chrome profile opens to pair (its code after `#`).
pub const CHROME_PAIR: &str = "/chrome/pair";
/// `GET ?code=`: how a pairing link stands ([`crate::browser::ChromePairStatus`]).
pub const CHROME_PAIR_STATUS: &str = "/chrome/pair/status";
/// `GET`: the browser extension as a zip, to load unpacked (the pairing page links to it).
pub const CHROME_EXTENSION_ZIP: &str = "/chrome/opensecond-extension.zip";
/// [`CHROME_EXTENSION_ZIP`] and its pre-rename alias: the server serves both.
pub const CHROME_EXTENSION_ZIPS: crate::wire::Renamed =
    [CHROME_EXTENSION_ZIP, "/chrome/emberhut-extension.zip"];
/// `GET ?space=&principalKind=&includeGuests=&includeDisabled=`: list agents
/// ([`crate::agents::AgentsQuery`] → [`crate::agents::AgentsPage`]); `POST`: a new one
/// ([`crate::agents::NewAgent`]).
pub const AGENTS: &str = "/api/agents";
/// `GET`: an agent with its lists ([`crate::agents::AgentPage`]); `PATCH`: change it
/// ([`crate::agents::AgentChange`]); `DELETE`: delete it. `{id}` is its id.
pub const AGENT: &str = "/api/agents/{id}";
/// `PUT`: an agent's whole list of channels ([`crate::agents::ChannelsRequest`]).
pub const AGENT_CHANNELS: &str = "/api/agents/{id}/channels";
/// `PUT`: an agent's whole list of tools ([`crate::agents::ToolsRequest`]).
pub const AGENT_TOOLS: &str = "/api/agents/{id}/tools";
/// `PUT`: an agent's whole list of accounts ([`crate::agents::AccountsRequest`]).
pub const AGENT_ACCOUNTS: &str = "/api/agents/{id}/accounts";
/// `PUT`: an agent's whole list of policies ([`crate::agents::PoliciesRequest`]).
pub const AGENT_POLICIES: &str = "/api/agents/{id}/policies";
/// `POST`: a message from one of an agent's channels, from its bridge, with the agent's
/// inbound bearer token ([`crate::agents::InboundMessage`]).
pub const AGENT_INBOUND: &str = "/api/agents/{id}/inbound";
/// `POST`: a note from an agent's bridge about the bridge itself, with the agent's inbound
/// bearer token ([`crate::agents::InboundNote`]).
pub const AGENT_NOTES: &str = "/api/agents/{id}/notes";
/// `POST`: a click on one of an agent's approval buttons in Slack, as its bridge's Socket Mode
/// connection received it (Slack's `block_actions` payload), with the agent's inbound bearer
/// token.
pub const AGENT_SLACK_ACTIONS: &str = "/api/agents/{id}/slack-actions";
/// `GET`: every external approver ([`crate::agents::ApproversPage`]); `POST`: a new one
/// ([`crate::agents::Approver`]).
pub const APPROVERS: &str = "/api/approvers";
/// `PATCH`: change an approver ([`crate::agents::ApproverChange`]); `DELETE`: delete it.
pub const APPROVER: &str = "/api/approvers/{id}";
/// `GET`: the trusted requesters; `PUT`: the whole list
/// ([`crate::agents::TrustedRequestersPage`]).
pub const TRUSTED_REQUESTERS: &str = "/api/trusted-requesters";
/// `GET ?state=&agent=`: approval requests ([`crate::approvals::ApprovalsQuery`],
/// [`crate::approvals::ApprovalsPage`]).
pub const APPROVALS: &str = "/api/approvals";
/// `GET`: one request ([`crate::approvals::ApprovalReply`]). `{id}` is its number.
pub const APPROVAL: &str = "/api/approvals/{id}";
/// `POST`: the owner's decision ([`crate::approvals::DecisionRequest`]).
pub const APPROVAL_DECISION: &str = "/api/approvals/{id}/decision";
/// `POST`: withdraw a request ([`crate::approvals::WithdrawRequest`]).
pub const APPROVAL_WITHDRAW: &str = "/api/approvals/{id}/withdraw";
/// `POST`: use an approval before a step, with the agent's room token
/// ([`crate::approvals::UseRequest`], [`crate::approvals::UseReply`]).
pub const APPROVAL_USE: &str = "/api/approvals/{id}/use";
/// `POST`: an approver's own app answers, signed with its secret
/// ([`crate::approvals::WebhookDecision`]).
pub const APPROVAL_WEBHOOK: &str = "/api/approvals/{id}/webhook";
/// `POST`: Slack's interactivity call for an approval DM's buttons, signed by Slack.
pub const APPROVALS_SLACK: &str = "/api/approvals/slack";
/// `GET`: a signed link's one-time page; `POST`: its decision. `{token}` is the link's token.
pub const APPROVE_PAGE: &str = "/approve/{token}";
/// `GET`: registered microkernel plugins, their health, routes, and UI slots ([`crate::plugins::PluginsPage`]).
pub const PLUGINS: &str = "/api/plugins";
/// Base path for built-in official extension toggles (`PATCH /api/plugins/builtin/{id}`).
pub const BUILTIN_PLUGINS: &str = "/api/plugins/builtin";
/// `PATCH`: enable or disable a built-in official extension live
/// ([`crate::plugins::UpdateBuiltinPluginRequest`] → [`crate::plugins::UpdateBuiltinPluginResponse`]).
pub const BUILTIN_PLUGIN: &str = "/api/plugins/builtin/{id}";
/// `GET`: installed external out-of-process plugins ([`crate::plugins::ExternalPluginsPage`]).
pub const EXTERNAL_PLUGINS: &str = "/api/plugins/external";
/// `POST`: probe a loopback external plugin manifest and optionally install it fail-closed
/// ([`crate::plugins::InstallExternalPluginRequest`] → [`crate::plugins::InstallExternalPluginResponse`]).
pub const EXTERNAL_PLUGIN_INSTALL: &str = "/api/plugins/external/install";
/// `PATCH`: enable/disable or update config of an installed external plugin
/// ([`crate::plugins::UpdateExternalPluginRequest`] → [`crate::plugins::ExternalPluginRecord`]);
/// `DELETE`: uninstall it ([`crate::plugins::DeleteExternalPluginResponse`]).
pub const EXTERNAL_PLUGIN: &str = "/api/plugins/external/{id}";
/// `POST`: explicitly approve declared capabilities for an external plugin
/// ([`crate::plugins::ApproveExternalPluginRequest`] → [`crate::plugins::ExternalPluginRecord`]).
pub const EXTERNAL_PLUGIN_APPROVE: &str = "/api/plugins/external/{id}/approve";
/// `POST`: run a live loopback health & manifest probe for an installed external plugin
/// ([`crate::plugins::ProbeExternalPluginResponse`]).
pub const EXTERNAL_PLUGIN_PROBE: &str = "/api/plugins/external/{id}/probe";
/// `POST`: capability-checked scoped HTTP proxy to an enabled, approved external plugin
/// ([`crate::plugins::ExternalPluginProxyRequest`] → [`crate::plugins::ExternalPluginProxyResponse`]).
pub const EXTERNAL_PLUGIN_PROXY: &str = "/api/plugins/external/{id}/proxy";
/// `GET`: live 9-step First Steps onboarding state ([`crate::onboarding::OnboardingStateResponse`]).
pub const ONBOARDING: &str = "/api/onboarding";
/// `POST`: idempotently seed `# Main` with the initial onboarding greeting when empty
/// ([`crate::onboarding::OnboardingSeedResponse`]).
pub const ONBOARDING_SEED: &str = "/api/onboarding/seed";
/// `POST`: apply `ack`, `skip`, or `reset` to a First Step
/// ([`crate::onboarding::OnboardingStepActionRequest`] → [`crate::onboarding::OnboardingStateResponse`]).
pub const ONBOARDING_STEP: &str = "/api/onboarding/steps/{step_id}";
/// `POST`: open a First Step in `# Main` with a deterministic card or guided prompt
/// ([`crate::onboarding::OnboardingOpenStepResponse`]).
pub const ONBOARDING_STEP_OPEN: &str = "/api/onboarding/steps/{step_id}/open";
/// `POST`: dismiss the First Steps onboarding checklist
/// ([`crate::onboarding::OnboardingStateResponse`]).
pub const ONBOARDING_DISMISS: &str = "/api/onboarding/dismiss";
/// `GET`: curated open-core cloud providers, allow-listed regions/sizes, and host defaults
/// ([`crate::provisioning::ProvisionProvidersResponse`]). A signed-in device only.
pub const PROVISIONING_PROVIDERS: &str = "/api/provisioning/providers";
/// `POST`: render deterministic cloud-init YAML and/or generic Linux install command
/// ([`crate::provisioning::RenderProvisionRequest`] →
/// [`crate::provisioning::RenderProvisionResponse`]). A signed-in device only.
pub const PROVISIONING_RENDER: &str = "/api/provisioning/render";
/// `GET`: list provisioning runs ([`crate::provisioning::ProvisionRunsPage`]);
/// `POST`: start an asynchronous provisioning run
/// ([`crate::provisioning::CreateProvisionRunRequest`] →
/// [`crate::provisioning::ProvisionRunSnapshot`]). A signed-in device only.
pub const PROVISIONING_RUNS: &str = "/api/provisioning/runs";
/// `GET`: read one provisioning run ([`crate::provisioning::ProvisionRunSnapshot`]);
/// `DELETE`: remove a provisioning run record, optionally destroying a live server first
/// ([`crate::provisioning::DeleteProvisionRunResponse`]). A signed-in device only.
pub const PROVISIONING_RUN: &str = "/api/provisioning/runs/{id}";
/// `GET`: stream SSE progress events for a provisioning run
/// ([`crate::provisioning::ProvisionProgressEvent`]). A signed-in device only.
pub const PROVISIONING_RUN_EVENTS: &str = "/api/provisioning/runs/{id}/events";
/// `POST`: cancel an active provisioning run or destroy its provisioned cloud server
/// ([`crate::provisioning::DestroyProvisionRunRequest`] →
/// [`crate::provisioning::DestroyProvisionRunResponse`]). A signed-in device only.
pub const PROVISIONING_RUN_DESTROY: &str = "/api/provisioning/runs/{id}/destroy";
/// `GET`: list tracked zero-open-ports cloud VMs ([`crate::cloud_vm::CloudVmsPage`]);
/// `POST`: register a validated cloud VM profile ([`crate::cloud_vm::CreateCloudVmRequest`] →
/// [`crate::cloud_vm::CloudVmSnapshot`]). A signed-in device only.
pub const CLOUD_VMS: &str = "/api/cloud/vms";
/// `GET`: read one cloud VM snapshot ([`crate::cloud_vm::CloudVmSnapshot`]);
/// `DELETE`: shut down and remove a cloud VM ([`crate::cloud_vm::DeleteCloudVmResponse`]).
/// A signed-in device only.
pub const CLOUD_VM: &str = "/api/cloud/vms/{id}";
/// `POST`: wake a sleeping or hibernated cloud VM ([`crate::cloud_vm::CloudVmWakeRequest`] →
/// [`crate::cloud_vm::CloudVmActionResponse`]). A signed-in device only.
pub const CLOUD_VM_WAKE: &str = "/api/cloud/vms/{id}/wake";
/// `POST`: trigger display sleep or VM hibernation ([`crate::cloud_vm::CloudVmSleepRequest`] →
/// [`crate::cloud_vm::CloudVmActionResponse`]). A signed-in device only.
pub const CLOUD_VM_SLEEP: &str = "/api/cloud/vms/{id}/sleep";
/// `POST`: record activity or advance idle timers ([`crate::cloud_vm::CloudVmActivityRequest`] →
/// [`crate::cloud_vm::CloudVmActionResponse`]). A signed-in device only.
pub const CLOUD_VM_ACTIVITY: &str = "/api/cloud/vms/{id}/activity";
/// `GET`: list live-screen sessions ([`crate::live_screen::ScreenSessionsPage`]);
/// `POST`: open a live-screen session and mint a single-use viewer token
/// ([`crate::live_screen::CreateScreenSessionRequest`] →
/// [`crate::live_screen::CreateScreenSessionResponse`]). A signed-in device only.
pub const SCREEN_SESSIONS: &str = "/api/screen/sessions";
/// `GET`: read one live-screen session ([`crate::live_screen::ScreenSessionSnapshot`]);
/// `DELETE`: close the session ([`crate::live_screen::CloseScreenSessionResponse`]).
/// A signed-in device only.
pub const SCREEN_SESSION: &str = "/api/screen/sessions/{id}";
/// `POST`: redeem a single-use viewer token and exchange validated `Selkies` signaling messages
/// ([`crate::live_screen::ScreenSignalRequest`] →
/// [`crate::live_screen::ScreenSignalResponse`]). A signed-in device only.
pub const SCREEN_SESSION_SIGNAL: &str = "/api/screen/sessions/{id}/signal";
/// `POST`: instantly grant the human owner input control, preempting any agent controller
/// ([`crate::live_screen::ScreenControlActionRequest`] →
/// [`crate::live_screen::ScreenControlActionResponse`]). A signed-in device only.
pub const SCREEN_SESSION_TAKEOVER: &str = "/api/screen/sessions/{id}/takeover";
/// `POST`: release owner control and restore the previously preempted controller when eligible
/// ([`crate::live_screen::ScreenControlActionRequest`] →
/// [`crate::live_screen::ScreenControlActionResponse`]). A signed-in device only.
pub const SCREEN_SESSION_HANDBACK: &str = "/api/screen/sessions/{id}/handback";

/// `GET`: list unified Threads with Space/Channel/status/activity filters
/// ([`crate::canonical_threads::ThreadListQuery`] →
/// [`crate::canonical_threads::ThreadListResponse`]);
/// `POST`: open a new unified Thread anchored to a Channel/Space
/// ([`crate::canonical_threads::CreateThreadRequest`] →
/// [`crate::canonical_threads::ThreadDetail`]).
pub const THREADS: &str = "/api/threads";
/// `GET`: read one unified Thread detail ([`crate::canonical_threads::ThreadDetail`]);
/// `PATCH`: update title, status, pin, parked date, brief, or start/stop execution
/// ([`crate::canonical_threads::UpdateThreadRequest`] →
/// [`crate::canonical_threads::ThreadDetail`]).
pub const THREAD: &str = "/api/threads/{id}";
/// `POST`: send a message or steering instruction to a unified Thread
/// ([`crate::canonical_threads::SendThreadMessageRequest`] →
/// [`crate::canonical_threads::SendThreadMessageReply`]).
pub const THREAD_MESSAGES: &str = "/api/threads/{id}/messages";
/// `POST`: interrupt the running turn without dropping queued messages and deliver waiting
/// messages immediately
/// ([`crate::canonical_threads::SendNowThreadRequest`] →
/// [`crate::canonical_threads::SendNowThreadReply`]).
pub const THREAD_SEND_NOW: &str = "/api/threads/{id}/send-now";
/// `PATCH`: update a Thread's attached work facet
/// ([`crate::canonical_threads::UpdateThreadWorkRequest`] →
/// [`crate::canonical_threads::ThreadDetail`]).
pub const THREAD_WORK: &str = "/api/threads/{id}/work";

/// [`THREAD_SEND_NOW`] for thread `id`.
#[must_use]
pub fn thread_send_now(id: impl std::fmt::Display) -> String {
    format!("/api/threads/{id}/send-now")
}

/// [`AGENT`] for agent `id`.
#[must_use]
pub fn agent(id: &crate::ids::ConfiguredAgentId) -> String {
    format!("{AGENTS}/{id}")
}

/// `PATCH`: update an agent's supervision hierarchy, budget, visibility, and escalation policy.
pub const AGENT_SUPERVISION: &str = "/api/agents/{id}/supervision";

/// `POST`: perform a supervision action (`pause`, `resume`, `escalate`, `takeover`, `resolve`).
pub const AGENT_SUPERVISION_ACTION: &str = "/api/agents/{id}/supervision/action";

/// `GET`/`POST`: read or lazily open (and optionally message / spin out a Thread from) a
/// 1:1 `direct` DM room with agent `id`.
pub const AGENT_DM: &str = "/api/agents/{id}/dm";

/// `POST`: explicitly transfer accountable Thread ownership and bump its fence token.
pub const THREAD_ASSIGN: &str = "/api/threads/{id}/assign";

/// [`AGENT_SUPERVISION`] for agent `id`.
#[must_use]
pub fn agent_supervision(id: &crate::ids::ConfiguredAgentId) -> String {
    format!("{AGENTS}/{id}/supervision")
}

/// [`AGENT_SUPERVISION_ACTION`] for agent `id`.
#[must_use]
pub fn agent_supervision_action(id: &crate::ids::ConfiguredAgentId) -> String {
    format!("{AGENTS}/{id}/supervision/action")
}

/// One of an agent's lists: `/api/agents/{id}/{list}` (`channels`, `tools`, `accounts`,
/// `policies`).
#[must_use]
pub fn agent_list(id: &crate::ids::ConfiguredAgentId, list: crate::agents::AgentList) -> String {
    format!("{AGENTS}/{id}/{}", list.as_str())
}

/// [`APPROVER`] for approver `id`.
#[must_use]
pub fn approver(id: &crate::ids::ApproverId) -> String {
    format!("{APPROVERS}/{id}")
}

/// [`APPROVAL`] for request `id`.
#[must_use]
pub fn approval(id: crate::ids::ApprovalId) -> String {
    format!("{APPROVALS}/{id}")
}

/// [`APPROVAL_DECISION`] for request `id`.
#[must_use]
pub fn approval_decision(id: crate::ids::ApprovalId) -> String {
    format!("{APPROVALS}/{id}/decision")
}

/// [`APPROVAL_WITHDRAW`] for request `id`.
#[must_use]
pub fn approval_withdraw(id: crate::ids::ApprovalId) -> String {
    format!("{APPROVALS}/{id}/withdraw")
}

/// [`APPROVAL_USE`] for request `id`.
#[must_use]
pub fn approval_use(id: crate::ids::ApprovalId) -> String {
    format!("{APPROVALS}/{id}/use")
}

/// [`BUILTIN_PLUGIN`] for built-in extension `id`.
#[must_use]
pub fn builtin_plugin(id: &str) -> String {
    format!("{BUILTIN_PLUGINS}/{id}")
}

/// [`EXTERNAL_PLUGIN`] for plugin `id`.
#[must_use]
pub fn external_plugin(id: &str) -> String {
    format!("{EXTERNAL_PLUGINS}/{id}")
}

/// [`EXTERNAL_PLUGIN_APPROVE`] for plugin `id`.
#[must_use]
pub fn external_plugin_approve(id: &str) -> String {
    format!("{EXTERNAL_PLUGINS}/{id}/approve")
}

/// [`EXTERNAL_PLUGIN_PROBE`] for plugin `id`.
#[must_use]
pub fn external_plugin_probe(id: &str) -> String {
    format!("{EXTERNAL_PLUGINS}/{id}/probe")
}

/// [`EXTERNAL_PLUGIN_PROXY`] for plugin `id`.
#[must_use]
pub fn external_plugin_proxy(id: &str) -> String {
    format!("{EXTERNAL_PLUGINS}/{id}/proxy")
}

/// [`WORKSPACE_MIGRATION`] for migration job `id`.
#[must_use]
pub fn workspace_migration(id: &str) -> String {
    format!("{WORKSPACE_MIGRATIONS}/{id}")
}

/// [`WORKSPACE_MIGRATION_EVENTS`] for migration job `id`.
#[must_use]
pub fn workspace_migration_events(id: &str) -> String {
    format!("{WORKSPACE_MIGRATIONS}/{id}/events")
}

/// [`ONBOARDING_STEP`] for step `id`.
#[must_use]
pub fn onboarding_step(id: &str) -> String {
    format!("{ONBOARDING}/steps/{id}")
}

/// [`ONBOARDING_STEP_OPEN`] for step `id`.
#[must_use]
pub fn onboarding_step_open(id: &str) -> String {
    format!("{ONBOARDING}/steps/{id}/open")
}

/// `GET`: list compute fallback policies ([`crate::compute::ComputePoliciesPage`]); `POST`: create
/// one ([`crate::compute::ComputePolicyWrite`] → [`crate::compute::ComputePolicyView`]).
pub const COMPUTE_POLICIES: &str = "/api/compute/policies";
/// `PUT`: upsert compute fallback policy `{id}`; `DELETE`: remove it if unused.
pub const COMPUTE_POLICY: &str = "/api/compute/policies/{id}";
/// `POST`: dry-run compute target routing and swarm gating
/// ([`crate::compute::ComputePreviewRequest`] → [`crate::compute::ComputePreviewResponse`]).
pub const COMPUTE_PREVIEW: &str = "/api/compute/preview";
/// `GET`, `PUT`: a Space's explicit compute grants, default Chat policy, and `WorkerProfile` map
/// ([`crate::compute::SpaceComputeView`], [`crate::compute::SpaceComputeWrite`]).
pub const SPACE_COMPUTE: &str = "/api/spaces/{id}/compute";
/// `GET`, `PUT`: a Team Lead agent's persistent Brain compute binding
/// ([`crate::compute::AgentBrainView`], [`crate::compute::AgentBrainWrite`]).
pub const AGENT_BRAIN: &str = "/api/agents/{id}/brain";

/// `GET`: complete Agent Info payload; `PATCH`: update Agent Info settings
/// ([`crate::agents::AgentInfoResponse`], [`crate::agents::AgentInfoUpdateRequest`]).
pub const AGENT_INFO: &str = "/api/agents/{id}/info";

/// `POST`: add an agent to a group channel directly from Agent Info
/// ([`crate::agents::AddAgentToGroupRequest`] → [`crate::agents::AgentInfoResponse`]).
pub const AGENT_GROUPS: &str = "/api/agents/{id}/groups";

/// [`COMPUTE_POLICY`] for policy `id`.
#[must_use]
pub fn compute_policy(id: &str) -> String {
    format!("{COMPUTE_POLICIES}/{id}")
}

/// [`SPACE_COMPUTE`] for Space `id`.
#[must_use]
pub fn space_compute(id: i64) -> String {
    format!("/api/spaces/{id}/compute")
}

/// [`AGENT_BRAIN`] for agent `id`.
#[must_use]
pub fn agent_brain(id: &str) -> String {
    format!("{AGENTS}/{id}/brain")
}

/// [`PROVISIONING_RUN`] for run `id`.
#[must_use]
pub fn provisioning_run(id: &str) -> String {
    format!("{PROVISIONING_RUNS}/{id}")
}

/// [`PROVISIONING_RUN_EVENTS`] for run `id`.
#[must_use]
pub fn provisioning_run_events(id: &str) -> String {
    format!("{PROVISIONING_RUNS}/{id}/events")
}

/// [`PROVISIONING_RUN_DESTROY`] for run `id`.
#[must_use]
pub fn provisioning_run_destroy(id: &str) -> String {
    format!("{PROVISIONING_RUNS}/{id}/destroy")
}

/// [`CLOUD_VM`] for VM `id`.
#[must_use]
pub fn cloud_vm(id: &str) -> String {
    format!("{CLOUD_VMS}/{id}")
}

/// [`CLOUD_VM_WAKE`] for VM `id`.
#[must_use]
pub fn cloud_vm_wake(id: &str) -> String {
    format!("{CLOUD_VMS}/{id}/wake")
}

/// [`CLOUD_VM_SLEEP`] for VM `id`.
#[must_use]
pub fn cloud_vm_sleep(id: &str) -> String {
    format!("{CLOUD_VMS}/{id}/sleep")
}

/// [`CLOUD_VM_ACTIVITY`] for VM `id`.
#[must_use]
pub fn cloud_vm_activity(id: &str) -> String {
    format!("{CLOUD_VMS}/{id}/activity")
}

/// [`SCREEN_SESSION`] for session `id`.
#[must_use]
pub fn screen_session(id: &str) -> String {
    format!("{SCREEN_SESSIONS}/{id}")
}

/// [`SCREEN_SESSION_SIGNAL`] for session `id`.
#[must_use]
pub fn screen_session_signal(id: &str) -> String {
    format!("{SCREEN_SESSIONS}/{id}/signal")
}

/// [`SCREEN_SESSION_TAKEOVER`] for session `id`.
#[must_use]
pub fn screen_session_takeover(id: &str) -> String {
    format!("{SCREEN_SESSIONS}/{id}/takeover")
}

/// [`SCREEN_SESSION_HANDBACK`] for session `id`.
#[must_use]
pub fn screen_session_handback(id: &str) -> String {
    format!("{SCREEN_SESSIONS}/{id}/handback")
}

/// [`THREAD`] for thread reference `id`.
#[must_use]
pub fn thread(id: &str) -> String {
    format!("{THREADS}/{id}")
}

/// [`THREAD_MESSAGES`] for thread reference `id`.
#[must_use]
pub fn thread_messages(id: &str) -> String {
    format!("{THREADS}/{id}/messages")
}

/// `POST`: alias of [`THREAD_MESSAGES`] accepting optional idempotent `clientId`.
pub const THREAD_REPLY: &str = "/api/threads/{id}/reply";

/// [`THREAD_REPLY`] for thread reference `id`.
#[must_use]
pub fn thread_reply(id: &str) -> String {
    format!("{THREADS}/{id}/reply")
}

/// [`AGENT_DM`] for agent `id`.
#[must_use]
pub fn agent_dm(id: &crate::ids::ConfiguredAgentId) -> String {
    format!("{AGENTS}/{id}/dm")
}

/// [`AGENT_INFO`] for agent `id`.
#[must_use]
pub fn agent_info(id: &crate::ids::ConfiguredAgentId) -> String {
    format!("{AGENTS}/{id}/info")
}

/// [`AGENT_GROUPS`] for agent `id`.
#[must_use]
pub fn agent_groups(id: &crate::ids::ConfiguredAgentId) -> String {
    format!("{AGENTS}/{id}/groups")
}

/// [`THREAD_WORK`] for thread reference `id`.
#[must_use]
pub fn thread_work(id: &str) -> String {
    format!("{THREADS}/{id}/work")
}

/// [`THREAD_ASSIGN`] for thread reference `id`.
#[must_use]
pub fn thread_assign(id: &str) -> String {
    format!("{THREADS}/{id}/assign")
}

/// `POST`: fan out delegated child Threads under `{id}`.
pub const THREAD_DELEGATE: &str = "/api/threads/{id}/delegate";
/// `GET`: list delegation groups created under `{id}`.
pub const THREAD_DELEGATIONS: &str = "/api/threads/{id}/delegations";
/// `POST`: cancel delegated work under `{id}` (`single` or `cascade`).
pub const THREAD_CANCEL_DELEGATION: &str = "/api/threads/{id}/delegation/cancel";

/// `GET`: Space issues board projection (`spaceId`, `includeBacklog`, `doneWindowDays`).
pub const ISSUES_BOARD: &str = "/api/issues/board";
/// `POST`: transition a work item's canonical lifecycle stage.
pub const THREAD_WORK_STAGE: &str = "/api/threads/{id}/work/stage";
/// `POST`: record verified human-owner acceptance on a work item.
pub const THREAD_WORK_ACCEPT: &str = "/api/threads/{id}/work/accept";
/// `POST`: add a Definition-of-Done check to a work item.
pub const THREAD_WORK_CHECKS: &str = "/api/threads/{id}/work/checks";
/// `PATCH` / `DELETE`: update or remove a Definition-of-Done check on a work item.
pub const THREAD_WORK_CHECK: &str = "/api/threads/{id}/work/checks/{check_id}";
/// `POST`: insert or replace a role assignment on a work item.
pub const THREAD_WORK_ASSIGNMENTS: &str = "/api/threads/{id}/work/assignments";
/// `DELETE`: remove a non-lead role assignment on a work item.
pub const THREAD_WORK_ASSIGNMENT: &str = "/api/threads/{id}/work/assignments/{assignment_id}";
/// `POST`: add a directed relation edge between work items.
pub const THREAD_WORK_RELATIONS: &str = "/api/threads/{id}/work/relations";
/// `DELETE`: remove a directed relation edge touching a work item.
pub const THREAD_WORK_RELATION: &str = "/api/threads/{id}/work/relations/{relation_id}";
/// `POST`: revert an unshipped `Done` work item back to `InReview`.
pub const THREAD_WORK_REVERT_BEFORE_SHIP: &str = "/api/threads/{id}/work/revert-before-ship";
/// `POST`: bind a pull request as an unverified claim with pending checks.
pub const THREAD_WORK_LINK_PR: &str = "/api/threads/{id}/work/evidence/link-pr";

/// [`THREAD_WORK_STAGE`] for thread reference `id`.
#[must_use]
pub fn thread_work_stage(id: &str) -> String {
    format!("{THREADS}/{id}/work/stage")
}

/// [`THREAD_WORK_ACCEPT`] for thread reference `id`.
#[must_use]
pub fn thread_work_accept(id: &str) -> String {
    format!("{THREADS}/{id}/work/accept")
}

/// [`THREAD_WORK_CHECKS`] for thread reference `id`.
#[must_use]
pub fn thread_work_checks(id: &str) -> String {
    format!("{THREADS}/{id}/work/checks")
}

/// [`THREAD_WORK_CHECK`] for thread reference `id` and `check_id`.
#[must_use]
pub fn thread_work_check(id: &str, check_id: i64) -> String {
    format!("{THREADS}/{id}/work/checks/{check_id}")
}

/// [`THREAD_WORK_ASSIGNMENTS`] for thread reference `id`.
#[must_use]
pub fn thread_work_assignments(id: &str) -> String {
    format!("{THREADS}/{id}/work/assignments")
}

/// [`THREAD_WORK_ASSIGNMENT`] for thread reference `id` and `assignment_id`.
#[must_use]
pub fn thread_work_assignment(id: &str, assignment_id: i64) -> String {
    format!("{THREADS}/{id}/work/assignments/{assignment_id}")
}

/// [`THREAD_WORK_RELATIONS`] for thread reference `id`.
#[must_use]
pub fn thread_work_relations(id: &str) -> String {
    format!("{THREADS}/{id}/work/relations")
}

/// [`THREAD_WORK_RELATION`] for thread reference `id` and `relation_id`.
#[must_use]
pub fn thread_work_relation(id: &str, relation_id: i64) -> String {
    format!("{THREADS}/{id}/work/relations/{relation_id}")
}

/// [`THREAD_WORK_REVERT_BEFORE_SHIP`] for thread reference `id`.
#[must_use]
pub fn thread_work_revert_before_ship(id: &str) -> String {
    format!("{THREADS}/{id}/work/revert-before-ship")
}

/// `POST`: record a repository- and commit-scoped release build provenance entry.
pub const BUILDS_PROVENANCE: &str = "/api/builds/provenance";

/// [`THREAD_WORK_LINK_PR`] for thread reference `id`.
#[must_use]
pub fn thread_work_link_pr(id: &str) -> String {
    format!("{THREADS}/{id}/work/evidence/link-pr")
}

/// `GET` / `PUT`: resolved and configured target channel for **Report to Ops**.
pub const OPS_CONFIG: &str = "/api/plugins/ops/config";
/// `POST` / `GET`: submit or list structured incident reports.
pub const OPS_REPORTS: &str = "/api/plugins/ops/reports";
/// `PATCH`: transition an incident report's status (`open -> investigating -> resolved`).
pub const OPS_REPORT_STATUS: &str = "/api/plugins/ops/reports/{report_id}";
/// `GET`: preview auto-attached forensics for reporting `{message_id}` to Ops.
pub const OPS_REPORT_PREVIEW: &str = "/api/plugins/ops/preview/{message_id}";

/// [`OPS_REPORT_STATUS`] for report `id`.
#[must_use]
pub fn ops_report_status(id: i64) -> String {
    format!("/api/plugins/ops/reports/{id}")
}

/// [`OPS_REPORT_PREVIEW`] for message `id`.
#[must_use]
pub fn ops_report_preview(id: crate::ids::MessageId) -> String {
    format!("/api/plugins/ops/preview/{id}")
}

/// [`THREAD_DELEGATE`] for thread reference `id`.
#[must_use]
pub fn thread_delegate(id: &str) -> String {
    format!("{THREADS}/{id}/delegate")
}

/// [`THREAD_DELEGATIONS`] for thread reference `id`.
#[must_use]
pub fn thread_delegations(id: &str) -> String {
    format!("{THREADS}/{id}/delegations")
}

/// [`THREAD_CANCEL_DELEGATION`] for thread reference `id`.
#[must_use]
pub fn thread_cancel_delegation(id: &str) -> String {
    format!("{THREADS}/{id}/delegation/cancel")
}
