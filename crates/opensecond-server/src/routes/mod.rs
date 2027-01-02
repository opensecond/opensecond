//! The routes. Every one is a handler with `#[utoipa::path]`, collected by utoipa-axum's
//! router, so the `OpenAPI` document is made from the routes the server serves and cannot list
//! one it doesn't (plain `Router::route` is banned in `clippy.toml`).

use std::sync::LazyLock;

use axum::Router;
use axum::body::Body;
use axum::extract::{FromRequestParts as _, State};
use axum::http::{Method, Request};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};
use utoipa::openapi::OpenApi as Document;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityRequirement, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{SignedIn, Viewer};

mod agent_provider;
mod approvals;
mod approve;
mod auth;
mod backup;
mod builds;
mod builtin_ai;
mod canonical_threads;
mod compute;
mod connect;
pub(crate) mod connections;
mod document;
mod ember_name;
mod engine_setup;
mod events;
mod health;
mod history;
mod inbound;
mod intake_privacy;
mod jobs;
mod link;
pub(crate) mod live;
mod mcp;
mod message_actions;
mod nodes;
mod pair_sealed;
mod picker;
mod pins;
mod plugins;
mod plugins_external;
mod plugins_runtime;
mod pools;
mod providers;
mod pull_back;
mod push;
mod room_notifications;
mod room_target;
mod runner;
mod runner_pairing;
mod scopes;
mod secret_links;
mod settings;
mod settings_pages;
mod setup;
mod spaces;
mod state;
mod sync;
mod talk;
mod threads;
mod trace;
mod uploads;
mod waitlist;
mod workspace_transfer;

/// The name of the bearer security scheme the protected routes name.
const BEARER: &str = "bearer";

