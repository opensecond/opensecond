//! Plugin runtime binding, runner area builder, browser/side-app wiring, and versioner hooks.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use opensecond_core::{Clock, RandomSource};
use opensecond_db::Database;
use tokio_util::sync::CancellationToken;

use super::build::{Foundation, TalkAndMemory, UiServices};
use super::deps::Dependencies;
use super::wiring::{MessagingAndCompute, StateAndBackups, WiredRunners};
use crate::plugins::{
    ConnectorBridgeHandle, MemoryGraphHandle, OnboardingNotifierHandle, PluginRegistry,
    PluginServiceMap,
};
use crate::services::accounts::AccountService;
use crate::services::activity::ActivityLog;
use crate::services::approvals::ApprovalService;
use crate::services::browser::BrowserService;
use crate::services::browser::desk::{CardGate, NoDesk, StepGate, TaskDesk};
use crate::services::browser::engine::BrowserEngine;
use crate::services::browser::files::Places;
use crate::services::browser::surface::Kit;
use crate::services::browser::{GuardDesk, GuardGate};
use crate::services::chrome::{ChromeProfileDiscoverer, LocalChromeDiscoverer};
use crate::services::dark::{DarkModels, DarkService};
use crate::services::environments::EnvironmentService;
use crate::services::family::{FamilyDirectory, FamilyService, RoomReminders};
use crate::services::guard::Guard;
use crate::services::jobs::JobService;
use crate::services::live::LiveHub;
use crate::services::machines::MachineService;
use crate::services::paired_runners::PairedRunners;
use crate::services::plan::PlanService;
use crate::services::report::ReportLog;
use crate::services::rooms::RoomsService;
use crate::services::runner_api::{HttpRunners, LinkedRunners, NoRunners, RunnerApi};
use crate::services::runner_links::RunnerLinks;
use crate::services::runner_pairing::{RunnerPairingParts, RunnerPairingService};
use crate::services::runner_registry::RunnerRegistry;
use crate::services::runners::{RunnerParts, RunnerService};
use crate::services::switches::{SwitchParts, SwitchService};
use crate::services::tasks::TaskService;
use crate::services::theme::ThemeService;
use crate::services::threads::ThreadService;
use crate::services::transfer::{Roots, TransferParts, TransferService};
use crate::services::workers_view::AssistantTasks;
use opensecond_plugin_hands::mac::MacHelper;

pub(super) struct BindContext<'a> {
    pub(super) db: &'a Database,
    pub(super) foundation: &'a Foundation,
    pub(super) ui: &'a UiServices,
    pub(super) talk_mem: &'a TalkAndMemory,
    pub(super) runners: &'a WiredRunners,
    pub(super) state_backups: &'a StateAndBackups,
    pub(super) msg_compute: &'a MessagingAndCompute,
    pub(super) deps: &'a Dependencies,
}

pub(super) fn build_browser_and_hands(
    db: &Database,
    f: &Foundation,
    push: &crate::services::push::PushService,
    deps: &mut Dependencies,
) -> (BrowserService, crate::services::hands::HandsService) {
    let clock: &Arc<dyn Clock> = &deps.clock;
    let browser_secrets = deps.secrets_dir.clone();
    let browser_url = deps
        .chrome_url
        .take()
        .unwrap_or_else(|| deps.public_url.clone());
    let (browser, kit) = browser_service(
        db,
        BrowserWiring {
            engine: Arc::clone(&deps.browser),
            live_view: deps.browser_view.take(),
            desk: deps.desk.take(),
            gate: deps.gate.take(),
            guard: f.core.guard.clone(),
            home: deps.browser_home.take().or_else(|| deps.home.clone()),
            secrets_dir: browser_secrets,
            extension_zip: deps.chrome_extension_zip.take(),
            chrome_url: browser_url,
            mac: Arc::clone(&deps.mac),
            chrome_discoverer: deps.chrome_discoverer.take(),
        },
        crate::services::browser::build_kit(
            Arc::new(NoDesk),
            Arc::new(CardGate::new(Arc::new(NoDesk), Arc::clone(clock))),
            Some(push.clone()),
            f.core.activity.clone(),
            Arc::clone(clock),
            &data_dir_of(db),
        ),
        &deps.random,
    );
    let hands = crate::services::hands::build_hands_service(
        Arc::clone(&deps.mac),
        kit,
        db.settings(),
        &data_dir_of(db),
    );
    (browser, hands)
}

