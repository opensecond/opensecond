//! Runner wiring, state/backup construction, messaging/compute setup, and `Inner` assembly.

use std::sync::Arc;

use opensecond_api::paths;
use opensecond_db::Database;

use super::build::{Foundation, TalkAndMemory, UiServices};
use super::deps::Dependencies;
use super::kernels::{
    AgentKernel, AuthKernel, ChatKernel, ExecutionKernel, Inner, KernelCore, RunnerKernel,
    ThreadWorkKernel,
};
use super::plugins::{RunnerArea, RunnerInputs, runner_area, wire_state_versioner};
use crate::config::AuthMode;
use crate::services::accounts::AccountService;
use crate::services::agent_provider::{AgentLogin, AgentProviderService, ProviderParts};
use crate::services::awareness::AwarenessService;
use crate::services::backup::BackupService;
use crate::services::compute::{ComputeParts, ComputeService};
use crate::services::environments::EnvironmentService;
use crate::services::guard::desk::GuardHeard;
use crate::services::health::LoopMonitor;
use crate::services::jobs::JobService;
use crate::services::machines::MachineService;
use crate::services::messaging::hooks::{ServerTasks, WhatsAppAnswers};
use crate::services::pools::{LivePools, PoolParts, PoolService};
use crate::services::report::ReportLog;
use crate::services::runner_dispatch::RunnerTaskDispatcher;
use crate::services::runner_links::RunnerLinks;
use crate::services::runner_pairing::RunnerPairingService;
use crate::services::runners::RunnerService;
use crate::services::setup::{SetupParts, SetupService};
use crate::services::state::{Sections, StateService};
use crate::services::switches::SwitchService;
use crate::services::task_threads::{TaskThreadParts, TaskThreadService};
use crate::services::transfer::TransferService;
use crate::services::workers_view::WorkerSessions;
use opensecond_plugin_hands::mac::MacService;

pub(super) struct WiredRunners {
    pub(super) transfer: TransferService,
    pub(super) runner_service: RunnerService,
    pub(super) runner_pairing: RunnerPairingService,
    pub(super) runner_links: RunnerLinks,
    pub(super) machines: MachineService,
    pub(super) jobs: JobService,
    pub(super) accounts: AccountService,
    pub(super) switches: SwitchService,
    pub(super) environments: EnvironmentService,
    pub(super) room_targets: crate::services::room_target::RoomTargetService,
    pub(super) runner_turns: Arc<crate::services::runner_turns::RunnerAssistant>,
    pub(super) agent_turns: crate::services::agent_turns::AgentTurns,
    pub(super) runner_dispatch: RunnerTaskDispatcher,
    pub(super) task_threads: TaskThreadService,
    pub(super) proposals: crate::services::proposals::ProposalService,
    pub(super) worker_sessions: Arc<dyn WorkerSessions>,
    pub(super) cloud_vm: crate::services::cloud_vm::CloudVmService,
    pub(super) live_screen: crate::services::live_screen::LiveScreenService,
}

pub(super) struct StateAndBackups {
    pub(super) state: StateService,
    pub(super) backups: BackupService,
    pub(super) workspace_transfer: crate::services::workspace_transfer::WorkspaceTransferService,
    pub(super) workspace_transfer_hooks:
        Arc<crate::services::workspace_transfer::KernelWorkspaceHooks>,
    pub(super) provisioning: crate::services::provisioning::ProvisioningService,
}

pub(super) struct MessagingAndCompute {
    pub(super) connections: crate::services::connections::ConnectionService,
    pub(super) connections_host: Arc<crate::services::connections::KernelConnectionHost>,
    pub(super) agent_account_ids: Vec<String>,
    pub(super) providers: crate::services::providers::ProviderService,
    pub(super) pools: PoolService,
    pub(super) compute: ComputeService,
    pub(super) agent_provider: AgentProviderService,
    pub(super) mac_service: MacService,
    pub(super) setup: SetupService,
    pub(super) messaging: crate::services::messaging::Messaging,
}