/// The document's fixed parts; the paths come from the routes.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "opensecond",
        description = "The HTTP/SSE API the OpenSecond apps talk to. See docs/api.md.",
        license(
            name = "PolyForm Noncommercial License 1.0.0",
            identifier = "PolyForm-Noncommercial-1.0.0",
        )
    ),
    modifiers(&BearerScheme),
    components(schemas(
        opensecond_api::live::LiveDeliveryMode,
        opensecond_api::live::SseCompressMode,
        opensecond_api::live::CompressedSseFrame,
        opensecond_api::live::LiveTypingState,
        opensecond_api::live::LiveTypingPlan,
        opensecond_api::live::ThinkingStepState,
        opensecond_api::live::ThinkingStep,
        opensecond_api::live::LiveTypingEvent,
        opensecond_api::chat::GroupEventKind,
        opensecond_api::chat::GroupEventBlock,
        opensecond_api::chat::MemoryAttribution,
        opensecond_api::chat::ActionPromptButton,
        opensecond_api::chat::ActionPromptBlock,
        opensecond_api::chat::SpawnedThreadBlock,
        opensecond_api::chat::BotHatchedBlock,
        opensecond_api::chat::ResolveActionPromptRequest,
        opensecond_api::chat::ResolveActionPromptResponse,
        opensecond_api::agents::HatchAgentRequest,
        opensecond_api::agents::HatchAgentResponse,
        opensecond_api::canonical_threads::MoveThreadDeviceRequest,
        opensecond_api::canonical_threads::MoveThreadDeviceResponse,
        opensecond_api::runner::actions::MovedSession,
        opensecond_api::task_thread::TrackSessionReply,
        opensecond_api::scopes::AgentMode,
        opensecond_api::agents::AgentAvailabilityStatus,
        opensecond_api::needs_you::UrgencyTier,
        opensecond_api::needs_you::NeedsYouDigestItem,
        opensecond_api::needs_you::NeedsYouDigestBlock,
        opensecond_api::execution::ThreadPhaseKind,
        opensecond_api::execution::ThreadPhaseProgress,
        opensecond_api::execution::ThreadPhase,
        opensecond_api::onboarding::OnboardingChangedEvent,
        opensecond_api::plugins::PluginLiveEvent,
        opensecond_api::plugins::UpdateBuiltinPluginRequest,
        opensecond_api::plugins::UpdateBuiltinPluginResponse,
        opensecond_api::room_context::RoomContextEvent,
        opensecond_api::rooms::RoomsEvent,
        opensecond_api::rooms::RoomsChangeKind,
        opensecond_api::task_live::TaskLiveEvent,
        opensecond_api::workspace::WorkspaceMigrationEvent,
        opensecond_api::provisioning::ProvisionProgressEvent,
        opensecond_api::sync::SyncQuery,
        opensecond_api::sync::SyncAgentSummary,
        opensecond_api::sync::SyncGroupMemberSummary,
        opensecond_api::sync::SyncGroupSummary,
        opensecond_api::sync::SyncEntityKind,
        opensecond_api::sync::SyncTombstone,
        opensecond_api::sync::SyncRoomMember,
        opensecond_api::sync::SyncEntityEntry,
        opensecond_api::sync::SyncMessage,
        opensecond_api::sync::SyncResponse,
        opensecond_api::sync::AgentUpdatedEvent,
        opensecond_api::sync::RoomUpdatedEvent,
        opensecond_api::sync::GroupInfoUpdatedEvent,
        opensecond_api::sync::ThreadUpdatedEvent,
        opensecond_api::sync::ApprovalUpdatedEvent,
        opensecond_api::sync::SpaceUpdatedEvent,
        opensecond_api::rooms::RoomPatchBody,
        opensecond_api::rooms::GroupBriefConflictBody,
        opensecond_api::issues::EnsureIssuesChannelRequest,
        opensecond_api::issues::EnsureIssuesChannelResponse,
        opensecond_api::issues::CheckDuplicateRequest,
        opensecond_api::issues::CheckDuplicateResponse,
        opensecond_api::issues::DuplicateIssueMatch,
        opensecond_api::issues::TrackIssueRequest,
        opensecond_api::issues::TrackIssueReply,
        opensecond_api::issues::DuplicateResolutionAction,
        opensecond_api::issues::ResolveDuplicateRequest,
        opensecond_api::issues::IssueCardBlock,
        opensecond_api::issues::IssueListItem,
        opensecond_api::issues::IssueListBlock,
        opensecond_api::issues::IssueDuplicateBlock,
        opensecond_api::work_items::WorkStatus,
        opensecond_api::work_items::WorkKind,
        opensecond_api::work_items::ClosureKind,
        opensecond_api::work_items::AssignmentRole,
        opensecond_api::work_items::CheckKind,
        opensecond_api::work_items::CheckStatus,
        opensecond_api::work_items::EvidenceKind,
        opensecond_api::work_items::EvidenceState,
        opensecond_api::work_items::EvidenceTrustLevel,
        opensecond_api::work_items::RelationKind,
        opensecond_api::work_items::WorkEventKind,
        opensecond_api::work_items::ActorKind,
        opensecond_api::work_items::MergeState,
        opensecond_api::work_items::WorkPrincipal,
        opensecond_api::work_items::WorkAssignment,
        opensecond_api::work_items::PrEvidenceMeta,
        opensecond_api::work_items::CiSuiteEvidenceMeta,
        opensecond_api::work_items::BuildEvidenceMeta,
        opensecond_api::work_items::WorkEvidenceView,
        opensecond_api::work_items::ProofCheckView,
        opensecond_api::work_items::ProofSummary,
        opensecond_api::work_items::WorkRelationRef,
        opensecond_api::work_items::WorkEventView,
        opensecond_api::work_items::WorkItemChildView,
        opensecond_api::work_items::WorkItemSummary,
        opensecond_api::work_items::WorkItemDetail,
        opensecond_api::work_items::IssuesBoardColumns,
        opensecond_api::work_items::IssuesBoardResponse,
        opensecond_api::work_items::IssuesBoardQuery,
        opensecond_api::work_items::TransitionWorkStageRequest,
        opensecond_api::work_items::TransitionWorkStageResponse,
        opensecond_api::work_items::AcceptWorkItemRequest,
        opensecond_api::work_items::AcceptWorkItemResponse,
        opensecond_api::work_items::AddWorkCheckRequest,
        opensecond_api::work_items::UpdateWorkCheckRequest,
        opensecond_api::work_items::WorkCheckResponse,
        opensecond_api::work_items::UpsertWorkAssignmentRequest,
        opensecond_api::work_items::WorkAssignmentResponse,
        opensecond_api::work_items::AddWorkRelationRequest,
        opensecond_api::work_items::WorkRelationResponse,
        opensecond_api::work_items::RevertBeforeShipRequest,
        opensecond_api::work_items::RevertBeforeShipResponse,
        opensecond_api::work_items::LinkPrEvidenceRequest,
        opensecond_api::work_items::LinkPrEvidenceResponse,
        opensecond_api::builds::ProvenancePlatform,
        opensecond_api::builds::RecordBuildProvenanceRequest,
        opensecond_api::builds::ReleaseBuildView,
        opensecond_api::builds::RecordBuildProvenanceResponse,
        opensecond_api::talk::ScheduledMessageRow,
        opensecond_api::talk::ScheduledMessagesResponse,
        opensecond_api::talk::PullBackMessageResponse,
        crate::plugins::runtime_loader::RuntimeUiSlotDecl,
        crate::plugins::runtime_loader::RuntimeExtensionManifest,
        crate::plugins::runtime_loader::RuntimeExtensionEntry,
        crate::plugins::runtime_loader::RuntimeExtensionsPage,
    )),
    tags(
        (name = "auth", description = "Pairing a device and renewing its session"),
        (name = "setup", description = "What the server has set up, for the apps' onboarding"),
        (name = "agent", description = "The model provider the agent runs on"),
        (name = "providers", description = "Provider instances on every device, their health, and the owner's changes to them"),
        (name = "compute", description = "Compute routing policies, Space grants, Agent Brains, and routing simulation"),
        (name = "pools", description = "Unified failover pools and failover history"),
        (name = "spaces", description = "The owner's Spaces: what each room, connection and device belongs to"),
        (name = "connections", description = "Every app, MCP server, AI account and device in one list, its policies, and the action ledger"),
        (name = "connect", description = "The machine's identity, and linking it to an account"),
        (name = "state", description = "What the app shows for a room"),
        (name = "rooms", description = "Per-room execution target and configuration"),
        (name = "live", description = "What the assistant is doing, as it does it"),
        (name = "talk", description = "Saying something, and marking a room read"),
        (name = "settings", description = "The app's small changes, answered with the state"),
        (name = "lab", description = "Developer mode's Lab: the gates' receipts, labels, scoreboard and offline replay"),
        (name = "theme", description = "The colour theme, the same on every device"),
        (name = "ember", description = "What the person calls their ember, the same on every device"),
        (name = "mcp", description = "The tools a room's agent session calls (MCP)"),
        (name = "files", description = "Files attached in the chat"),
        (name = "push", description = "Where the server pushes a phone's alerts"),
        (name = "secrets", description = "One-time pages for typing secrets in"),
        (name = "mac", description = "The owner's Mac, through its helper"),
        (name = "backup", description = "The server's backup"),
        (name = "workspace", description = "Sealed workspace export, atomic restore, primary handover, and migration progress"),
        (name = "provisioning", description = "Self-hosted server provisioning for DigitalOcean, Hetzner, and generic Linux"),
        (name = "cloud-vm", description = "Zero-open-ports managed cloud VM lifecycle and sleep/wake controls"),
        (name = "live-screen", description = "Live-screen sessions, single-use viewer tokens, Selkies signaling, and owner takeover"),
        (name = "threads", description = "The coding-thread app's threads"),
        (name = "tasks", description = "Tasks, what they produced, and what is scheduled"),
        (name = "goals", description = "The Goals Compass: ranked goals, what serves them, their momentum and drift nudges"),
        (name = "memory", description = "What the assistant remembers: facts, rules and quick notes"),
        (name = "runners", description = "The runners on the person's machines, their sessions and machines"),
        (name = "calls", description = "Recorded calls, their transcripts and live transcript"),
        (name = "voice", description = "Voice calls with the assistant, and dictation"),
        (name = "calendar", description = "The owner's calendar"),
        (name = "health", description = "The owner's health and screen time, sent in by their devices"),
        (name = "messaging", description = "The owner's messages from outside the app, and the assistant's own WhatsApp number"),
        (name = "browser", description = "The browser the assistant drives, and the owner's Chrome profiles"),
        (name = "family", description = "A family member's own rooms, through the household server"),
        (name = "agents", description = "Configured agents, their channels, tools, accounts and policies, approvers and trusted requesters"),
        (name = "approvals", description = "Approval requests: what an agent's outward step waits on, decided once by its approver"),
        (name = "plugins", description = "Microkernel plugins, health, routes, and declarative UI slots"),
        (name = "onboarding", description = "Onboarding First Steps checklist, guided chat turns, and setup cards"),
        (name = "ops", description = "Report to Ops incident capture, forensics preview, and target configuration"),
        (name = "proactive", description = "Proactive engine plugin: signal triage, focus, wake, routines, briefings, quiet-mode, and global kill switch"),
        (name = "memory-plugin", description = "Memory plugin: retrieval orchestration, profile synthesis, pinned cues, and learning observations"),
        (name = "health-plugin", description = "Personal Health plugin: daily health/screen-time summaries, walk-task policy, and sync audit log"),
        (name = "jisr-plugin", description = "Jisr connector bridge plugin: inbound-only external signal ingestion, webhooks, cursors, and manual sync"),
        (name = "meta", description = "This document, and the server's health")
    )
)]
struct ApiDoc;

