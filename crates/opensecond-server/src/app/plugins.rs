//! Plugin runtime binding, runner area builder, browser/side-app wiring, and versioner hooks.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use opensecond_core::{Clock, RandomSource};
use opensecond_db::Database;
use opensecond_plugin_calls::{CallService, LiveCallService};
use opensecond_plugin_dark::DarkService;
use opensecond_plugin_family::{
    FamilyPlugin, FamilyService, FamilyThemePort, NoFamilyTheme, PluginFamilyStorage,
    SdkFamilyRoomBridge,
};
use opensecond_plugin_hands::browser::desk::{CardGate, NoDesk, StepGate, TaskDesk};
use opensecond_plugin_hands::browser::engine::BrowserEngine;
use opensecond_plugin_hands::browser::files::Places;
use opensecond_plugin_hands::browser::surface::Kit;
use opensecond_plugin_hands::chrome::{
    ChromeParts, ChromeProfileDiscoverer, ChromeService, LocalChromeDiscoverer,
};
use opensecond_plugin_hands::mac::{MacHelper, MacService};
use opensecond_plugin_hands::{
    BrowserParts, BrowserService, HANDS_PLUGIN_ID, HandsService, PluginChromeProfileStore,
    PluginHandsSettings,
};
use opensecond_plugin_messaging::Messaging;
use opensecond_plugin_provisioning::CloudVmService;
use opensecond_plugin_routines::{PluginRoutineStorage, RoutineService};
use opensecond_plugin_screen::LiveScreenService;
use opensecond_plugin_sdk::PluginStoreHandle;
use opensecond_plugin_voice::VoiceService;

use super::build::{Foundation, TalkAndMemory, UiServices};
use super::deps::Dependencies;
use super::plugin_bridges::{
    KernelCalendarActivity, KernelCloudCalendar, KernelEnabledPluginCheck, KernelFamilyHost,
    KernelFamilyTheme, KernelHealthActivity, KernelLabPluginStoreProvider, KernelLabWakeCounter,
    KernelNoteRecall, KernelRoutineControl, KernelRoutineEvents, KernelRoutineSignals,
    SyncedRoutineStorage,
};
use super::plugin_bridges_w23::{
    GuardDesk, GuardGate, KernelBrowserGateControl, KernelCloudVmStateNotifier,
    KernelMessagingConnectionHost, KernelRemoteChromeDiscovery, KernelScreenStateNotifier,
    KernelVoiceTalkBridge, build_hands_kit, plugin_store_handle,
};
use super::wiring::{MessagingAndCompute, StateAndBackups, WiredRunners};
use crate::plugins::{
    ConnectorBridgeHandle, DbPluginStorage, KernelRoomReader, KernelTurnReader, MemoryGraphHandle,
    OnboardingNotifierHandle, PluginRegistry, PluginServiceMap,
};
use crate::services::accounts::AccountService;
use crate::services::activity::ActivityLog;
use crate::services::approvals::ApprovalService;
use crate::services::environments::EnvironmentService;
use crate::services::guard::Guard;
use crate::services::jobs::JobService;
use crate::services::live::LiveHub;
use crate::services::machines::MachineService;
use crate::services::paired_runners::PairedRunners;
use crate::services::rooms::RoomsService;
use crate::services::runner_api::{HttpRunners, LinkedRunners, NoRunners, RunnerApi};
use crate::services::runner_links::RunnerLinks;
use crate::services::runner_pairing::{RunnerPairingParts, RunnerPairingService};
use crate::services::runner_registry::RunnerRegistry;
use crate::services::runners::{RunnerParts, RunnerService};
use crate::services::switches::{SwitchParts, SwitchService};
use crate::services::threads::ThreadService;
use crate::services::transfer::{Roots, TransferParts, TransferService};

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
) -> (BrowserService, HandsService) {
    let clock: &Arc<dyn Clock> = &deps.clock;
    let browser_secrets = deps.secrets_dir.clone();
    let browser_url = deps
        .chrome_url
        .take()
        .unwrap_or_else(|| deps.public_url.clone());
    let hands_store = plugin_store_handle(db, HANDS_PLUGIN_ID);
    let (browser, kit) = browser_service(
        db,
        hands_store.clone(),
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
        build_hands_kit(
            Arc::new(NoDesk),
            Arc::new(CardGate::new(Arc::new(NoDesk), Arc::clone(clock))),
            Some(push.clone()),
            f.core.activity.clone(),
            Arc::clone(clock),
            &data_dir_of(db),
        ),
        &deps.random,
    );
    let hands = HandsService::new(
        Arc::clone(&deps.mac),
        kit,
        Arc::new(PluginHandsSettings::new(hands_store)),
        &data_dir_of(db),
    );
    (browser, hands)
}

