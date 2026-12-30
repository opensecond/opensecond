//! Core, auth, chat, thread/work, agent, execution, and runner accessors on [`super::AppState`].

use std::path::Path;
use std::sync::Arc;

use opensecond_core::Clock;
use opensecond_db::{MessageStore, MessageTraceStore, PinnedMessageStore};
use opensecond_identity::Scheme;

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
use crate::services::compute::{ComputeError, ComputeService};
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

impl AppState {
    /// Configured hosting settings for onboarding `hosting_choices`.
    #[must_use]
    pub fn hosting(&self) -> &crate::config::HostingConfig {
        &self.inner.core.hosting
    }

    /// Base public URL configured on this server.
    #[must_use]
    pub fn public_url(&self) -> &str {
        &self.inner.core.public_url
    }

    /// Whether this server is configured with a relay uplink domain.
    #[must_use]
    pub fn has_relay(&self) -> bool {
        self.inner.core.has_relay
    }

    /// Configured agent CLI account identifiers.
    #[must_use]
    pub fn agent_account_ids(&self) -> &[String] {
        &self.inner.agents.agent_account_ids
    }

    /// Re-evaluates onboarding readiness and broadcasts `onboarding_changed` when a step or
    /// stage transitioned. Safe no-op when the onboarding plugin is disabled or unbooted.
    pub async fn notify_onboarding_changed(&self) {
        let Some(notifier) = self
            .plugins()
            .service::<crate::plugins::OnboardingNotifierHandle>()
        else {
            return;
        };
        if let Err(error) = notifier.notify_readiness_changed().await {
            tracing::debug!(%error, "onboarding readiness notification skipped");
        }
    }

    /// Guided engine setup's jobs.
    #[must_use]
    pub fn engine_setup(&self) -> &crate::services::engine_setup::EngineSetupService {
        &self.inner.runners.engine_setup
    }

    /// The owner's intake privacy policy: local-only chats, sources and rooms, and overrides.
    #[must_use]
    pub fn intake_privacy(&self) -> &crate::services::intake_privacy::IntakePrivacyService {
        &self.inner.chat.intake_privacy
    }

    /// Delta sync envelope builder, `sync_changes` pruner, and SSE `v=5` live entity hub.
    #[must_use]
    pub fn sync(&self) -> &crate::services::sync::SyncService {
        &self.inner.chat.sync
    }

    /// How the built-in services run their model calls.
    #[must_use]
    pub fn builtin_ai(&self) -> &crate::services::builtin_ai::BuiltinAi {
        &self.inner.agents.builtin_ai
    }

    /// Ember Lite, with the sign-in the apps last forwarded (held in memory only).
    #[must_use]
    pub fn ember_lite(&self) -> &crate::services::ember_lite::EmberLite {
        &self.inner.agents.ember_lite
    }

    /// Sealed sessions through the relay: their registry, the device keys and tickets.
    #[must_use]
    pub fn sealed(&self) -> &crate::sealed::SealedState {
        &self.inner.auth.sealed
    }

    /// Microkernel plugin registry, hook bus, tool registry, and kernel event bus.
    #[must_use]
    pub fn plugins(&self) -> &PluginRegistry {
        &self.inner.plugins
    }

    /// Hot-reloadable drop-in runtime extensions loaded from disk.
    #[must_use]
    pub fn runtime_extensions(&self) -> &crate::plugins::RuntimeExtensionLoader {
        &self.inner.runtime_extensions
    }

    /// The machine's identity, when the server has one (always, when it serves).
    #[must_use]
    pub fn machine(&self) -> Option<&Machine> {
        self.inner.auth.machine.as_deref()
    }

    /// The routes a pairing link names, best first.
    #[must_use]
    pub fn pairing_routes(&self) -> &[String] {
        &self.inner.auth.pairing_routes
    }

    /// The scheme a direct listener's requests come in with, which a probe's host is
    /// normalized against: the public URL's when it is `https` (the listener sits behind a TLS
    /// proxy), and `http` otherwise.
    #[must_use]
    pub fn direct_scheme(&self) -> Scheme {
        self.inner.auth.direct_scheme
    }

    /// The setup checklist the apps' onboarding walks.
    #[must_use]
    pub fn setup(&self) -> &SetupService {
        &self.inner.auth.setup
    }