/// Adds the `bearer` scheme: a device's access token, `Authorization: Bearer <token>`.
struct BearerScheme;

impl Modify for BearerScheme {
    fn modify(&self, document: &mut Document) {
        document
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                BEARER,
                SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
            );
    }
}

/// Spaces and connections (ADR 0045, 0046). Their own function, so [`api`]'s frame stays
/// small enough for a test thread's stack when the document is first built.
#[inline(never)]
fn connection_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(routes!(inbound::list, inbound::create))
        .routes(routes!(
            inbound::memory_config,
            inbound::update_memory_config
        ))
        .routes(routes!(inbound::revoke))
        .routes(routes!(inbound::protected_resource))
        .routes(routes!(inbound::protected_resource_mcp))
        .routes({
            let (schemas, paths, method) = routes!(inbound::mcp_external);
            (schemas, paths, method.fallback(mcp::post_only))
        })
}

/// Every route, with its document.
fn api() -> OpenApiRouter<AppState> {
    let router = connection_routes(OpenApiRouter::with_openapi(ApiDoc::openapi()));
    let router = core_chat_routes(router);
    let router = provider_and_compute_routes(router);
    let router = task_and_goal_routes(router);
    let router = runner_and_media_routes(router);
    agent_and_plugin_routes(router)
}