pub(super) fn bind_plugins(ctx: &BindContext<'_>) {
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
        plugin.bind_enabled_plugins(Arc::new(KernelEnabledPluginCheck::new(
            &ctx.foundation.plugins,
        )));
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
    if let Some(plugin) = ctx
        .foundation
        .plugins
        .plugin_as::<opensecond_plugin_health::HealthPlugin>(
            opensecond_plugin_health::HEALTH_PLUGIN_ID,
        )
    {
        if let Some(walks) = ctx.deps.personal.walk_tasks.clone() {
            plugin.bind_walks(walks);
        }
        plugin.bind_activity(Arc::new(KernelHealthActivity(
            ctx.foundation.core.activity.clone(),
        )));
        services.insert(plugin.clone());
    }
    if let Some(plugin) = ctx
        .foundation
        .plugins
        .plugin_as::<opensecond_plugin_tasks::TasksPlugin>(opensecond_plugin_tasks::TASKS_PLUGIN_ID)
    {
        let registry = ctx.foundation.plugins.state_registry();
        registry.register_state_contributor(plugin.state_contributor());
        registry.register_plugin_needs_you_contributor(
            opensecond_plugin_tasks::TASKS_PLUGIN_ID,
            plugin.needs_you_contributor(),
        );
        registry.register_message_decorator(plugin.message_block_decorator());
    }
    if let Some(plugin) = ctx
        .foundation
        .plugins
        .plugin_as::<opensecond_plugin_agents::AgentsPlugin>(
            opensecond_plugin_agents::AGENTS_PLUGIN_ID,
        )
    {
        plugin.bind_host(Arc::clone(&ctx.foundation.agents_host) as _);
        let registry = ctx.foundation.plugins.state_registry();
        registry.register_state_contributor(plugin.state_contributor());
        registry.register_message_decorator(plugin.message_block_decorator());
        registry.register_plugin_turn_speaker_resolver(
            opensecond_plugin_agents::AGENTS_PLUGIN_ID,
            plugin.turn_speaker_resolver(),
        );
        registry.register_plugin_agent_policy_hook(
            opensecond_plugin_agents::AGENTS_PLUGIN_ID,
            plugin.policy_hook(),
        );
        services.insert(plugin.clone());
    }
    ctx.foundation.plugins.register_services(services);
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
    let folder = db.path().parent().unwrap_or_else(|| Path::new(""));
    let dark = match f
        .plugins
        .plugin_as::<opensecond_plugin_dark::DarkPlugin>(opensecond_plugin_dark::DARK_PLUGIN_ID)
    {
        Some(plugin) => plugin.build_sqlite_service(
            folder,
            Arc::clone(clock),
            deps.dark.clone(),
            ui.stopping.clone(),
        ),
        None => DarkService::new_sqlite(
            folder,
            Arc::clone(clock),
            deps.dark.clone(),
            ui.stopping.clone(),
        ),
    };
    f.plugins
        .use_dark_status_reader(Arc::new(crate::plugins::KernelDarkStatusReader::new(dark)));
    let calendar_plugin = f
        .plugins
        .plugin_as::<opensecond_plugin_calendar::CalendarPlugin>(
            opensecond_plugin_calendar::CALENDAR_PLUGIN_ID,
        )
        .cloned();
    if let Some(plugin) = calendar_plugin.as_ref() {
        plugin.bind_provider(Arc::clone(&deps.personal.calendar));
        if let Some(items) = deps.personal.calendar_items.clone() {
            plugin.bind_items(items);
        }
        plugin.bind_activity(Arc::new(KernelCalendarActivity(f.core.activity.clone())));
        plugin.bind_cloud(Arc::new(KernelCloudCalendar::new(mc.connections.clone())));
        services.insert(plugin.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_voice::VoicePlugin>(opensecond_plugin_voice::VOICE_PLUGIN_ID)
    {
        plugin.bind_service(f.voice.clone());
        plugin.bind_talk(Arc::new(KernelVoiceTalkBridge::new(tm.talk.clone())));
        services.insert(f.voice.clone());
    }
    let meeting_prep = crate::services::meeting_prep::build_meeting_prep(
        calendar_plugin,
        db.rooms(),
        db.messages(),
        db.settings(),
        Arc::clone(clock),
        deps.zone.clone(),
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
        && let Ok(store) = db.plugin_store(opensecond_plugin_routines::ROUTINES_PLUGIN_ID)
    {
        let handle = PluginStoreHandle::new(Arc::new(DbPluginStorage::new(store)));
        let bridge = Arc::new(KernelRoutineEvents {
            events: db.events(),
            dependencies: db.dependencies(),
        });
        let storage = Arc::new(SyncedRoutineStorage {
            inner: PluginRoutineStorage::with_bridge(handle, bridge),
            settings: db.settings(),
        });
        let routines = RoutineService::new(storage, Arc::clone(clock), deps.zone.clone());
        routines.use_signal_sink(Arc::new(KernelRoutineSignals(f.plugins.hooks().clone())));
        plugin.bind_service(routines.clone());
        plugin.bind_control(Arc::new(KernelRoutineControl {
            routines,
            settings: db.settings(),
            meeting_prep,
            activity: f.core.activity.clone(),
        }));
        services.insert(plugin.clone());
    }
    bind_notes_and_family_plugins(db, f, ui, tm, deps, services);
    bind_ui_appearance_plugins(f, ui, services);
}

fn bind_notes_and_family_plugins(
    db: &Database,
    f: &Foundation,
    ui: &UiServices,
    tm: &TalkAndMemory,
    deps: &Dependencies,
    services: &mut PluginServiceMap,
) {
    if let Some(plugin) = f
        .plugins
        .plugin_as::<opensecond_plugin_notes::NotesPlugin>(opensecond_plugin_notes::NOTES_PLUGIN_ID)
    {
        plugin.bind_recall(Arc::new(KernelNoteRecall::new(tm.recall.clone())));
        services.insert(plugin.clone());
    }
    if let Some(plugin) = f
        .plugins
        .plugin_as::<FamilyPlugin>(opensecond_plugin_family::FAMILY_PLUGIN_ID)
        && let Ok(store) = db.plugin_store(opensecond_plugin_family::FAMILY_PLUGIN_ID)
    {
        let handle = PluginStoreHandle::new(Arc::new(DbPluginStorage::new(store)));
        let room_reader = Arc::new(KernelRoomReader::new(db.rooms()).with_scopes(db.scopes()));
        let turn_reader = Arc::new(KernelTurnReader::new(db.messages()));
        let rooms_bridge = Arc::new(SdkFamilyRoomBridge::new(
            room_reader,
            Arc::clone(&f.room_writer) as _,
            turn_reader,
        ));
        let storage = Arc::new(PluginFamilyStorage::new(handle, rooms_bridge));
        let theme_port: Arc<dyn FamilyThemePort> = match ui.theme.as_ref() {
            Some(theme) => Arc::new(KernelFamilyTheme {
                theme: theme.clone(),
            }),
            None => Arc::new(NoFamilyTheme),
        };
        let family = FamilyService::new(
            storage,
            Arc::clone(&deps.clock),
            Arc::clone(&deps.family_directory),
            Arc::clone(&deps.room_reminders),
            theme_port,
        );
        plugin.bind_service(family);
        plugin.bind_host(Arc::new(KernelFamilyHost {
            presence: ui.presence.clone(),
            live: f.live.clone(),
            stopping: ui.stopping.clone(),
            talk: tm.talk.clone(),
        }));
        services.insert(plugin.clone());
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
        plugin.bind_services(f.calls.clone(), f.live_calls.clone());
        services.insert(f.calls.clone());
        services.insert(f.live_calls.clone());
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
        .plugin_as::<opensecond_plugin_hands::HandsPlugin>(HANDS_PLUGIN_ID)
    {
        plugin.bind_services(
            ui.browser.clone(),
            ui.browser.chrome().clone(),
            ui.hands.clone(),
            mc.mac_service.clone(),
            Arc::new(KernelRemoteChromeDiscovery::new(wr.runner_service.clone())),
            Arc::new(KernelBrowserGateControl::new(f.core.guard.clone())),
        );
        services.insert(ui.browser.clone());
        services.insert(ui.browser.chrome().clone());
        services.insert(mc.mac_service.clone());
    }
    let messaging_connection_host =
        Arc::new(KernelMessagingConnectionHost::new(mc.connections.clone()));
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
        let storage = Arc::new(opensecond_plugin_lab::PluginLabStorage::new(
            plugin_store_handle(db, opensecond_plugin_lab::LAB_PLUGIN_ID),
            Arc::new(KernelLabPluginStoreProvider(db.clone())),
            Arc::new(KernelLabWakeCounter {
                log: db.log(),
                quiet_line: crate::services::talk::QUIET_TURN_LINE,
            }),
        ));
        plugin.bind_service(opensecond_plugin_lab::LabService::new(
            storage,
            Arc::clone(clock),
            crate::services::talk::QUIET_TURN_LINE,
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
    /// The configured addresses a new runner is given, best first.
    pub(super) advertised: Vec<String>,
    /// The server's own address, its links' base.
    pub(super) own: String,
    /// Whether direct runner sessions open a Core bounded thread and issue a scoped `/mcp/runner` lease.
    pub(super) task_plans: bool,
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
        advertised,
        own,
        task_plans,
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
        task_plans,
    });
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
        session: Arc::new(crate::services::switches::NoAssistantTasks),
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
    hands_store: PluginStoreHandle,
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
    let chrome = ChromeService::new(ChromeParts {
        store: Arc::new(PluginChromeProfileStore::new(hands_store.clone())),
        kit: kit.clone(),
        random: Arc::clone(random),
        base_url: wiring.chrome_url.trim_end_matches('/').to_owned(),
        extension_zip: wiring.extension_zip,
        mac: wiring.mac,
        discoverer,
    });
    let browser = BrowserService::new(BrowserParts {
        engine: wiring.engine,
        kit: kit.clone(),
        settings: Arc::new(PluginHandsSettings::new(hands_store)),
        places: Places {
            home: wiring.home,
            data_dir: data_dir_of(db),
            secrets_dir: wiring.secrets_dir,
        },
        live_view: wiring.live_view,
        chrome,
    });
    (browser, kit)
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
    plugins: &PluginRegistry,
    threads: &ThreadService,
    runners: &RunnerService,
    runner_links: &RunnerLinks,
    cloud_vm: &CloudVmService,
    live_screen: &LiveScreenService,
) {
    live.use_versioner(versioner.clone());
    rooms.events().use_versioner(versioner.clone());
    approvals.events().use_versioner(versioner.clone());
    room_notifications.events().use_versioner(versioner.clone());
    room_context.events().use_versioner(versioner.clone());
    plugins.events().use_versioner(versioner.clone());
    threads.use_versioner(versioner.clone());
    runners.use_versioner(versioner.clone());
    runner_links.use_versioner(versioner.clone());
    cloud_vm.use_state_notifier(Arc::new(KernelCloudVmStateNotifier(versioner.clone())));
    live_screen.use_state_notifier(Arc::new(KernelScreenStateNotifier(versioner.clone())));
}

impl super::AppState {
    /// The quick notes and the diary, when the Notes plugin is registered and initialized.
    #[must_use]
    pub fn notes(&self) -> Option<&opensecond_plugin_notes::NoteService> {
        self.inner
            .plugins
            .service::<opensecond_plugin_notes::NotesPlugin>()
            .and_then(opensecond_plugin_notes::NotesPlugin::service)
    }

    /// The owner's calendar and reminders, when the Calendar plugin is registered and initialized.
    #[must_use]
    pub fn calendar(&self) -> Option<&opensecond_plugin_calendar::CalendarService> {
        self.inner
            .plugins
            .service::<opensecond_plugin_calendar::CalendarPlugin>()
            .and_then(opensecond_plugin_calendar::CalendarPlugin::service)
    }

    /// The owner's health and screen time, when the Health plugin is registered and initialized.
    #[must_use]
    pub fn health_data(&self) -> Option<&opensecond_plugin_health::HealthDataService> {
        self.inner
            .plugins
            .service::<opensecond_plugin_health::HealthPlugin>()
            .and_then(opensecond_plugin_health::HealthPlugin::data_service)
    }

    /// Family members' rooms, theme and phones, when the Family plugin is registered and
    /// initialized.
    #[must_use]
    pub fn family(&self) -> Option<&FamilyService> {
        self.inner
            .plugins
            .service::<FamilyPlugin>()
            .filter(|plugin| plugin.plugin_store().is_some())
            .and_then(FamilyPlugin::service)
    }

    /// The routines and quiet hours, when the Routines plugin is registered and initialized.
    #[must_use]
    pub fn routines(&self) -> Option<&RoutineService> {
        self.inner
            .plugins
            .service::<opensecond_plugin_routines::RoutinesPlugin>()
            .filter(|plugin| plugin.plugin_store().is_some())
            .and_then(opensecond_plugin_routines::RoutinesPlugin::service)
    }

    /// The owner's Mac, through its helper, when the Hands plugin is registered.
    #[must_use]
    pub fn mac(&self) -> Option<&MacService> {
        self.inner.plugins.service::<MacService>()
    }

    /// Live-screen session, single-use token, and `Selkies` signaling service, when enabled.
    #[must_use]
    pub fn live_screen(&self) -> Option<&LiveScreenService> {
        self.inner.plugins.service::<LiveScreenService>()
    }

    /// Recorded and shared calls, and their transcripts, when the Calls plugin is registered.
    #[must_use]
    pub fn calls(&self) -> Option<&CallService> {
        self.inner.plugins.service::<CallService>()
    }

    /// Calls being recorded: their live transcript and copilot, when the Calls plugin is
    /// registered.
    #[must_use]
    pub fn live_calls(&self) -> Option<&LiveCallService> {
        self.inner.plugins.service::<LiveCallService>()
    }

    /// Voice calls and dictation, when the Voice plugin is registered.
    #[must_use]
    pub fn voice(&self) -> Option<&VoiceService> {
        self.inner.plugins.service::<VoiceService>()
    }

    /// The owner's messages from outside the app, and the assistant's own WhatsApp number, when
    /// the Messaging plugin is registered.
    #[must_use]
    pub fn messaging(&self) -> Option<&Messaging> {
        self.inner.plugins.service::<Messaging>()
    }

    /// The browser the assistant drives, when the Hands plugin is registered.
    #[must_use]
    pub fn browser(&self) -> Option<&BrowserService> {
        self.inner.plugins.service::<BrowserService>()
    }

    /// The owner's Chrome profiles with the browser extension, when the Hands plugin is
    /// registered.
    #[must_use]
    pub fn chrome(&self) -> Option<&ChromeService> {
        self.inner.plugins.service::<ChromeService>()
    }

    /// The facts: the context folder, when the Memory plugin is registered.
    #[must_use]
    pub fn facts(&self) -> Option<&opensecond_plugin_memory::FactService> {
        self.inner
            .plugins
            .service::<opensecond_plugin_memory::FactService>()
    }

    /// The corrections, standing rules, trial rules and the chat log, when the Memory plugin is
    /// registered.
    #[must_use]
    pub fn learning(&self) -> Option<&opensecond_plugin_memory::LearningService> {
        self.inner
            .plugins
            .service::<opensecond_plugin_memory::LearningService>()
    }

    /// The theme choice, when the Theme plugin is registered.
    #[must_use]
    pub fn theme(&self) -> Option<&opensecond_plugin_theme::ThemeService> {
        self.inner
            .plugins
            .service::<opensecond_plugin_theme::ThemeService>()
    }
}