pub(super) struct AssembleInputs {
    pub(super) foundation: Foundation,
    pub(super) ui: UiServices,
    pub(super) talk_mem: TalkAndMemory,
    pub(super) runners: WiredRunners,
    pub(super) state_backups: StateAndBackups,
    pub(super) msg_compute: MessagingAndCompute,
    pub(super) report_log: ReportLog,
    pub(super) deps: Dependencies,
}

struct TargetAndTalkWire {
    room_targets: crate::services::room_target::RoomTargetService,
    runner_turns: Arc<crate::services::runner_turns::RunnerAssistant>,
    agent_turns: crate::services::agent_turns::AgentTurns,
}

fn wire_targets_and_talk(
    db: &Database,
    f: &Foundation,
    ui: &UiServices,
    tm: &TalkAndMemory,
    area: &RunnerArea,
    deps: &mut Dependencies,
) -> TargetAndTalkWire {
    let clock = &deps.clock;
    let room_targets = crate::services::room_target::RoomTargetService::new(
        crate::services::room_target::RoomTargetParts {
            settings: db.settings(),
            rooms: db.rooms(),
            messages: db.messages(),
            agents: db.agents(),
            family: db.family(),
            spaces: db.spaces(),
            runners: area.runner_service.clone(),
            links: area.runner_links.clone(),
            machines: area.machines.clone(),
            models: ui.ember_models.clone(),
            execution_tokens: f.core.execution_tokens.clone(),
            clock: Arc::clone(clock),
        },
    );
    room_targets.use_talk(tm.talk.clone());
    area.accounts.use_assistant(tm.talk.assistant_weak());
    area.runner_pairing
        .use_execution_tokens(f.core.execution_tokens.clone());
    let runner_turns = Arc::new(crate::services::runner_turns::RunnerAssistant::new(
        crate::services::runner_turns::RunnerParts {
            api: Arc::clone(area.runner_service.shared_api()),
            targets: room_targets.clone(),
            models: ui.ember_models.clone(),
            execution_tokens: f.core.execution_tokens.clone(),
            transfer: area.transfer.clone(),
            settings: db.settings(),
            messages: db.messages(),
            traces: db.message_traces(),
            live: f.live.clone(),
            private: f.core.private.clone(),
            clock: Arc::clone(clock),
            mcp_url: format!(
                "{}{}",
                f.core.runner_own.trim_end_matches('/'),
                paths::MCP_HUT
            ),
        },
    ));
    runner_turns.use_assistant(ui.assistant_weak.clone());
    runner_turns.use_nodes(ui.node_service.clone());
    runner_turns.use_room_context(ui.room_context.clone());
    runner_turns.use_uploads(f.uploads.clone());
    tm.talk
        .assistant()
        .use_runner_turns(Arc::clone(&runner_turns), room_targets.clone());
    tm.talk.assistant().use_nodes(ui.node_service.clone());
    tm.talk
        .assistant()
        .use_room_context(ui.room_context.clone());
    tm.talk.use_turn_usage(ui.room_context.clone());
    tm.talk.use_targets(room_targets.clone());
    tm.talk
        .use_heard(Arc::new(GuardHeard(f.core.guard.clone())));
    tm.talk.use_transfer(area.transfer.clone());
    tm.talk.use_hooks(f.plugins.hooks().clone());
    tm.talk.use_decorators(f.plugins.state_registry().clone());
    tm.talk.use_browser(ui.browser.clone());
    let agent_turns = crate::services::agent_turns::AgentTurns::new(db, Arc::clone(clock));
    if let Some(feed) = f.core.builtin_ai.local_feed() {
        agent_turns.use_perceive(feed);
    }
    tm.talk.use_agent_turns(agent_turns.clone());
    tm.rooms.use_agent_turns(agent_turns.clone());
    tm.rooms.use_targets(room_targets.clone());
    tm.wake.use_targets(room_targets.clone());
    tm.wake.use_hooks(f.plugins.hooks().clone());
    f.delegation.use_tasks(f.core.tasks.clone());
    f.delegation.use_wake(tm.wake.clone());
    f.core
        .guard
        .use_memory(ui.learning.clone(), tm.facts.clone());
    f.core
        .guard
        .use_agents(f.approvals.clone(), db.agents(), f.core.agent_roots.clone());
    deps.messaging.oks = Arc::new(crate::services::guard::send_tap::GuardOks::new(
        f.core.guard.clone(),
        Arc::clone(&deps.messaging.oks),
    ));
    f.core
        .tasks
        .hand_answers_to(Arc::new(crate::services::guard::send_tap::GuardAnswers(
            f.core.guard.clone(),
        )));
    TargetAndTalkWire {
        room_targets,
        runner_turns,
        agent_turns,
    }
}

