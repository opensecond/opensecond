//! The 8 sub-kernel structs inside [`AppState`] and memory plugin host adapters.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};

use opensecond_core::Clock;
use opensecond_db::{MessageStore, MessageTraceStore, PinnedMessageStore};
use opensecond_identity::Scheme;
use tokio_util::sync::CancellationToken;

use super::AppState;
use crate::config::AuthMode;
use crate::identity::Machine;
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::plugins::PluginRegistry;
use crate::services::accounts::AccountService;
use crate::services::activity::ActivityLog;
use crate::services::agent_permissions::AgentPermissionsService;
use crate::services::agent_provider::AgentProviderService;
use crate::services::agents::{AgentConversations, AgentService};
use crate::services::approvals::ApprovalService;
use crate::services::auth::AuthService;
use crate::services::backup::BackupService;
use crate::services::compute::ComputeService;
use crate::services::context::ContextService;
use crate::services::display::DisplayService;
use crate::services::ember_name::EmberNameService;
use crate::services::environments::EnvironmentService;
use crate::services::execution_gate::ExecutionGateService;
use crate::services::guard::Guard;
use crate::services::health::LoopMonitor;
use crate::services::history::HistoryService;
use crate::services::jobs::JobService;
use crate::services::live::LiveHub;
use crate::services::machines::MachineService;
use crate::services::nodes::NodeService;
use crate::services::notes::NoteService;
use crate::services::pairing::PairingService;
use crate::services::plan::PlanService;
use crate::services::pools::PoolService;
use crate::services::presence::Presence;
use crate::services::push::PushService;
use crate::services::push::live_activity::LiveActivityService;
use crate::services::report::ReportLog;
use crate::services::rooms::RoomsService;
use crate::services::runner_dispatch::RunnerTaskDispatcher;
use crate::services::runner_links::RunnerLinks;
use crate::services::runner_pairing::RunnerPairingService;
use crate::services::runners::RunnerService;
use crate::services::scheduled::ScheduledService;
use crate::services::secret_links::SecretLinkService;
use crate::services::settings_build::BuildService;
use crate::services::setup::SetupService;
use crate::services::state::StateService;
use crate::services::switches::SwitchService;
use crate::services::talk::TalkService;
use crate::services::task_threads::TaskThreadService;
use crate::services::tasks::TaskService;
use crate::services::threads::ThreadService;
use crate::services::transfer::TransferService;
use crate::services::uploads::UploadService;
use crate::services::wake::WakeService;
use crate::services::workers_view::{AssistantTasks, WorkerSessions};

#[derive(Debug)]
pub(crate) struct KernelCore {
    pub(super) clock: Arc<dyn Clock>,
    pub(super) stopping: CancellationToken,
    pub(super) lag: LoopMonitor,
    pub(super) kernel_events: opensecond_plugin_sdk::KernelEventPublisher,
    pub(super) activity: ActivityLog,
    pub(super) backups: BackupService,
    pub(super) builds: BuildService,
    pub(super) hosting: crate::config::HostingConfig,
    pub(super) public_url: String,
    /// The base of the server's MCP URLs, as this machine's agent sessions reach it.
    pub(super) local_url: String,
    pub(super) has_relay: bool,
}

#[derive(Debug)]
pub(crate) struct AuthKernel {
    pub(super) auth: AuthService,
    pub(super) pairing: PairingService,
    pub(super) auth_mode: AuthMode,
    pub(super) report_log: ReportLog,
    pub(super) secret_links: SecretLinkService,
    pub(super) machine: Option<Arc<Machine>>,
    pub(super) pairing_routes: Vec<String>,
    pub(super) direct_scheme: Scheme,
    pub(super) sealed: crate::sealed::SealedState,
    pub(super) setup: SetupService,
    pub(super) program_key: Option<String>,
}

#[derive(Debug)]
pub(crate) struct ChatKernel {
    pub(super) state: StateService,
    pub(super) talk: TalkService,
    pub(super) rooms: RoomsService,
    pub(super) history: HistoryService,
    pub(super) messages: MessageStore,
    pub(super) message_traces: MessageTraceStore,
    pub(super) pinned_messages: PinnedMessageStore,
    pub(super) uploads: UploadService,
    pub(super) live: LiveHub,
    pub(super) presence: Presence,
    pub(super) push: PushService,
    pub(super) live_activities: LiveActivityService,
    pub(super) room_notifications: crate::services::room_notifications::RoomNotificationService,
    pub(super) room_context: crate::services::room_context::RoomContextService,
    pub(super) room_targets: crate::services::room_target::RoomTargetService,
    pub(super) display: DisplayService,
    pub(super) intake_privacy: crate::services::intake_privacy::IntakePrivacyService,
}

#[derive(Debug)]
pub(crate) struct ThreadWorkKernel {
    pub(super) tasks: TaskService,
    pub(super) task_threads: TaskThreadService,
    pub(super) proposals: crate::services::proposals::ProposalService,
    pub(super) nodes: NodeService,
    pub(super) threads: ThreadService,
    pub(super) plan: PlanService,
    pub(super) scheduled: ScheduledService,
    pub(super) delegation: crate::services::delegation::DelegationService,
    pub(super) wake: WakeService,
    pub(super) context: ContextService,
    /// Tasks carry plans.
    pub(super) task_plans: bool,
}