pub(super) fn bind_plugins(ctx: &BindContext<'_>) -> ReportLog {
    let clock = &ctx.deps.clock;
    let mut services = PluginServiceMap::default();
    bind_personal_and_side_plugins(ctx, &mut services);
    bind_ops_and_host_plugins(ctx, &mut services);
    if let Some(memory_plugin) = ctx.ui.memory_plugin.as_ref() {
        services.insert(ctx.talk_mem.facts.clone());
        services.insert(ctx.ui.learning.clone());
        services.insert(ctx.talk_mem.recall.clone());
        services.insert(MemoryGraphHandle::new(Arc::new(memory_plugin.clone())));
    }
    if let Some(plugin) = ctx
        .foundation
        .plugins
        .plugin_as::<opensecond_plugin_onboarding::OnboardingPlugin>(
            opensecond_plugin_onboarding::ONBOARDING_PLUGIN_ID,
        )
    {
        services.insert(OnboardingNotifierHandle::new(Arc::new(plugin.clone())));
    }
    if let Some(plugin) = ctx
        .foundation
        .plugins
        .plugin_as::<opensecond_plugin_connectors::JisrPlugin>(
            opensecond_plugin_connectors::JISR_PLUGIN_ID,
        )
    {
        services.insert(ConnectorBridgeHandle::new(Arc::new(plugin.clone())));
    }
    if ctx
        .foundation
        .plugins
        .has_plugin(opensecond_plugin_health::HEALTH_PLUGIN_ID)
    {
        services.insert(ctx.foundation.personal.health_data.clone());
    }
    if let Some(plugin) = ctx
        .foundation
        .plugins
        .plugin_as::<opensecond_plugin_tasks::TasksPlugin>(opensecond_plugin_tasks::TASKS_PLUGIN_ID)
    {
        let host = Arc::new(crate::services::tasks_plugin::KernelTasksHost::new(
            ctx.db.tasks(),
            ctx.foundation.core.plan.clone(),
            ctx.db.work_items(),
            ctx.db.spaces(),
            ctx.db.rooms(),
            ctx.db.messages(),
            ctx.db.message_proposals(),
            Arc::clone(clock),
        ));
        let service = opensecond_plugin_tasks::TasksPluginService::new(host);
        plugin.bind_service(service.clone());
        services.insert(service);
        ctx.foundation
            .plugins
            .state_registry()
            .register_message_decorator(Arc::new(TasksMessageBlockDecorator {
                tasks: ctx.db.tasks(),
                rooms: ctx.db.rooms(),
                agents: ctx.db.agents(),
                proposals: ctx.db.message_proposals(),
                task_service: ctx.foundation.core.tasks.clone(),
                live: ctx.foundation.live.clone(),
            }));
    }
    ctx.foundation.plugins.register_services(services);
    match ctx.talk_mem.briefings.as_ref() {
        Some(plugin) => ReportLog::with_tracker(
            Arc::clone(clock),
            Arc::new(BriefingsReportTracker(plugin.report_tracker())),
        ),
        None => ReportLog::new(Arc::clone(clock)),
    }
}

#[derive(Debug)]
struct BriefingsReportTracker(opensecond_plugin_briefings::report::ReportTracker);

impl opensecond_server_tasks::report::ReportTrackerPort for BriefingsReportTracker {
    fn note_at(&self, now: jiff::Timestamp, peer: Option<std::net::IpAddr>, path: &str) -> bool {
        self.0.note_at(now, peer, path)
    }
}