pub(super) fn build_runners_and_wires(
    db: &Database,
    f: &mut Foundation,
    ui: &UiServices,
    tm: &mut TalkAndMemory,
    deps: &mut Dependencies,
) -> WiredRunners {
    let area = runner_area(RunnerInputs {
        db,
        activity: &f.core.activity,
        clock: &deps.clock,
        random: &deps.random,
        threads: &ui.threads,
        uploads: f.uploads.dir().to_path_buf(),
        home: deps.home.clone(),
        private: f.core.private.clone(),
        runners: Arc::clone(&deps.runners),
        assistant_tasks: &deps.assistant_tasks,
        tasks: &f.core.tasks,
        advertised: std::mem::take(&mut deps.runner_routes),
        own: f.core.runner_own.clone(),
    });
    let wired = wire_targets_and_talk(db, f, ui, tm, &area, deps);
    let clock = &deps.clock;
    let runner_dispatch = RunnerTaskDispatcher::new(
        db.clone(),
        area.runner_service.clone(),
        wired.room_targets.clone(),
        Arc::clone(clock),
        deps.max_working,
    );
    runner_dispatch.use_tasks(f.core.tasks.clone());
    runner_dispatch.use_live(f.live.clone());
    f.core.late_dispatch.set(runner_dispatch.clone());
    area.runner_service
        .use_execution_tokens(f.core.execution_tokens.clone());
    area.runner_service
        .use_mcp_base_url(f.core.runner_own.clone());
    area.runner_service
        .use_threads(crate::services::runners::RunnerThreads {
            db: db.clone(),
            rooms: db.rooms(),
            messages: db.messages(),
            blocks: db.message_blocks(),
            traces: db.message_traces(),
            settings: db.settings(),
            live: f.live.clone(),
            private: f.core.private.clone(),
            scopes: db.scopes(),
        });
    let task_threads = TaskThreadService::new(TaskThreadParts {
        db: db.clone(),
        clock: Arc::clone(clock),
        tasks: f.core.tasks.clone(),
        runners: area.runner_service.clone(),
        ember_models: ui.ember_models.clone(),
        room_targets: wired.room_targets.clone(),
        live: f.live.clone(),
        family: db.family(),
    });
    f.history.use_task_threads(task_threads.clone());
    let proposals =
        crate::services::proposals::ProposalService::new(db.message_proposals(), db.messages());
    let worker_sessions: Arc<dyn WorkerSessions> = if deps.worker_sessions.is_noop() {
        Arc::new(runner_dispatch.clone())
    } else {
        Arc::clone(&deps.worker_sessions)
    };
    let cloud_vm =
        crate::services::cloud_vm::build_cloud_vm_service(db.settings(), Arc::clone(clock));
    f.core
        .execution_gate
        .add_revoker(Arc::new(crate::services::cloud_vm::KernelCloudVmRevoker(
            cloud_vm.clone(),
        )));
    let live_screen = crate::services::live_screen::build_live_screen_service(
        cloud_vm.clone(),
        Arc::clone(clock),
        Arc::clone(&deps.random),
    );
    WiredRunners {
        transfer: area.transfer,
        runner_service: area.runner_service,
        runner_pairing: area.runner_pairing,
        runner_links: area.runner_links,
        machines: area.machines,
        jobs: area.jobs,
        accounts: area.accounts,
        switches: area.switches,
        environments: area.environments,
        room_targets: wired.room_targets,
        runner_turns: wired.runner_turns,
        agent_turns: wired.agent_turns,
        runner_dispatch,
        task_threads,
        proposals,
        worker_sessions,
        cloud_vm,
        live_screen,
    }
}