    /// The model provider the agent runs on, as the owner saves it from the apps.
    #[must_use]
    pub fn agent_provider(&self) -> &AgentProviderService {
        &self.inner.agents.agent_provider
    }

    /// Provider instances on every device, and changes to a runner's.
    #[must_use]
    pub fn providers(&self) -> &crate::services::providers::ProviderService {
        &self.inner.agents.providers
    }

    /// Unified failover pools and failover history.
    #[must_use]
    pub fn pools(&self) -> &PoolService {
        &self.inner.agents.pools
    }

    /// Authoritative compute routing, hysteresis health, Space grants, Agent Brains, and swarm gating.
    #[must_use]
    pub fn compute(&self) -> &ComputeService {
        &self.inner.agents.compute
    }

    /// Idempotently migrates legacy picker/pin settings into compute policies, Space grants, and
    /// Agent Brains.
    ///
    /// # Errors
    ///
    /// [`DbError`](opensecond_db::DbError) when reading or writing compute tables fails.
    pub async fn migrate_compute(&self) -> Result<(), opensecond_db::DbError> {
        match self.inner.agents.compute.migrate_legacy().await {
            Ok(()) => Ok(()),
            Err(ComputeError::Database(err)) => Err(err),
            Err(other) => {
                tracing::warn!(error = %other, "compute legacy migration reported non-fatal error");
                Ok(())
            }
        }
    }

    /// Seeds the `"server-claude"` failover pool from configured agent accounts and loads all
    /// stored pools into live cooldown tracking.
    ///
    /// # Errors
    ///
    /// [`DbError`](opensecond_db::DbError) when reading preferences or stored pools fails.
    pub async fn seed_pools(&self) -> Result<(), opensecond_db::DbError> {
        self.inner
            .agents
            .pools
            .seed_from_agent_accounts(&self.inner.agents.agent_account_ids)
            .await
    }

    /// Agents, approvers and trusted requesters, as the owner configures them.
    #[must_use]
    pub fn agents(&self) -> &AgentService {
        &self.inner.agents.agents
    }

    /// Configured agents' conversations in their channels: inbound messages, their answers
    /// and the threads they read.
    #[must_use]
    pub fn agent_conversations(&self) -> &AgentConversations {
        &self.inner.agents.agent_conversations
    }

    /// Approval requests: asked for, routed, decided, used and expired.
    #[must_use]
    pub fn approvals(&self) -> &ApprovalService {
        &self.inner.agents.approvals
    }

    /// The unified runner-backed task dispatcher.
    #[must_use]
    pub fn runner_dispatch(&self) -> &RunnerTaskDispatcher {
        &self.inner.execution.runner_dispatch
    }

    /// The unified SHA-256 execution token registry.
    #[must_use]
    pub fn execution_tokens(&self) -> &ExecutionTokenRegistry {
        &self.inner.execution.execution_tokens
    }

    /// The thin execution gate adapter enforcing kill-switch, mandatory fence, and revocation.
    #[must_use]
    pub fn execution_gate(&self) -> &ExecutionGateService {
        &self.inner.execution.execution_gate
    }

    /// The USD LLM execution and delegation budget ledger service.
    #[must_use]
    pub fn budget_ledger(&self) -> &crate::services::budget_ledger::BudgetLedgerService {
        &self.inner.execution.budget_ledger
    }

    /// The formal 8-state Thread delegation engine service.
    #[must_use]
    pub fn delegation(&self) -> &crate::services::delegation::DelegationService {
        &self.inner.threads.delegation
    }

    /// The kernel-scoped `PluginEvent` publisher (`plugin_id = "kernel"`).
    #[must_use]
    pub fn kernel_events(&self) -> &opensecond_plugin_sdk::KernelEventPublisher {
        &self.inner.core.kernel_events
    }

    /// The guard rails: the owner's OKs, outward steps, Go ahead cards, the ask guard and the
    /// cards' Send it.
    #[must_use]
    pub fn guard(&self) -> &Guard {
        &self.inner.agents.guard
    }

    /// The assistant's running awareness (its open loops and notes).
    #[must_use]
    pub fn context(&self) -> &ContextService {
        &self.inner.threads.context
    }

    /// Device sessions.
    #[must_use]
    pub fn auth(&self) -> &AuthService {
        &self.inner.auth.auth
    }