#[derive(Debug)]
struct TasksMessageBlockDecorator {
    tasks: opensecond_db::TaskStore,
    rooms: opensecond_db::RoomStore,
    agents: opensecond_db::AgentStore,
    proposals: opensecond_db::MessageProposalStore,
    task_service: TaskService,
    live: LiveHub,
}

impl opensecond_plugin_sdk::MessageBlockDecorator for TasksMessageBlockDecorator {
    fn plugin_id(&self) -> &'static str {
        opensecond_plugin_tasks::TASKS_PLUGIN_ID
    }

    fn decorate<'a>(
        &'a self,
        lines: &'a mut [opensecond_api::chat::ChatMessage],
    ) -> futures_util::future::BoxFuture<'a, Result<(), opensecond_plugin_sdk::PluginError>> {
        Box::pin(async move {
            let non_mine_ids: Vec<opensecond_core::MessageId> = lines
                .iter()
                .filter(|line| !line.mine)
                .map(|line| crate::convert::message_from_api(line.id))
                .collect();
            if !non_mine_ids.is_empty() {
                let proposals_map = self
                    .proposals
                    .of_messages(&non_mine_ids)
                    .await
                    .map_err(|e| opensecond_plugin_sdk::PluginError::Storage(e.to_string()))?;
                crate::services::message_blocks::apply_proposals(proposals_map, lines);
            }
            crate::services::message_blocks::hydrate_decisions(&self.tasks, lines)
                .await
                .map_err(|e| opensecond_plugin_sdk::PluginError::Storage(e.to_string()))?;
            crate::services::message_blocks::hydrate_issue_blocks(
                &self.tasks,
                &self.rooms,
                &self.agents,
                Some(&self.task_service),
                Some(&self.live),
                lines,
            )
            .await
            .map_err(|e| opensecond_plugin_sdk::PluginError::Storage(e.to_string()))?;
            Ok(())
        })
    }
}