fn build_state_service(
    db: &Database,
    auth_mode: AuthMode,
    f: &Foundation,
    ui: &UiServices,
    tm: &TalkAndMemory,
    wr: &WiredRunners,
    clock: &Arc<dyn opensecond_core::Clock>,
) -> StateService {
    let versioner =
        crate::services::state_version::StateVersioner::with_db_probe(db.version_probe());
    let state = StateService::new(
        db.rooms(),
        db.snapshots(),
        f.live.clone(),
        f.core.auth.clone(),
        auth_mode,
        Arc::clone(clock),
        Sections {
            display: ui.display.clone(),
            theme: ui.theme.clone(),
            ember_name: ui.ember_name.clone(),
            ember_models: ui.ember_models.clone(),
            room_targets: wr.room_targets.clone(),
            room_context: ui.room_context.clone(),
            builds: ui.builds.clone(),
            threads: ui.threads.clone(),
            tasks: f.core.tasks.clone(),
            plan: f.core.plan.clone(),
            wake: tm.wake.clone(),
            log: db.log(),
            awareness: AwarenessService::new(ui.threads.clone()),
            messages: db.messages(),
            refs: db.message_refs(),
            traces: db.message_traces(),
            proposals: db.message_proposals(),
            suggested_replies: db.suggested_replies(),
            blocks: db.message_blocks(),
            context: tm.context.clone(),
            runners: wr.runner_service.clone(),
            accounts: wr.accounts.clone(),
            calls: f.personal.calls.clone(),
            voice: f.personal.voice.clone(),
            health_data: f.personal.health_data.clone(),
            browser: ui.browser.clone(),
            agents: f.agents.clone(),
            scopes: crate::services::scopes::ScopeService::new(db, Arc::clone(clock)),
            approvals: f.approvals.clone(),
            task_threads: wr.task_threads.clone(),
            nodes: ui.node_service.clone(),
            talk: tm.talk.clone(),
            cloud_vm: wr.cloud_vm.clone(),
            live_screen: wr.live_screen.clone(),
            ops_host: Arc::clone(&f.ops_host),
        },
    )
    .with_push(ui.push.clone())
    .with_room_badges(db.room_badges())
    .with_plugin_state_registry(f.plugins.state_registry().clone())
    .with_versioner(versioner.clone());
    wire_state_versioner(
        &versioner,
        &f.live,
        &tm.rooms,
        &f.approvals,
        &ui.room_notifications,
        &ui.room_context,
        &f.core.tasks,
        &f.core.plan,
        &f.plugins,
        &ui.threads,
        &wr.runner_service,
        &wr.runner_links,
        &wr.cloud_vm,
        &wr.live_screen,
    );
    state
}