#[derive(Debug)]
pub(crate) struct AgentKernel {
    pub(super) agents: AgentService,
    /// Multi-agent turns between the Agents of a Scope (ADR 0045).
    pub(super) agent_turns: crate::services::agent_turns::AgentTurns,
    pub(super) agent_conversations: AgentConversations,
    pub(super) agent_permissions: AgentPermissionsService,
    pub(super) agent_account_ids: Vec<String>,
    pub(super) agent_provider: AgentProviderService,
    pub(super) providers: crate::services::providers::ProviderService,
    pub(super) pools: PoolService,
    pub(super) compute: ComputeService,
    pub(super) ember_name: EmberNameService,
    pub(super) ember_models: crate::services::ember_model::EmberModels,
    pub(super) ember_lite: crate::services::ember_lite::EmberLite,
    pub(super) builtin_ai: crate::services::builtin_ai::BuiltinAi,
    pub(super) guard: Guard,
    pub(super) approvals: ApprovalService,
    pub(super) waitlist: crate::services::waitlist::WaitlistService,
}

#[derive(Debug)]
pub(crate) struct ExecutionKernel {
    pub(super) execution_tokens: ExecutionTokenRegistry,
    pub(super) execution_gate: ExecutionGateService,
    pub(super) budget_ledger: crate::services::budget_ledger::BudgetLedgerService,
    pub(super) runner_dispatch: RunnerTaskDispatcher,
    pub(super) worker_sessions: Arc<dyn WorkerSessions>,
    pub(super) assistant_tasks: Arc<dyn AssistantTasks>,
    pub(super) runner_turns: Arc<crate::services::runner_turns::RunnerAssistant>,
}

#[derive(Debug)]
pub(crate) struct RunnerKernel {
    pub(super) runners: RunnerService,
    pub(super) engine_setup: crate::services::engine_setup::EngineSetupService,
    pub(super) runner_pairing: RunnerPairingService,
    pub(super) runner_links: RunnerLinks,
    pub(super) runner_mcp: Option<PathBuf>,
    pub(super) machines: MachineService,
    pub(super) accounts: AccountService,
    pub(super) transfer: TransferService,
    pub(super) jobs: JobService,
    pub(super) switches: SwitchService,
    pub(super) environments: EnvironmentService,
}

#[derive(Debug)]
pub(crate) struct Inner {
    pub(super) core: KernelCore,
    pub(super) auth: AuthKernel,
    pub(super) chat: ChatKernel,
    pub(super) threads: ThreadWorkKernel,
    pub(super) agents: AgentKernel,
    pub(super) execution: ExecutionKernel,
    pub(super) runners: RunnerKernel,
    pub(super) plugins: PluginRegistry,
}

#[derive(Clone, Debug)]
pub(super) struct KernelMemoryExportNotes(pub(super) NoteService);

impl opensecond_plugin_memory::MemoryExportNotesReader for KernelMemoryExportNotes {
    fn list_notes_json(
        &self,
    ) -> futures_util::future::BoxFuture<
        '_,
        Result<Vec<serde_json::Value>, opensecond_plugin_memory::MemoryStorageError>,
    > {
        Box::pin(async move {
            let notes = self
                .0
                .list(None, None)
                .await
                .map_err(|err| opensecond_plugin_memory::MemoryStorageError(err.to_string()))?;
            notes
                .into_iter()
                .map(|note| {
                    serde_json::to_value(crate::services::notes::note_to_api(note)).map_err(|err| {
                        opensecond_plugin_memory::MemoryStorageError(err.to_string())
                    })
                })
                .collect()
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct KernelMemoryToolHost {
    inner: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelMemoryToolHost {
    pub(super) fn bind(&self, inner: Weak<Inner>) {
        drop(self.inner.set(inner));
    }

    fn app(&self) -> Option<AppState> {
        self.inner
            .get()
            .and_then(Weak::upgrade)
            .map(AppState::from_inner)
    }
}

impl opensecond_plugin_memory::MemoryToolHost for KernelMemoryToolHost {
    fn room_space(
        &self,
        room: opensecond_core::RoomId,
    ) -> futures_util::future::BoxFuture<'_, opensecond_core::SpaceId> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return opensecond_core::SpaceId::PERSONAL;
            };
            let Some(connections) = app.connections() else {
                return opensecond_core::SpaceId::PERSONAL;
            };
            connections
                .scope_meta(room)
                .await
                .ok()
                .flatten()
                .map_or(opensecond_core::SpaceId::PERSONAL, |meta| meta.space)
        })
    }

    fn turn_start(
        &self,
        room: opensecond_core::RoomId,
    ) -> Option<opensecond_plugin_memory::MemoryTurnStart> {
        let start = self.app()?.talk().started(room)?;
        Some(opensecond_plugin_memory::MemoryTurnStart {
            by_owner: start.by_owner,
            message: start.message,
        })
    }

    fn guest_constraint(
        &self,
        room: opensecond_core::RoomId,
        agent: Option<&opensecond_core::agents::AgentId>,
    ) -> futures_util::future::BoxFuture<'_, Option<opensecond_plugin_memory::GuestRecallConstraint>>
    {
        let agent = agent.cloned();
        Box::pin(async move {
            let actor = agent?;
            let Some(app) = self.app() else {
                return Some(opensecond_plugin_memory::GuestRecallConstraint {
                    assigned_room: room,
                    agent_id: actor,
                    share_past_messages: false,
                    history_cutoff_message_id: None,
                });
            };
            let scopes = app.agent_turns().scopes();
            if !scopes.agent_is_guest_in(room, &actor).await.unwrap_or(true) {
                return None;
            }
            let (share_past_messages, history_cutoff_message_id) = scopes
                .member_history_policy(room, &actor)
                .await
                .ok()
                .flatten()
                .unwrap_or((false, None));
            Some(opensecond_plugin_memory::GuestRecallConstraint {
                assigned_room: room,
                agent_id: actor,
                share_past_messages,
                history_cutoff_message_id,
            })
        })
    }
}