fn bind_personal_and_side_plugins(ctx: &BindContext<'_>, services: &mut PluginServiceMap) {
    let (db, f, ui, tm, mc, deps) = (
        ctx.db,
        ctx.foundation,
        ctx.ui,
        ctx.talk_mem,
        ctx.msg_compute,
        ctx.deps,
    );
    let clock = &deps.clock;
    let dark_plugin = f
        .plugins
        .plugin_as::<opensecond_plugin_dark::DarkPlugin>(opensecond_plugin_dark::DARK_PLUGIN_ID);
    let (dark, family) = side_apps(
        db,
        clock,
        &ui.stopping,
        ui.theme.as_ref(),
        SideParts {
            dark: deps.dark.clone(),
            family_directory: Arc::clone(&deps.family_directory),
            room_reminders: Arc::clone(&deps.room_reminders),
        },
        dark_plugin,
    );
    f.plugins
        .use_dark_status_reader(Arc::new(crate::plugins::KernelDarkStatusReader::new(dark)));
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_calendar::CalendarPlugin>(
            opensecond_plugin_calendar::CALENDAR_PLUGIN_ID,
        )
    {
        plugin.bind_service(f.personal.calendar.clone());
        plugin.bind_cloud(Arc::new(
            crate::services::calendar::KernelCloudCalendar::new(mc.connections.clone()),
        ));
        services.insert(f.personal.calendar.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_voice::VoicePlugin>(opensecond_plugin_voice::VOICE_PLUGIN_ID)
    {
        plugin.bind_service(f.personal.voice.clone());
        plugin.bind_talk(Arc::new(
            crate::services::voice::KernelVoiceTalkBridge::new(tm.talk.clone()),
        ));
        services.insert(f.personal.voice.clone());
    }
    let meeting_prep = crate::services::meeting_prep::build_meeting_prep(
        f.personal.calendar.clone(),
        f.core.tasks.clone(),
        db.settings(),
        Arc::clone(clock),
        tm.briefings.as_ref(),
    );
    if let Some(briefings) = tm.briefings.as_ref() {
        if let Some(nightly) = briefings.nightly() {
            services.insert(nightly.clone());
        }
        services.insert(meeting_prep.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_routines::RoutinesPlugin>(
            opensecond_plugin_routines::ROUTINES_PLUGIN_ID,
        )
    {
        plugin.bind_service(ui.routines.clone());
        plugin.bind_control(Arc::new(
            crate::services::routines::KernelRoutineControl::new(
                ui.routines.clone(),
                meeting_prep,
                f.core.activity.clone(),
            ),
        ));
        services.insert(ui.routines.clone());
    }
    bind_notes_and_family_plugins(f, ui, tm, family, services);
    bind_ui_appearance_plugins(f, ui, services);
}

fn bind_notes_and_family_plugins(
    f: &Foundation,
    ui: &UiServices,
    tm: &TalkAndMemory,
    family: FamilyService,
    services: &mut PluginServiceMap,
) {
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_notes::NotesPlugin>(opensecond_plugin_notes::NOTES_PLUGIN_ID)
    {
        plugin.bind_service(ui.notes.clone());
        plugin.bind_recall(Arc::new(crate::services::notes::KernelNoteRecall::new(
            tm.recall.clone(),
        )));
        services.insert(ui.notes.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_family::FamilyPlugin>(
            opensecond_plugin_family::FAMILY_PLUGIN_ID,
        )
    {
        plugin.bind_service(family.clone());
        plugin.bind_host(Arc::new(crate::services::family::KernelFamilyHost::new(
            ui.presence.clone(),
            f.live.clone(),
            ui.stopping.clone(),
            tm.talk.clone(),
        )));
        services.insert(family);
    }
}

fn bind_ui_appearance_plugins(f: &Foundation, ui: &UiServices, services: &mut PluginServiceMap) {
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_theme::ThemePlugin>(opensecond_plugin_theme::THEME_PLUGIN_ID)
        && let Some(theme) = ui.theme.as_ref()
    {
        plugin.bind_service(theme.clone());
        services.insert(theme.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_calls::CallsPlugin>(opensecond_plugin_calls::CALLS_PLUGIN_ID)
    {
        plugin.bind_services(f.personal.calls.clone(), f.personal.live_calls.clone());
        services.insert(f.personal.calls.clone());
        services.insert(f.personal.live_calls.clone());
    }
}

fn bind_ops_and_host_plugins(ctx: &BindContext<'_>, services: &mut PluginServiceMap) {
    let (db, f, ui, wr, sb, mc, deps) = (
        ctx.db,
        ctx.foundation,
        ctx.ui,
        ctx.runners,
        ctx.state_backups,
        ctx.msg_compute,
        ctx.deps,
    );
    let clock = &deps.clock;
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_hands::HandsPlugin>(opensecond_plugin_hands::HANDS_PLUGIN_ID)
    {
        plugin.bind_services(
            ui.browser.clone(),
            ui.browser.chrome().clone(),
            ui.hands.clone(),
            mc.mac_service.clone(),
            Arc::new(crate::services::chrome::KernelRemoteChromeDiscovery::new(
                wr.runner_service.clone(),
            )),
            Arc::new(crate::services::hands::KernelBrowserGateControl::new(
                f.core.guard.clone(),
            )),
        );
        services.insert(ui.browser.clone());
        services.insert(ui.browser.chrome().clone());
        services.insert(mc.mac_service.clone());
    }
    let messaging_connection_host = Arc::new(
        crate::services::messaging::KernelMessagingConnectionHost::new(mc.connections.clone()),
    );
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_messaging::MessagingPlugin>(
            opensecond_plugin_messaging::MESSAGING_PLUGIN_ID,
        )
    {
        plugin.bind_services(
            mc.messaging.clone(),
            Arc::clone(&messaging_connection_host) as _,
        );
        services.insert(mc.messaging.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_lab::LabPlugin>(opensecond_plugin_lab::LAB_PLUGIN_ID)
    {
        plugin.bind_service(crate::services::lab::build_lab_service(
            db.lab(),
            Arc::clone(clock),
        ));
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_connections::ConnectionsPlugin>(
            opensecond_plugin_connections::CONNECTIONS_PLUGIN_ID,
        )
    {
        let port = Arc::new(crate::services::connections::KernelConnectionsCorePort(
            mc.connections.clone(),
        ));
        plugin.bind_port(port);
        if let Some(handle) = plugin.handle() {
            mc.connections.bind_external_connectors(Arc::new(
                crate::services::connections::KernelExternalConnectors(handle.clone()),
            ));
            services.insert(handle);
        }
    }
    services.insert(mc.connections.clone());
    services.insert(sb.workspace_transfer.clone());
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_provisioning::ProvisioningPlugin>(
            opensecond_plugin_provisioning::PROVISIONING_PLUGIN_ID,
        )
    {
        plugin.bind_services(sb.provisioning.clone(), wr.cloud_vm.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_screen::ScreenPlugin>(
            opensecond_plugin_screen::SCREEN_PLUGIN_ID,
        )
    {
        plugin.bind_service(wr.live_screen.clone());
        services.insert(wr.live_screen.clone());
    }
}

/// What [`runner_area`] builds the runners' services from.
pub(super) struct RunnerInputs<'a> {
    pub(super) db: &'a Database,
    pub(super) activity: &'a ActivityLog,
    pub(super) clock: &'a Arc<dyn Clock>,
    pub(super) random: &'a Arc<dyn RandomSource>,
    pub(super) threads: &'a ThreadService,
    pub(super) uploads: PathBuf,
    pub(super) home: Option<PathBuf>,
    pub(super) private: crate::services::private::PrivatePaths,
    pub(super) runners: Arc<dyn RunnerApi>,
    pub(super) assistant_tasks: &'a Arc<dyn AssistantTasks>,
    pub(super) tasks: &'a TaskService,
    /// The configured addresses a new runner is given, best first.
    pub(super) advertised: Vec<String>,
    /// The server's own address, its links' base.
    pub(super) own: String,
}

/// The runners' services, wired together.
pub(super) struct RunnerArea {
    pub(super) transfer: TransferService,
    pub(super) runner_service: RunnerService,
    pub(super) runner_pairing: RunnerPairingService,
    pub(super) runner_links: RunnerLinks,
    pub(super) machines: MachineService,
    pub(super) jobs: JobService,
    pub(super) accounts: AccountService,
    pub(super) switches: SwitchService,
    pub(super) environments: EnvironmentService,
}

/// Each runner's name in words, by its machine id, for the Tasks list's hut filter.
fn hut_names(runners: &RunnerService) -> std::collections::BTreeMap<String, String> {
    runners
        .machines()
        .into_iter()
        .map(|m| {
            let place = runners.place(&m);
            (m, place)
        })
        .collect()
}

/// The runners' services: their sessions, machines, accounts, files, jobs, switches and the
/// Environments page.
pub(super) fn runner_area(inputs: RunnerInputs<'_>) -> RunnerArea {
    let RunnerInputs {
        db,
        activity,
        clock,
        random,
        threads,
        uploads,
        home,
        private,
        runners: configured,
        assistant_tasks,
        tasks,
        advertised,
        own,
    } = inputs;
    let paired = PairedRunners::new(db.paired_runners());
    let (runners, runner_links) = linked_runners(&configured, &paired);
    let runner_pairing = RunnerPairingService::new(RunnerPairingParts {
        paired,
        configured,
        links: runner_links.clone(),
        clock: Arc::clone(clock),
        random: Arc::clone(random),
        advertised,
        own,
    });
    let transfer = TransferService::new(TransferParts {
        api: Arc::clone(&runners),
        pulls: db.pulls(),
        activity: activity.clone(),
        roots: Roots {
            uploads,
            home,
            private,
        },
        clock: Arc::clone(clock),
        random: Arc::clone(random),
    });
    let runner_service = RunnerService::new(RunnerParts {
        api: runners,
        threads: threads.clone(),
        store: db.threads(),
        usage: db.usage(),
        activity: activity.clone(),
        transfer: transfer.clone(),
        clock: Arc::clone(clock),
        tasks: tasks.clone(),
    });
    tasks.name_huts(hut_names(&runner_service));
    let machines = MachineService::new(
        db.machines(),
        db.threads(),
        db.usage(),
        runner_service.clone(),
        Arc::clone(clock),
    );
    let jobs = JobService::new(runner_service.clone(), activity.clone(), Arc::clone(clock));
    let accounts = AccountService::new(
        db.usage(),
        runner_service.clone(),
        activity.clone(),
        Arc::clone(clock),
    )
    .with_rooms(db.rooms());
    let switches = SwitchService::new(SwitchParts {
        settings: db.settings(),
        runners: runner_service.clone(),
        threads: threads.clone(),
        accounts: accounts.clone(),
        session: Arc::clone(assistant_tasks),
        activity: activity.clone(),
        clock: Arc::clone(clock),
    });
    let environments = EnvironmentService::new(
        runner_service.clone(),
        threads.clone(),
        db.threads(),
        accounts.clone(),
        Arc::clone(clock),
    );
    RunnerArea {
        transfer,
        runner_service,
        runner_pairing,
        runner_links,
        machines,
        jobs,
        accounts,
        switches,
        environments,
    }
}

/// Every runner, configured or paired, reached over its own connection while it has one and at
/// its address otherwise, and the registry of those connections.
fn linked_runners(
    configured: &Arc<dyn RunnerApi>,
    paired: &PairedRunners,
) -> (Arc<dyn RunnerApi>, RunnerLinks) {
    let paired_api: Arc<dyn RunnerApi> = match crate::http::shared_client() {
        Ok(client) => Arc::new(HttpRunners::over(client, Arc::new(paired.clone()))),
        Err(error) => {
            tracing::error!(error = %crate::error::chain(&error), "paired runners can't be reached");
            Arc::new(NoRunners)
        }
    };
    let registry = Arc::new(RunnerRegistry::new(Arc::clone(configured), paired_api));
    let links = RunnerLinks::new();
    (Arc::new(LinkedRunners::new(registry, links.clone())), links)
}

/// What the browser is wired from.
pub(super) struct BrowserWiring {
    pub(super) engine: Arc<dyn BrowserEngine>,
    pub(super) live_view: Option<String>,
    pub(super) desk: Option<Arc<dyn TaskDesk>>,
    pub(super) gate: Option<Arc<dyn StepGate>>,
    pub(super) guard: Guard,
    pub(super) home: Option<PathBuf>,
    pub(super) secrets_dir: PathBuf,
    pub(super) extension_zip: Option<PathBuf>,
    pub(super) chrome_url: String,
    pub(super) mac: Arc<dyn MacHelper>,
    pub(super) chrome_discoverer: Option<Arc<dyn ChromeProfileDiscoverer>>,
}

/// The data folder: the database's.
pub(super) fn data_dir_of(db: &Database) -> PathBuf {
    let dir = db
        .path()
        .parent()
        .map_or_else(PathBuf::new, Path::to_path_buf);
    std::path::absolute(&dir).unwrap_or(dir)
}

/// The browser and the owner's Chrome profiles, over `kit` (its desk and gate replaced by the
/// wiring's).
pub(super) fn browser_service(
    db: &Database,
    wiring: BrowserWiring,
    mut kit: Kit,
    random: &Arc<dyn RandomSource>,
) -> (BrowserService, Kit) {
    let (desk, gate): (Arc<dyn TaskDesk>, Arc<dyn StepGate>) = match wiring.desk {
        Some(desk) => {
            let gate = wiring.gate.unwrap_or_else(|| {
                Arc::new(CardGate::new(Arc::clone(&desk), Arc::clone(&kit.clock)))
            });
            (desk, gate)
        }
        None => (
            Arc::new(GuardDesk(wiring.guard.clone())),
            wiring
                .gate
                .unwrap_or_else(|| Arc::new(GuardGate(wiring.guard))),
        ),
    };
    kit.desk = desk;
    kit.gate = gate;
    let discoverer = wiring
        .chrome_discoverer
        .unwrap_or_else(|| Arc::new(LocalChromeDiscoverer::new(wiring.home.clone())));
    let chrome = crate::services::chrome::build_chrome_service(
        crate::services::chrome::KernelChromeParams {
            store: db.chrome(),
            kit: kit.clone(),
            random: Arc::clone(random),
            base_url: wiring.chrome_url.trim_end_matches('/').to_owned(),
            extension_zip: wiring.extension_zip,
            mac: wiring.mac,
            discoverer,
        },
    );
    let browser = crate::services::browser::build_browser_service(
        wiring.engine,
        kit.clone(),
        db.settings(),
        Places {
            home: wiring.home,
            data_dir: data_dir_of(db),
            secrets_dir: wiring.secrets_dir,
        },
        wiring.live_view,
        chrome,
    );
    (browser, kit)
}

/// What the side apps are built from, besides the database, clock and theme.
struct SideParts {
    dark: DarkModels,
    family_directory: Arc<dyn FamilyDirectory>,
    room_reminders: Arc<dyn RoomReminders>,
}

/// The side apps: the off-the-record room (kept beside the database) and family
/// members' rooms.
fn side_apps(
    db: &Database,
    clock: &Arc<dyn Clock>,
    stopping: &CancellationToken,
    theme: Option<&ThemeService>,
    parts: SideParts,
    dark_plugin: Option<&opensecond_plugin_dark::DarkPlugin>,
) -> (DarkService, FamilyService) {
    let folder = db.path().parent().unwrap_or_else(|| Path::new(""));
    let dark = crate::services::dark::build_dark_service(
        folder,
        Arc::clone(clock),
        parts.dark,
        stopping.clone(),
        dark_plugin,
    );
    let family = crate::services::family::build_family_service(
        db.family(),
        Arc::clone(clock),
        parts.family_directory,
        parts.room_reminders,
        theme.cloned(),
    );
    (dark, family)
}

/// Connects every broadcast hub and in-memory state holder to the shared `StateVersioner`.
#[expect(
    clippy::too_many_arguments,
    reason = "centralizes all StateVersioner bindings in one explicit wiring site"
)]
pub(super) fn wire_state_versioner(
    versioner: &crate::services::state_version::StateVersioner,
    live: &LiveHub,
    rooms: &RoomsService,
    approvals: &ApprovalService,
    room_notifications: &crate::services::room_notifications::RoomNotificationService,
    room_context: &crate::services::room_context::RoomContextService,
    tasks: &TaskService,
    plan: &PlanService,
    plugins: &PluginRegistry,
    threads: &ThreadService,
    runners: &RunnerService,
    runner_links: &RunnerLinks,
    cloud_vm: &crate::services::cloud_vm::CloudVmService,
    live_screen: &crate::services::live_screen::LiveScreenService,
) {
    live.use_versioner(versioner.clone());
    rooms.events().use_versioner(versioner.clone());
    approvals.events().use_versioner(versioner.clone());
    room_notifications.events().use_versioner(versioner.clone());
    room_context.events().use_versioner(versioner.clone());
    tasks.use_versioner(versioner.clone());
    plan.use_versioner(versioner.clone());
    plugins.events().use_versioner(versioner.clone());
    threads.use_versioner(versioner.clone());
    runners.use_versioner(versioner.clone());
    runner_links.use_versioner(versioner.clone());
    cloud_vm.use_state_notifier(crate::services::cloud_vm::cloud_vm_state_notifier(
        versioner.clone(),
    ));
    live_screen.use_state_notifier(crate::services::live_screen::live_screen_state_notifier(
        versioner.clone(),
    ));
}