#[inline(never)]
fn core_chat_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(routes!(auth::pair_new))
        .routes(routes!(auth::pair))
        .routes(routes!(auth::refresh))
        .routes(routes!(pair_sealed::start))
        .routes(routes!(pair_sealed::finish))
        .routes(routes!(pair_sealed::account))
        .routes(routes!(connect::probe))
        .routes(routes!(link::link_statement))
        .routes(routes!(state::state))
        .routes(routes!(sync::sync))
        .routes(routes!(live::live))
        .routes(routes!(live::focus))
        .routes(routes!(talk::talk))
        .routes(routes!(talk::scheduled))
        .routes(routes!(talk::list_scheduled_messages))
        .routes(routes!(talk::cancel_scheduled_message))
        .routes(routes!(pull_back::pull_back_message))
        .routes(routes!(talk::seen))
        .routes(routes!(canonical_threads::branch))
        .routes(routes!(threads::activity))
        .routes(routes!(document::openapi_json))
        .routes(routes!(settings::settings))
        .routes(routes!(ember_name::name, ember_name::set_name))
        .routes(routes!(room_target::target, room_target::set_target))
        .routes(routes!(engine_setup::start))
        .routes(routes!(engine_setup::job))
        .routes(routes!(engine_setup::lite_token))
        .routes(routes!(builtin_ai::get, builtin_ai::put))
        .routes(routes!(builtin_ai::test))
        .routes(routes!(intake_privacy::get, intake_privacy::put))
        .routes(routes!(picker::page, picker::change))
        .routes(routes!(compute::reset_room_session))
        .routes(routes!(room_notifications::get, room_notifications::patch))
        .routes(routes!(scopes::create_channel))
        .routes(routes!(scopes::update_room, scopes::delete_room))
        .routes(routes!(scopes::get_info))
        .routes(routes!(scopes::add_members))
        .routes(routes!(scopes::update_member, scopes::remove_member))
        .routes(routes!(scopes::mention_candidates))
        .routes(routes!(scopes::get))
        .routes(routes!(scopes::set_agents))
        .routes(routes!(scopes::set_roster))
        .routes(routes!(scopes::invite_guest))
        .routes(routes!(scopes::star, scopes::unstar))
        .routes(routes!(scopes::invite))
        .routes(routes!(scopes::revoke))
        .routes(routes!(nodes::card, nodes::set_card))
        .routes(routes!(nodes::links, nodes::set_link))
        .routes(routes!(nodes::drop_link))
        .routes({
            let (schemas, paths, method) = routes!(mcp::mcp_room);
            (schemas, paths, method.fallback(mcp::post_only))
        })
        .routes({
            let (schemas, paths, method) = routes!(mcp::mcp_hut);
            (schemas, paths, method.fallback(mcp::post_only))
        })
        .routes({
            let (schemas, paths, method) = routes!(mcp::mcp_runner);
            (schemas, paths, method.fallback(mcp::post_only))
        })
        .routes(routes!(history::history))
        .routes(routes!(trace::trace))
        .routes(routes!(pins::pin, pins::unpin))
        .routes(routes!(uploads::upload))
        .routes(routes!(uploads::upload_chunk))
        .routes(routes!(uploads::upload_chunk_status))
        .routes(routes!(uploads::file))
        .routes(routes!(health::health))
        .routes(routes!(health::lag))
        .routes(routes!(auth::status))
        .routes(routes!(setup::setup))
}