pub(super) fn build_state_and_backups(
    db: &Database,
    auth_mode: AuthMode,
    f: &Foundation,
    ui: &UiServices,
    tm: &TalkAndMemory,
    wr: &WiredRunners,
    deps: &mut Dependencies,
) -> StateAndBackups {
    let clock = &deps.clock;
    let state = build_state_service(db, auth_mode, f, ui, tm, wr, clock);
    let backups = BackupService::new(db.backups(), Arc::clone(clock), ui.stopping.clone());
    let (workspace_transfer, workspace_transfer_hooks) =
        crate::services::workspace_transfer::build_workspace_transfer_service(
            crate::services::workspace_transfer::KernelWorkspaceTransferParts {
                backups: db.backups(),
                settings: db.settings(),
                paths: crate::services::workspace_transfer::archive::WorkspacePaths::from_locations(
                    db.backups().file().to_path_buf(),
                    f.core.workspace_secrets_dir.clone(),
                    deps.machine_key_path.take(),
                ),
                public_url: f.core.workspace_public_url.clone(),
                machine: deps.machine.clone(),
                clock: Arc::clone(clock),
                random: Arc::clone(&deps.random),
                http: crate::http::shared_client().unwrap_or_default(),
                stopping: ui.stopping.clone(),
                relay_domain: deps.relay_domain.take(),
                directory_url: deps.directory_url.take(),
            },
        );
    let provisioning = crate::services::provisioning::build_provisioning_service(
        crate::services::provisioning::KernelProvisioningParts {
            settings: db.settings(),
            workspace_transfer: workspace_transfer.clone(),
            live: f.live.clone(),
            clock: Arc::clone(clock),
            random: Arc::clone(&deps.random),
            stopping: ui.stopping.clone(),
            config: deps.provisioning.clone(),
        },
    );
    StateAndBackups {
        state,
        backups,
        workspace_transfer,
        workspace_transfer_hooks,
        provisioning,
    }
}

struct ConnectionsAndMessaging {
    connections: crate::services::connections::ConnectionService,
    connections_host: Arc<crate::services::connections::KernelConnectionHost>,
    messaging: crate::services::messaging::Messaging,
}

fn build_connections_and_messaging(
    db: &Database,
    auth_mode: AuthMode,
    f: &Foundation,
    ui: &UiServices,
    tm: &TalkAndMemory,
    deps: &mut Dependencies,
) -> ConnectionsAndMessaging {
    let clock = &deps.clock;
    let (connections, connections_host) = crate::services::connections::build_connection_service(
        db,
        crate::services::connections::ConnectionParts {
            clock: Arc::clone(clock),
            random: Arc::clone(&deps.random),
            secrets_dir: f.core.connections_secrets_dir.clone(),
            public_url: f.core.connections_public_url.clone(),
            google_redirect: deps.messaging.gmail_callback.clone(),
            deps: std::mem::take(&mut deps.connections),
        },
    );
    if !deps.messaging.wa_web.available() {
        deps.messaging.wa_web = Arc::new(
            crate::services::messaging::whatsapp_web::BrowserWhatsAppWeb::new(ui.browser.clone()),
        );
    }
    connections.set_whatsapp_web(deps.messaging.wa_web.available());
    let messaging = crate::services::messaging::build_messaging(
        db,
        std::mem::take(&mut deps.messaging),
        crate::services::messaging::KernelMessagingParams {
            card_oks_only: auth_mode == AuthMode::Report,
            clock: Arc::clone(clock),
            random: Arc::clone(&deps.random),
            push: ui.push.clone(),
            secrets_dir: f.core.secrets_dir_for_messaging.clone(),
            public_url: f.core.public_url_for_messaging.clone(),
            tasks: Arc::new(ServerTasks::new(
                f.core.tasks.clone(),
                db.rooms(),
                db.events(),
                ui.push.clone(),
                Arc::clone(clock),
            )),
            facts: Some(tm.facts.clone()),
            mail_auth: Arc::new(crate::services::connections::KernelConnectionsMailAuth(
                connections.clone(),
            )),
            slack_poster: Arc::new(crate::services::connections::KernelConnectionsSlackPoster(
                connections.clone(),
            )),
        },
    );
    messaging.use_ledger(Arc::new(
        crate::services::connections::KernelConnectionsSendLedger(connections.clone()),
    ));
    f.core
        .tasks
        .hand_answers_to(Arc::new(WhatsAppAnswers(messaging.whatsapp().clone())));
    ConnectionsAndMessaging {
        connections,
        connections_host,
        messaging,
    }
}