    /// Pairing codes.
    #[must_use]
    pub fn pairing(&self) -> &PairingService {
        &self.inner.auth.pairing
    }

    /// The app's state for a room.
    #[must_use]
    pub fn state(&self) -> &StateService {
        &self.inner.chat.state
    }

    /// Epoch and response-cache coordinator backing `GET /api/state`.
    #[must_use]
    pub fn state_versioner(&self) -> &crate::services::state_version::StateVersioner {
        self.inner.chat.state.versioner()
    }

    /// Saying something, and the assistant's turns.
    #[must_use]
    pub fn talk(&self) -> &TalkService {
        &self.inner.chat.talk
    }

    /// Coding threads and the ones the assistant follows.
    #[must_use]
    pub fn threads(&self) -> &ThreadService {
        &self.inner.threads.threads
    }

    /// What the assistant is doing in each room.
    #[must_use]
    pub fn live(&self) -> &LiveHub {
        &self.inner.chat.live
    }

    /// Which rooms are on screen.
    #[must_use]
    pub fn presence(&self) -> &Presence {
        &self.inner.chat.presence
    }

    /// The phones' push addresses, and pushing to them.
    #[must_use]
    pub fn push(&self) -> &PushService {
        &self.inner.chat.push
    }

    /// The live activities on the iPhones' lock screens.
    #[must_use]
    pub fn live_activities(&self) -> &LiveActivityService {
        &self.inner.chat.live_activities
    }

    /// One-time secret links.
    #[must_use]
    pub fn secret_links(&self) -> &SecretLinkService {
        &self.inner.auth.secret_links
    }

    /// Report mode's notes of requests without a session.
    #[must_use]
    pub fn report_log(&self) -> &ReportLog {
        &self.inner.auth.report_log
    }

    /// What the app shows and hides.
    #[must_use]
    pub fn display(&self) -> &DisplayService {
        &self.inner.chat.display
    }

    /// The waitlists kept on this server.
    #[must_use]
    pub fn waitlist(&self) -> &crate::services::waitlist::WaitlistService {
        &self.inner.agents.waitlist
    }

    /// What the owner calls their ember.
    #[must_use]
    pub fn ember_name(&self) -> &EmberNameService {
        &self.inner.agents.ember_name
    }

    /// The server's agent permission mode and effective CLI flags.
    #[must_use]
    pub fn agent_permissions(&self) -> &AgentPermissionsService {
        &self.inner.agents.agent_permissions
    }

    /// The ember's model: the default and each room's.
    #[must_use]
    pub fn ember_models(&self) -> &crate::services::ember_model::EmberModels {
        &self.inner.agents.ember_models
    }

    /// Execution targets for rooms (`Server` vs runner huts).
    #[must_use]
    pub fn room_targets(&self) -> &crate::services::room_target::RoomTargetService {
        &self.inner.chat.room_targets
    }

    /// Per-room notification preferences and live SSE change events.
    #[must_use]
    pub fn room_notifications(
        &self,
    ) -> &crate::services::room_notifications::RoomNotificationService {
        &self.inner.chat.room_notifications
    }

    /// Per-room conversation context window usage, visibility preference, and SSE updates.
    #[must_use]
    pub fn room_context(&self) -> &crate::services::room_context::RoomContextService {
        &self.inner.chat.room_context
    }

    /// Pages of a room's chat.
    #[must_use]
    pub fn history(&self) -> &HistoryService {
        &self.inner.chat.history
    }

    /// The rooms' messages.
    #[must_use]
    pub fn messages(&self) -> &MessageStore {
        &self.inner.chat.messages
    }

    /// The answers' tool traces.
    #[must_use]
    pub fn message_traces(&self) -> &MessageTraceStore {
        &self.inner.chat.message_traces
    }

    /// The rooms' pinned messages.
    #[must_use]
    pub fn pinned_messages(&self) -> &PinnedMessageStore {
        &self.inner.chat.pinned_messages
    }

    /// The chat's files.
    #[must_use]
    pub fn uploads(&self) -> &UploadService {
        &self.inner.chat.uploads
    }

    /// How late the runtime is, and the work that held it.
    #[must_use]
    pub fn lag(&self) -> &LoopMonitor {
        &self.inner.core.lag
    }

    /// What time it is.
    #[must_use]
    pub fn clock(&self) -> &dyn Clock {
        self.inner.core.clock.as_ref()
    }