#[inline(never)]
fn provider_and_compute_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(routes!(
            agent_provider::status,
            agent_provider::save,
            agent_provider::remove
        ))
        .routes(routes!(agent_provider::test))
        .routes(routes!(agent_provider::claude_status))
        .routes(routes!(providers::list, providers::create))
        .routes(routes!(providers::preferences, providers::save_preferences))
        .routes(routes!(
            providers::change,
            providers::write,
            providers::remove
        ))
        .routes(routes!(providers::acp_registry))
        .routes(routes!(providers::install_registry))
        .routes(routes!(providers::update_registry))
        .routes(routes!(providers::check_usage))
        .routes(routes!(pools::list, pools::create))
        .routes(routes!(pools::failover_history))
        .routes(routes!(pools::get, pools::update, pools::delete))
        .routes(routes!(compute::list_policies, compute::create_policy))
        .routes(routes!(compute::upsert_policy, compute::delete_policy))
        .routes(routes!(compute::preview))
        .routes(routes!(
            compute::get_space_compute,
            compute::set_space_compute
        ))
        .routes(routes!(compute::get_agent_brain, compute::set_agent_brain))
        .routes(routes!(waitlist::lists))
        .routes(routes!(waitlist::join))
        .routes(routes!(push::register))
        .routes(routes!(
            push::register_live_activity,
            push::remove_live_activity
        ))
        .routes(routes!(secret_links::page, secret_links::save))
        .routes(routes!(backup::backup))
}

#[inline(never)]
fn task_and_goal_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(routes!(canonical_threads::list, canonical_threads::create))
        .routes(routes!(
            canonical_threads::detail,
            canonical_threads::update
        ))
        .routes(routes!(canonical_threads::send_message))
        .routes(routes!(canonical_threads::send_now))
        .routes(routes!(canonical_threads::reply))
        .routes(routes!(canonical_threads::assign))
        .routes(routes!(canonical_threads::move_thread_device))
        .routes(routes!(message_actions::resolve_action_prompt))
        .routes(routes!(builds::provenance))
        .routes(routes!(events::events))
}

#[inline(never)]
fn runner_and_media_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(routes!(runner::events))
        .routes(routes!(runner::machine))
        .routes(routes!(runner::mcp))
        .routes(routes!(runner::connect))
        .routes(routes!(runner_pairing::new_code))
        .routes(routes!(runner_pairing::pair))
        .routes(routes!(runner_pairing::list))
        .routes(routes!(runner_pairing::forget))
        .routes(routes!(runner::machines))
        .routes(routes!(runner::sessions, runner::start))
        .routes(routes!(runner::folders))
        .routes(routes!(runner::branches))
        .routes(routes!(runner::transcript))
        .routes(routes!(runner::live))
        .routes(routes!(runner::send))
        .routes(routes!(runner::stop))
        .routes(routes!(runner::interrupt))
        .routes(routes!(runner::settings))
        .routes(routes!(runner::move_to_task))
        .routes(routes!(runner::track))
        .routes(routes!(runner::worker_transcript))
        .routes(routes!(runner::worker_live))
        .routes(routes!(runner::worker_send))
        .routes(routes!(runner::worker_stop))
        .routes(routes!(runner::worker_interrupt))
        .routes(routes!(jobs::jobs))
        .routes(routes!(jobs::stop))
        .routes(routes!(settings_pages::switches, settings_pages::switch))
        .routes(routes!(settings_pages::environments))
        .routes(routes!(settings_pages::check))
}

#[inline(never)]
fn agent_and_plugin_routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(routes!(approvals::approvers, approvals::create_approver))
        .routes(routes!(
            approvals::change_approver,
            approvals::delete_approver
        ))
        .routes(routes!(
            approvals::trusted_requesters,
            approvals::replace_trusted_requesters
        ))
        .routes(routes!(approvals::list))
        .routes(routes!(approvals::slack_action))
        .routes(routes!(approvals::get))
        .routes(routes!(approvals::decide))
        .routes(routes!(approvals::withdraw))
        .routes(routes!(approvals::use_approval))
        .routes(routes!(approvals::webhook_answer))
        .routes(routes!(approve::page_of, approve::decide))
        .routes(routes!(plugins::list))
        .routes(routes!(plugins::update_builtin))
        .routes(routes!(plugins_external::list))
        .routes(routes!(plugins_external::install))
        .routes(routes!(plugins_external::approve))
        .routes(routes!(plugins_external::update, plugins_external::remove))
        .routes(routes!(plugins_external::probe))
        .routes(routes!(plugins_external::proxy))
        .routes(routes!(plugins_runtime::list))
        .routes(routes!(plugins_runtime::reload))
        .routes(routes!(plugins_runtime::view))
}