pub(super) fn build_messaging_and_compute(
    db: &Database,
    auth_mode: AuthMode,
    f: &Foundation,
    ui: &UiServices,
    tm: &TalkAndMemory,
    wr: &WiredRunners,
    deps: &mut Dependencies,
) -> MessagingAndCompute {
    let cm = build_connections_and_messaging(db, auth_mode, f, ui, tm, deps);
    let (agent_account_ids, server_accounts) = resolve_server_accounts(tm, deps);
    let (providers, pools, compute) =
        build_compute_stack(db, ui, tm, wr, deps, &agent_account_ids, &server_accounts);
    let agent_provider = AgentProviderService::new(ProviderParts {
        store: f.core.provider_store.clone(),
        clock: Arc::clone(&deps.clock),
        api: Arc::clone(&deps.provider_api),
        claude_probe: Arc::clone(&deps.claude_probe),
        login: if !deps.agent_configured {
            AgentLogin::Off
        } else if server_accounts.is_empty() {
            AgentLogin::Saved
        } else {
            AgentLogin::Accounts(server_accounts.len())
        },
    });
    let mac_service = MacService::new(Arc::clone(&deps.mac));
    let setup = SetupService::new(SetupParts {
        agent: deps.agent_configured,
        provider: agent_provider.clone(),
        public_url: f.core.configured_public_url.clone(),
        auth: f.core.auth.clone(),
        accounts: wr.accounts.clone(),
        runners: wr.runner_service.clone(),
        push: ui.push.clone(),
        mac: mac_service.clone(),
        chrome: ui.browser.chrome().clone(),
        messaging: cm.messaging.clone(),
    });
    f.core.guard.use_messaging(cm.messaging.clone());
    crate::services::messaging::attach_hooks(&cm.messaging, f.plugins.hooks().clone());
    MessagingAndCompute {
        connections: cm.connections,
        connections_host: cm.connections_host,
        agent_account_ids,
        providers,
        pools,
        compute,
        agent_provider,
        mac_service,
        setup,
        messaging: cm.messaging,
    }
}

fn resolve_server_accounts(
    tm: &TalkAndMemory,
    deps: &mut Dependencies,
) -> (Vec<String>, Vec<crate::services::claude::AgentAccount>) {
    let configured_accounts = std::mem::take(&mut deps.server_accounts);
    if configured_accounts.is_empty() {
        let ids: Vec<String> = tm
            .talk
            .assistant()
            .accounts()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let accounts = ids
            .iter()
            .map(|id| crate::services::claude::AgentAccount {
                id: id.clone(),
                config_dir: None,
            })
            .collect();
        (ids, accounts)
    } else {
        let ids = configured_accounts.iter().map(|a| a.id.clone()).collect();
        (ids, configured_accounts)
    }
}

fn build_compute_stack(
    db: &Database,
    ui: &UiServices,
    tm: &TalkAndMemory,
    wr: &WiredRunners,
    deps: &Dependencies,
    agent_account_ids: &[String],
    server_accounts: &[crate::services::claude::AgentAccount],
) -> (
    crate::services::providers::ProviderService,
    PoolService,
    ComputeService,
) {
    let clock = &deps.clock;
    let live_pools = LivePools::new();
    if let Some(policy) =
        opensecond_core::providers::pools::PoolPolicy::from_agent_accounts(agent_account_ids, &[])
    {
        live_pools.upsert_policy(&policy);
    }
    let providers = crate::services::providers::ProviderService::new(
        crate::services::providers::ProviderParts {
            runners: wr.runner_service.clone(),
            settings: db.settings(),
            probe: Arc::clone(&deps.claude_probe),
            clock: Arc::clone(clock),
            accounts: server_accounts.to_vec(),
            usage: db.usage(),
            pools: db.pools(),
            live_pools: live_pools.clone(),
            models: Some(ui.ember_models.clone()),
        },
    );
    let pools = PoolService::new(PoolParts {
        pools: db.pools(),
        failover_events: db.failover_events(),
        usage: db.usage(),
        settings: db.settings(),
        log: db.log(),
        providers: providers.clone(),
        live_pools,
        clock: Arc::clone(clock),
    });
    let compute = ComputeService::new(ComputeParts {
        db: db.clone(),
        providers: providers.clone(),
        runners: wr.runner_service.clone(),
        pools: pools.clone(),
        clock: Arc::clone(clock),
    });
    tm.talk.assistant().use_pools(pools.clone());
    wr.runner_service.use_pools(pools.clone());
    ui.ember_models.use_compute(compute.clone());
    wr.accounts.use_compute(compute.clone());
    tm.talk.assistant().use_compute(compute.clone());
    wr.runner_turns.use_compute(compute.clone());
    wr.runner_service.use_compute(compute.clone());
    wr.runner_dispatch.use_compute(compute.clone());
    (providers, pools, compute)
}