    /// What happens to a request that needs a session and has none.
    #[must_use]
    pub fn auth_mode(&self) -> AuthMode {
        self.inner.auth.auth_mode
    }

    /// The server's backups.
    #[must_use]
    pub fn backups(&self) -> &BackupService {
        &self.inner.core.backups
    }

    /// Sealed workspace export, atomic restore, primary handover, and migration jobs.
    #[must_use]
    pub fn workspace_transfer(
        &self,
    ) -> Option<&crate::services::workspace_transfer::WorkspaceTransferService> {
        self.inner
            .plugins
            .service::<crate::services::workspace_transfer::WorkspaceTransferService>()
    }

    /// The newest builds of the app.
    #[must_use]
    pub fn builds(&self) -> &BuildService {
        &self.inner.core.builds
    }

    /// The activity log.
    #[must_use]
    pub fn activity(&self) -> &ActivityLog {
        &self.inner.core.activity
    }

    /// The person's plan: goals, the Focus list, open loops, the concern, background jobs.
    #[must_use]
    pub fn plan(&self) -> &PlanService {
        &self.inner.threads.plan
    }

    /// The tasks, their projects and areas.
    #[must_use]
    pub fn tasks(&self) -> &TaskService {
        &self.inner.threads.tasks
    }

    /// The Scheduled page.
    #[must_use]
    pub fn scheduled(&self) -> &ScheduledService {
        &self.inner.threads.scheduled
    }

    /// The key programs on this machine use to hand the assistant a job.
    #[must_use]
    pub fn program_key(&self) -> Option<&str> {
        self.inner.auth.program_key.as_deref()
    }

    /// The rooms as the assistant sees them: finding one, handing something to another.
    #[must_use]
    pub fn rooms(&self) -> &RoomsService {
        &self.inner.chat.rooms
    }

    /// The wake rule: the switch, check-ins, watches and events.
    #[must_use]
    pub fn wake(&self) -> &WakeService {
        &self.inner.threads.wake
    }

    /// The runners' sessions.
    #[must_use]
    pub fn runners(&self) -> &RunnerService {
        &self.inner.runners.runners
    }

    /// Pairing runners at run time, and the list of every runner the server knows.
    #[must_use]
    pub fn runner_pairing(&self) -> &RunnerPairingService {
        &self.inner.runners.runner_pairing
    }

    /// The runners' own connections to the server, for runners it can't call.
    #[must_use]
    pub fn runner_links(&self) -> &RunnerLinks {
        &self.inner.runners.runner_links
    }

    /// Runs room turns on pinned runner huts.
    #[must_use]
    pub fn runner_turns(&self) -> &Arc<crate::services::runner_turns::RunnerAssistant> {
        &self.inner.execution.runner_turns
    }

    /// The runner machines' samples and states.
    #[must_use]
    pub fn machines(&self) -> &MachineService {
        &self.inner.runners.machines
    }

    /// The assistant's accounts.
    #[must_use]
    pub fn accounts(&self) -> &AccountService {
        &self.inner.runners.accounts
    }

    /// Files to and from the runners' machines.
    #[must_use]
    pub fn transfer(&self) -> &TransferService {
        &self.inner.runners.transfer
    }

    /// The assistant's workers, as the sessions `w-<task>` show them.
    #[must_use]
    pub fn worker_sessions(&self) -> &dyn WorkerSessions {
        self.inner.execution.worker_sessions.as_ref()
    }

    /// Slack-style task threads, branching, session promotion, and steering.
    #[must_use]
    pub fn task_threads(&self) -> &TaskThreadService {
        &self.inner.threads.task_threads
    }

    /// Canonical unified Thread HTTP service (`/api/threads/*`).
    #[must_use]
    pub fn canonical_threads(&self) -> crate::services::canonical_threads::CanonicalThreadService {
        crate::services::canonical_threads::CanonicalThreadService::new(self.clone())
    }

    /// Backing transactional store for the canonical work-item lifecycle.
    #[must_use]
    pub fn work_items_store(&self) -> &opensecond_db::WorkItemStore {
        &self.inner.threads.work_items
    }

    /// Repository- and commit-scoped release build provenance store.
    #[must_use]
    pub fn release_builds_store(&self) -> &opensecond_db::ReleaseBuildStore {
        &self.inner.threads.release_builds
    }