/// The signed-in device behind a request that acts for the owner (runs something, spends
/// money, sends, changes data, or hands out a credential), in either auth mode: report mode's
/// pass without a session is for reading only. Without one, 401 `signIn`.
fn acting(device: Result<SignedIn, ApiError>) -> Result<SignedIn, ApiError> {
    device.map_err(|error| match error {
        ApiError::DeviceRequired => ApiError::SignInRequired,
        other => other,
    })
}

/// Whether a `POST` to `path` may take longer than the request timeout: a recording's audio
/// arriving, a recording being transcribed, a voice call's request waiting for its answer, or
/// the Mac's recorder sending its tracks before it answers.
pub(crate) fn takes_long(path: &str) -> bool {
    use opensecond_api::paths;
    [
        paths::CALLS_IN,
        paths::CALLS_RECORD,
        paths::TRANSCRIBE,
        paths::VOICE_ASK,
    ]
    .contains(&path)
}

fn is_hmac_signed_plugin_webhook(plugin_id: &str, method: &Method, path: &str) -> bool {
    plugin_id == opensecond_plugin_connectors::JISR_PLUGIN_ID
        && method == Method::POST
        && (path.starts_with("/webhooks/github/")
            || path.starts_with("/api/plugins/jisr/webhooks/github/"))
}

fn is_family_plugin_route(plugin_id: &str, path: &str) -> bool {
    plugin_id == opensecond_plugin_family::FAMILY_PLUGIN_ID
        && (path == "/family" || path.starts_with("/family/"))
}

fn agents_inbound_id<'a>(plugin_id: &str, path: &'a str) -> Option<&'a str> {
    if plugin_id != opensecond_plugin_agents::AGENTS_PLUGIN_ID {
        return None;
    }
    let rest = path.strip_prefix("/api/agents/")?;
    let id = rest
        .strip_suffix("/inbound")
        .or_else(|| rest.strip_suffix("/notes"))
        .or_else(|| rest.strip_suffix("/slack-actions"))?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

fn is_custom_auth_plugin_route(plugin_id: &str, path: &str) -> bool {
    match plugin_id {
        opensecond_plugin_hands::HANDS_PLUGIN_ID => matches!(
            path,
            "/api/chrome/ws"
                | "/chrome/pair"
                | "/chrome/pair/status"
                | "/chrome/opensecond-extension.zip"
                | "/chrome/emberhut-extension.zip"
        ),
        opensecond_plugin_messaging::MESSAGING_PLUGIN_ID => {
            matches!(path, "/api/whatsapp/in" | "/gmail/callback") || path.starts_with("/wa/")
        }
        _ => false,
    }
}

fn requires_acting_on_get(plugin_id: &str, path: &str) -> bool {
    match plugin_id {
        opensecond_plugin_hands::HANDS_PLUGIN_ID => {
            matches!(path, "/api/browser/session" | "/api/chrome/discovered")
        }
        opensecond_plugin_messaging::MESSAGING_PLUGIN_ID => path == "/api/whatsapp",
        opensecond_plugin_memory::MEMORY_PLUGIN_ID => path == opensecond_api::paths::MEMORY_EXPORT,
        opensecond_plugin_agents::AGENTS_PLUGIN_ID
        | opensecond_plugin_connections::CONNECTIONS_PLUGIN_ID
        | opensecond_plugin_provisioning::PROVISIONING_PLUGIN_ID
        | opensecond_plugin_screen::SCREEN_PLUGIN_ID
        | opensecond_plugin_ops::OPS_PLUGIN_ID => true,
        _ => false,
    }
}

fn allows_viewer_on_post(plugin_id: &str, method: &Method, path: &str) -> bool {
    (plugin_id == opensecond_plugin_hands::HANDS_PLUGIN_ID
        && method == Method::POST
        && path == "/api/mac/lock")
        || (plugin_id == "tasks"
            && method == Method::POST
            && matches!(path, "/api/tasks/query" | "/api/tasks/parse"))
}