#[expect(
    clippy::too_many_lines,
    reason = "wires all microkernel subsystems into AppState::Inner in one dependency-ordered pass"
)]
pub(super) fn assemble_inner(
    db: &Database,
    auth_mode: AuthMode,
    inputs: AssembleInputs,
) -> Arc<Inner> {
    let f = inputs.foundation;
    let ui = inputs.ui;
    let tm = inputs.talk_mem;
    let sb = inputs.state_backups;
    let mc = inputs.msg_compute;
    let deps = inputs.deps;
    let intake_privacy =
        crate::services::intake_privacy::IntakePrivacyService::new(db.settings(), db.rooms());
    let sync = crate::services::sync::SyncService::new(db.clone(), Arc::clone(&deps.clock));
    tm.talk.use_sync(sync.clone());
    tm.rooms.use_sync(sync.clone());
    f.agents.use_sync(sync.clone());
    f.approvals.use_sync(sync.clone());
    inputs.runners.task_threads.use_sync(sync.clone());
    inputs.runners.runner_service.use_sync(sync.clone());
    inputs.runners.runner_dispatch.use_sync(sync.clone());
    tm.talk
        .use_issues(crate::services::issues::IssuesService::new(
            crate::services::issues::IssuesParts {
                tasks_store: db.tasks(),
                tasks: f.core.tasks.clone(),
                task_threads: inputs.runners.task_threads.clone(),
                rooms_store: db.rooms(),
                rooms: tm.rooms.clone(),
                scopes: db.scopes(),
                agents: db.agents(),
                messages: db.messages(),
                blocks: db.message_blocks(),
                room_notifications: db.room_notifications(),
                talk: tm.talk.clone(),
                versioner: sb.state.versioner().clone(),
                clock: Arc::clone(&deps.clock),
            },
        ));
    let waitlist =
        crate::services::waitlist::WaitlistService::new(db.settings(), Arc::clone(&deps.clock));
    let runtime_extensions = if let Some(dir) = deps.runtime_extensions_dir {
        crate::plugins::RuntimeExtensionLoader::new(dir)
    } else if std::env::var_os("OPENSECOND_EXTENSIONS_DIR").is_some_and(|value| !value.is_empty()) {
        crate::plugins::RuntimeExtensionLoader::default_from_env()
    } else if let Some(home) = deps.home.as_ref() {
        crate::plugins::RuntimeExtensionLoader::new(home.join(".opensecond").join("extensions"))
    } else {
        crate::plugins::RuntimeExtensionLoader::default_from_env()
    };
    let (room_targets, task_threads, proposals, agent_turns, execution, runners) =
        inputs.runners.into_kernels(
            f.core.execution_tokens,
            f.core.execution_gate,
            f.budget_ledger,
            f.core.builtin_ai.clone(),
            deps.assistant_tasks,
            deps.runner_mcp,
        );
    Arc::new(Inner {
        core: KernelCore {
            clock: Arc::clone(&deps.clock),
            stopping: ui.stopping,
            lag: LoopMonitor::new(),
            kernel_events: f.kernel_events,
            activity: f.core.activity,
            backups: sb.backups,
            builds: ui.builds,
            hosting: deps.hosting,
            public_url: f.core.state_public_url,
            local_url: deps.local_url,
            has_relay: f.core.has_relay,
        },
        auth: AuthKernel {
            auth: f.core.auth,
            pairing: f.core.pairing,
            auth_mode,
            report_log: inputs.report_log,
            secret_links: ui.secret_links,
            machine: deps.machine,
            pairing_routes: deps.pairing_routes,
            direct_scheme: f.core.direct_scheme,
            sealed: f.core.sealed,
            setup: mc.setup,
            program_key: deps.program_key,
        },
        chat: ChatKernel {
            state: sb.state,
            talk: tm.talk,
            rooms: tm.rooms,
            history: f.history,
            messages: db.messages(),
            message_traces: db.message_traces(),
            pinned_messages: db.pinned_messages(),
            uploads: f.uploads,
            live: f.live,
            presence: ui.presence,
            push: ui.push,
            live_activities: ui.live_activities,
            room_notifications: ui.room_notifications,
            room_context: ui.room_context,
            room_targets,
            display: ui.display,
            intake_privacy,
            sync,
        },
        threads: ThreadWorkKernel {
            tasks: f.core.tasks,
            work_items: db.work_items(),
            release_builds: db.release_builds(),
            task_threads,
            proposals,
            nodes: ui.node_service,
            threads: ui.threads,
            plan: f.core.plan,
            scheduled: tm.scheduled,
            delegation: f.delegation,
            wake: tm.wake,
            context: tm.context,
            task_plans: deps.task_plans,
        },
        agents: AgentKernel {
            agents: f.agents,
            agent_turns,
            agent_conversations: tm.agent_conversations,
            agent_permissions: ui.agent_permissions,
            agent_account_ids: mc.agent_account_ids,
            agent_provider: mc.agent_provider,
            providers: mc.providers,
            pools: mc.pools,
            compute: mc.compute,
            ember_name: ui.ember_name,
            ember_models: ui.ember_models,
            ember_lite: deps.ember_lite,
            builtin_ai: f.core.builtin_ai,
            guard: f.core.guard,
            approvals: f.approvals,
            waitlist,
        },
        execution,
        runners,
        plugins: f.plugins,
        runtime_extensions,
    })
}