    /// Canonical work-item lifecycle HTTP/MCP service (`/api/issues/board`, `/api/threads/{id}/work/*`).
    #[must_use]
    pub fn work_items(&self) -> crate::services::work_items::WorkItemService {
        crate::services::work_items::WorkItemService::new(self.clone())
    }

    /// Space `# issues` tracker service (constructed on demand over existing stores).
    #[must_use]
    pub fn issues(&self) -> crate::services::issues::IssuesService {
        crate::services::issues::IssuesService::new(crate::services::issues::IssuesParts {
            tasks_store: self.tasks().store().clone(),
            tasks: self.tasks().clone(),
            task_threads: self.task_threads().clone(),
            rooms_store: self.rooms().store().clone(),
            rooms: self.rooms().clone(),
            scopes: self.agent_turns().scopes().store().clone(),
            agents: self.agents().store().clone(),
            messages: self.messages().clone(),
            blocks: self.talk().blocks().clone(),
            room_notifications: self.room_notifications().store().clone(),
            talk: self.talk().clone(),
            versioner: self.state_versioner().clone(),
            clock: Arc::clone(&self.inner.core.clock),
        })
    }

    /// The tasks the assistant proposed in the chat: starting and setting them aside.
    #[must_use]
    pub fn proposals(&self) -> &crate::services::proposals::ProposalService {
        &self.inner.threads.proposals
    }

    /// Node cards, sideways links, permissioned node reads, context assembly, and roll-ups.
    #[must_use]
    pub fn nodes(&self) -> &NodeService {
        &self.inner.threads.nodes
    }

    /// Multi-agent turns between the Agents of a Scope, and the Scopes' rosters (ADR 0045).
    #[must_use]
    pub fn agent_turns(&self) -> &crate::services::agent_turns::AgentTurns {
        &self.inner.agents.agent_turns
    }

    /// What the Scope routes do: Channels, rosters, stars and external connections.
    #[must_use]
    pub fn scope_routes(&self) -> crate::services::scopes::ScopeRoutes {
        crate::services::scopes::ScopeRoutes::new(
            self.inner.agents.agent_turns.clone(),
            self.rooms().store().clone(),
            Arc::clone(&self.inner.core.clock),
        )
        .with_fencing(
            self.messages().clone(),
            self.execution_gate().clone(),
            self.talk().clone(),
        )
    }

    /// Group Info, cross-Space Guest joining, participation modes, event pills, and `@mention`
    /// candidates (constructed on demand without bloating `AppState::Inner`).
    #[must_use]
    pub fn group_info(&self) -> crate::services::group_info::GroupInfoService {
        crate::services::group_info::GroupInfoService::new(self.clone())
    }

    /// Agent Info read, partial update, and add-to-group service (constructed on demand without
    /// bloating `AppState::Inner`).
    #[must_use]
    pub fn agent_info(&self) -> crate::services::agent_info::AgentInfoService {
        crate::services::agent_info::AgentInfoService::new(self.clone())
    }

    /// The MCP servers and skills switches.
    #[must_use]
    pub fn switches(&self) -> &SwitchService {
        &self.inner.runners.switches
    }

    /// The Environments page.
    #[must_use]
    pub fn environments(&self) -> &EnvironmentService {
        &self.inner.runners.environments
    }

    /// The background jobs on the runners' machines.
    #[must_use]
    pub fn jobs(&self) -> &JobService {
        &self.inner.runners.jobs
    }

    /// The assistant's own background tasks.
    #[must_use]
    pub fn assistant_tasks(&self) -> &dyn AssistantTasks {
        self.inner.execution.assistant_tasks.as_ref()
    }

    /// Whether tasks carry plans (`--task-plans`): their fields, the plan tools and the
    /// briefs' words about them are there only then.
    #[must_use]
    pub fn task_plans(&self) -> bool {
        self.inner.threads.task_plans
    }

    /// The file of MCP servers the runners' sessions get too, when one is set.
    #[must_use]
    pub fn runner_mcp(&self) -> Option<&Path> {
        self.inner.runners.runner_mcp.as_deref()
    }

    /// The URL of the server's MCP endpoint at `path`, as this machine's agent sessions reach
    /// it.
    #[must_use]
    pub fn mcp_url(&self, path: &str) -> String {
        format!("{}{path}", self.inner.core.local_url)
    }
}