async fn plugin_route_auth(
    State((app, plugin_id)): State<(AppState, String)>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if !app.plugins().is_plugin_enabled(&plugin_id) {
        return ApiError::NotFound.into_response();
    }
    let method = request.method();
    let path = request.uri().path();
    if plugin_id == opensecond_plugin_ops::OPS_PLUGIN_ID {
        let (mut parts, body) = request.into_parts();
        if let Err(resp) = crate::extract::reject_execution_token(&parts.headers, &parts.uri, &app)
        {
            return resp;
        }
        if let Err(err) = acting(SignedIn::from_request_parts(&mut parts, &app).await) {
            return err.into_response();
        }
        return next.run(Request::from_parts(parts, body)).await;
    }
    if let Some(agent_id) = agents_inbound_id(&plugin_id, path) {
        // Check the agent's inbound bearer token before the request body is read.
        let token = mcp::bearer(request.headers());
        if let Err(error) = app.agent_conversations().bridge_of(agent_id, token).await {
            let status = match &error {
                crate::services::agents::InboundError::Unproven => {
                    axum::http::StatusCode::UNAUTHORIZED
                }
                crate::services::agents::InboundError::NotItsChannel(_) => {
                    axum::http::StatusCode::FORBIDDEN
                }
                crate::services::agents::InboundError::NoAgent(_) => {
                    axum::http::StatusCode::NOT_FOUND
                }
                crate::services::agents::InboundError::Talk(_)
                | crate::services::agents::InboundError::Db(_) => {
                    tracing::error!(
                        %error,
                        "an agent's inbound message or bridge note was not taken"
                    );
                    return (
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        axum::Json(opensecond_api::error::ErrorBody::new("It was not taken.")),
                    )
                        .into_response();
                }
            };
            return (
                status,
                axum::Json(opensecond_api::error::ErrorBody::new(error.to_string())),
            )
                .into_response();
        }
        return next.run(request).await;
    }
    if is_hmac_signed_plugin_webhook(&plugin_id, method, path)
        || is_family_plugin_route(&plugin_id, path)
        || is_custom_auth_plugin_route(&plugin_id, path)
    {
        return next.run(request).await;
    }
    let require_acting = if matches!(*method, Method::GET | Method::HEAD) {
        requires_acting_on_get(&plugin_id, path)
    } else {
        !allows_viewer_on_post(&plugin_id, method, path)
    };
    let (mut parts, body) = request.into_parts();
    let auth_result = if require_acting {
        acting(SignedIn::from_request_parts(&mut parts, &app).await).map(|_| ())
    } else {
        Viewer::from_request_parts(&mut parts, &app)
            .await
            .map(|_| ())
    };
    if let Err(err) = auth_result {
        return err.into_response();
    }
    next.run(Request::from_parts(parts, body)).await
}

fn api_for(state: &AppState) -> OpenApiRouter<AppState> {
    let mut router = api();
    let mut connections_core_mounted = false;
    let mut workspace_mounted = false;
    for mounted in state.plugins().mounted_routes() {
        // Keep `/api/spaces*` and core `/api/connections/*` routes in their published OpenAPI
        // path position (immediately before the connections browse plugin) while mounting
        // unconditionally even if plugins are disabled.
        if !connections_core_mounted
            && mounted.plugin_id == opensecond_plugin_connections::CONNECTIONS_PLUGIN_ID
        {
            router = router.merge(spaces::router()).merge(connections::router());
            connections_core_mounted = true;
        }
        // Keep `/api/workspace/*` core routes in their published OpenAPI path position
        // (immediately before provisioning) while mounting unconditionally even if plugins
        // are disabled.
        if !workspace_mounted
            && mounted.plugin_id == opensecond_plugin_provisioning::PROVISIONING_PLUGIN_ID
        {
            router = router.merge(workspace_transfer::router());
            workspace_mounted = true;
        }
        let guarded = mounted
            .router
            .route_layer(axum::middleware::from_fn_with_state(
                (state.clone(), mounted.plugin_id),
                plugin_route_auth,
            ))
            .with_state::<AppState>(());
        router = if let Some(prefix) = mounted.nest_prefix {
            router.nest(&prefix, guarded)
        } else {
            router.merge(guarded)
        };
    }
    if !connections_core_mounted {
        router = router.merge(spaces::router()).merge(connections::router());
    }
    if !workspace_mounted {
        router = router.merge(workspace_transfer::router());
    }
    router
}