impl WiredRunners {
    fn into_kernels(
        self,
        execution_tokens: crate::mcp::execution_tokens::ExecutionTokenRegistry,
        execution_gate: crate::services::execution_gate::ExecutionGateService,
        budget_ledger: crate::services::budget_ledger::BudgetLedgerService,
        builtin_ai: crate::services::builtin_ai::BuiltinAi,
        assistant_tasks: Arc<dyn crate::services::workers_view::AssistantTasks>,
        runner_mcp: Option<std::path::PathBuf>,
    ) -> (
        crate::services::room_target::RoomTargetService,
        TaskThreadService,
        crate::services::proposals::ProposalService,
        crate::services::agent_turns::AgentTurns,
        ExecutionKernel,
        RunnerKernel,
    ) {
        let engine_setup = crate::services::engine_setup::EngineSetupService::new(
            Arc::new(self.runner_service.clone()),
            builtin_ai,
        );
        let execution = ExecutionKernel {
            execution_tokens,
            execution_gate,
            budget_ledger,
            runner_dispatch: self.runner_dispatch,
            worker_sessions: self.worker_sessions,
            assistant_tasks,
            runner_turns: self.runner_turns,
        };
        let runners = RunnerKernel {
            engine_setup,
            runners: self.runner_service,
            runner_pairing: self.runner_pairing,
            runner_links: self.runner_links,
            runner_mcp,
            machines: self.machines,
            accounts: self.accounts,
            transfer: self.transfer,
            jobs: self.jobs,
            switches: self.switches,
            environments: self.environments,
        };
        (
            self.room_targets,
            self.task_threads,
            self.proposals,
            self.agent_turns,
            execution,
            runners,
        )
    }
}