/// Every route for `state`, including mounted plugin sub-routers.
pub(crate) fn router_for(state: &AppState) -> Router<AppState> {
    let (router, _) = api_for(state).split_for_parts();
    router.fallback(not_found)
}

/// The `OpenAPI` document of every route the server serves (including built-in plugins).
#[must_use]
pub fn openapi() -> Document {
    let mut router = api();
    let mut connections_core_mounted = false;
    let mut workspace_mounted = false;
    for plugin in crate::plugins::builtin_plugins() {
        if !connections_core_mounted
            && plugin.manifest().id == opensecond_plugin_connections::CONNECTIONS_PLUGIN_ID
        {
            router = router.merge(spaces::router()).merge(connections::router());
            connections_core_mounted = true;
        }
        if !workspace_mounted
            && plugin.manifest().id == opensecond_plugin_provisioning::PROVISIONING_PLUGIN_ID
        {
            router = router.merge(workspace_transfer::router());
            workspace_mounted = true;
        }
        let sub = plugin.register_routes(opensecond_plugin_sdk::PluginRouter::new());
        if !sub.is_empty() {
            let sub_router = sub.into_inner().with_state::<AppState>(());
            let has_absolute_paths = !sub_router.get_openapi().paths.paths.is_empty()
                && sub_router.get_openapi().paths.paths.keys().all(|path| {
                    path.starts_with("/api/") || path == "/family" || path.starts_with("/family/")
                });
            if plugin.route_prefix().is_some() || has_absolute_paths {
                router = router.merge(sub_router);
            } else {
                let id = plugin.manifest().id.clone();
                router = router.nest(&format!("/api/plugins/{id}"), sub_router);
            }
        }
    }
    if !connections_core_mounted {
        router = router.merge(spaces::router()).merge(connections::router());
    }
    if !workspace_mounted {
        router = router.merge(workspace_transfer::router());
    }
    let mut doc = router.split_for_parts().1;
    apply_default_plugin_bearer_security(&mut doc);
    doc
}

/// The `OpenAPI` document including any mounted `/api/plugins/<id>/*` routes.
pub(crate) fn openapi_for(state: &AppState) -> Document {
    let mut doc = api_for(state).split_for_parts().1;
    apply_default_plugin_bearer_security(&mut doc);
    doc
}

/// Plugin routers inherit the server's bearer auth middleware unless explicitly marked public.
fn apply_default_plugin_bearer_security(doc: &mut Document) {
    let bearer = SecurityRequirement::new("bearer", Vec::<String>::new());
    for (path, item) in &mut doc.paths.paths {
        if !path.starts_with("/api/plugins/")
            || path == "/api/plugins/jisr/webhooks/github/{connection_id}"
        {
            continue;
        }
        for op in [
            item.get.as_mut(),
            item.put.as_mut(),
            item.post.as_mut(),
            item.delete.as_mut(),
            item.options.as_mut(),
            item.head.as_mut(),
            item.patch.as_mut(),
            item.trace.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            if op.security.is_none() {
                op.security = Some(vec![bearer.clone()]);
            }
        }
    }
}

/// The document as it is served and committed: pretty-printed JSON with a final newline.
static DOCUMENT_JSON: LazyLock<Result<String, String>> = LazyLock::new(|| {
    openapi()
        .to_pretty_json()
        .map(|mut json| {
            json.push('\n');
            json
        })
        .map_err(|error| error.to_string())
});

/// The `OpenAPI` document could not be written as JSON.
#[derive(Clone, Debug, thiserror::Error)]
#[error("the OpenAPI document cannot be written as JSON: {0}")]
pub struct DocumentError(String);

/// The document as it is served at `/api/openapi.json` and committed as
/// `crates/opensecond-server/openapi.json`. Made once; `serve` refuses to start without it.
///
/// # Errors
///
/// [`DocumentError`] when the document cannot be written as JSON.
pub fn openapi_json() -> Result<&'static str, DocumentError> {
    DOCUMENT_JSON
        .as_deref()
        .map_err(|error| DocumentError(error.clone()))
}

pub(crate) fn openapi_json_for(state: &AppState) -> Result<String, DocumentError> {
    openapi_for(state)
        .to_pretty_json()
        .map(|mut json| {
            json.push('\n');
            json
        })
        .map_err(|error| DocumentError(error.to_string()))
}

/// A database failure, answered as the server's fault (500).
pub(super) fn fault(error: opensecond_db::DbError) -> ApiError {
    ApiError::State(error.into())
}

/// Any path no route has.
async fn not_found() -> ApiError {
    ApiError::NotFound
}
