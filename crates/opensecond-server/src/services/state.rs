//! The app's state for a room (`GET /api/state`): what it shows, built from the stores and the
//! live values on each request.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use opensecond_api as api;
use opensecond_api::ids::ProjectId;
use opensecond_api::rooms::RoomRow;
use opensecond_api::state::State;
use opensecond_api::tasks::ProjectStatus;
use opensecond_core::message::{Author, preview};
use opensecond_core::room_notifications::RoomNotificationPrefs;
use opensecond_core::task::Owner;
use opensecond_core::upload::StoredFile;
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_db::{
    DbError, LogStore, MessageBlockStore, MessageProposalStore, MessageRefStore, MessageStore,
    MessageTraceStore, RoomLine, RoomStore, SnapshotStore, SuggestedReplyStore,
};

use crate::config::AuthMode;
use crate::convert::{device_to_api, room_to_api, timestamp_to_api};
use crate::services::accounts::AccountService;
use crate::services::auth::{AuthError, AuthService};
use crate::services::awareness::AwarenessService;
use crate::services::browser::BrowserService;
use crate::services::calls::CallService;
use crate::services::chat::{chat_lines, one_line};
use crate::services::context::ContextService;
use crate::services::display::DisplayService;
use crate::services::ember_name::EmberNameService;
use crate::services::health_data::HealthDataService;
use crate::services::live::LiveHub;
use crate::services::plan::PlanService;
use crate::services::push::PushService;
use crate::services::room_notifications::prefs_to_api;
use crate::services::runners::RunnerService;
use crate::services::settings_build::BuildService;
use crate::services::tasks::TaskService;
use crate::services::theme::ThemeService;
use crate::services::threads::{ThreadError, ThreadService};
use crate::services::voice::VoiceService;
use crate::services::wake::WakeService;

/// Characters of a room's last message shown in the switcher.
const LAST_LENGTH: usize = 120;
/// A room's last line when its last message is files with no text.
const SENT_A_FILE: &str = "Sent a file";
/// Lines of the activity log in the state's `did`.
const DID_LINES: u64 = 40;

/// Threads in the state's `taskThreads` besides those of its tasks and the unread ones: the
/// newest. A server keeps a thread per task it ever had, and the state goes out on every change.
const THREADS_KEPT: usize = 200;

/// Minutes a device's "last seen" is given in: one in use is seen again every minute.
pub(crate) const SEEN_MINUTES: i64 = 10;

/// Why the state could not be built.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StateError {
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
    /// The device list could not be read.
    #[error("could not list the devices")]
    Devices(#[from] AuthError),
    /// The coding threads could not be read.
    #[error("could not read the coding threads")]
    Threads(#[from] ThreadError),
    /// A section's service failed (`.map_err(StateError::section)?` where its error is not a
    /// database error).
    #[error("a section of the state could not be read")]
    Section(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl StateError {
    /// A section's failure, caused by `error`.
    pub fn section(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Section(Box::new(error))
    }
}

/// The services the state's sections are read from, besides the rooms and the chat.
///
/// Filling a state key is three lines: the area's service as a field here, its line where
/// `AppState::new` makes this, and the key read from it in [`StateService::state`]'s `State`,
/// in place of its stand-in.
#[derive(Clone, Debug)]
pub struct Sections {
    /// `ui`: what the app hides.
    pub display: DisplayService,
    /// `theme`: the theme choice (defaults when the `theme` plugin is absent).
    pub theme: Option<ThemeService>,
    /// `emberName`: what the owner calls their ember.
    pub ember_name: EmberNameService,
    /// The ember's model, for internal resolution.
    pub ember_models: crate::services::ember_model::EmberModels,
    /// Each room's execution target, for its header and offline banners.
    pub room_targets: crate::services::room_target::RoomTargetService,
    /// `roomContext` and `showContextIndicator`: per-room context usage and toggle.
    pub room_context: crate::services::room_context::RoomContextService,
    /// `builds`: the newest build of the app per platform.
    pub builds: BuildService,
    /// `threads`, `followed` and `t3Running`: the coding-thread app's threads.
    pub threads: ThreadService,
    /// `issues`, `today`, `projects`, `goals`, `todos`, `weekStart`, `areas` and `report`.
    pub tasks: TaskService,
    /// `loops`, `focus` and `tasks` (the assistant's background jobs).
    pub plan: PlanService,
    /// `on`, `pending`, `checkins` and `watches`: the wake rule.
    pub wake: WakeService,
    /// `did`: the activity log.
    pub log: LogStore,
    /// `awareness`: how fresh each source is.
    pub awareness: AwarenessService,
    /// Message rows for batched metadata lookups (e.g. `recalled_from_json`).
    pub messages: MessageStore,
    /// The chips on `chat`'s answers.
    pub refs: MessageRefStore,
    /// The trace summaries on `chat`'s answers.
    pub traces: MessageTraceStore,
    /// The tasks proposed with `chat`'s answers.
    pub proposals: MessageProposalStore,
    /// The one-tap answers offered with `chat`'s answers.
    pub suggested_replies: SuggestedReplyStore,
    /// Structured interactive `MessageBlock` cards on `chat`'s answers.
    pub blocks: MessageBlockStore,
    /// `contextAt`: when the assistant's awareness was last brought up to date.
    pub context: ContextService,
    /// `sessions`, `mySessions` and the runners' part of `machines`: the runners' sessions.
    pub runners: RunnerService,
    /// `accounts`, `usage`, `assistantAccount` and `account`: the assistant's accounts.
    pub accounts: AccountService,
    /// `recording`: the call being recorded on the Mac.
    pub calls: CallService,
    /// `voice` and `lastCall`: whether dictation works, and the last voice call.
    pub voice: VoiceService,
    /// `healthAt`, `health` and `screentimeAt`: the phone's health and the Mac's screen time.
    pub health_data: HealthDataService,
    /// `browser`, `chrome`, `chromePairing` and `chromeLatest`: the assistant's browser and the
    /// owner's Chrome profiles.
    pub browser: BrowserService,
    /// `agents`: the configured agents, when there is one besides the default.
    pub agents: crate::services::agents::AgentService,
    /// Each room as a Scope (its Space, visibility, Agents, star and external connections),
    /// and `starred` and `externalConnections` (ADR 0045).
    pub scopes: crate::services::scopes::ScopeService,
    /// `approvals`: the requests waiting on an answer.
    pub approvals: crate::services::approvals::ApprovalService,
    /// `thread`, `taskThreads`, anchor thread summaries, and unread roll-ups.
    pub task_threads: crate::services::task_threads::TaskThreadService,
    /// `nodeCard` and `nodeLinks` for the requested room or task thread.
    pub nodes: crate::services::nodes::NodeService,
    /// `queued` and `busySendMode`: the open room's queued messages and busy send setting.
    pub talk: crate::services::talk::TalkService,
    /// `cloudVms`: additive summary of managed zero-open-ports cloud VMs.
    pub cloud_vm: crate::services::cloud_vm::CloudVmService,
    /// `liveScreen`: additive summary of open live-screen sessions.
    pub live_screen: crate::services::live_screen::LiveScreenService,
    /// Report to Ops host bridge used to populate `RoomRow::can_report`.
    pub ops_host: Arc<crate::plugins::KernelOpsHost>,
}

/// Snapshot context passed to a [`PluginStateContributor`] when building `GET /api/state`.
#[derive(Clone, Copy, Debug)]
pub struct PluginStateContext {
    /// The room whose state is being built.
    pub room: RoomId,
    /// When the state snapshot is evaluated.
    pub now: jiff::Timestamp,
    /// Whether the response uses the compact `slim` shape.
    pub slim: bool,
}

/// Extension seam allowing plugins to contribute sections and runtime fingerprints to
/// `GET /api/state` without adding concrete plugin service fields to [`Sections`].
pub trait PluginStateContributor: std::fmt::Debug + Send + Sync {
    /// Stable identifier for this contributor (typically the plugin ID).
    fn id(&self) -> &str;

    /// Runtime-only fingerprint affecting `GET /api/state` for `304`/`ETag` stamps.
    fn runtime_fingerprint(&self, _now: jiff::Timestamp) -> u64 {
        0
    }

    /// Populates plugin-owned fields on `state`.
    fn apply<'a>(
        &'a self,
        ctx: PluginStateContext,
        state: &'a mut State,
    ) -> futures_util::future::BoxFuture<'a, Result<(), StateError>>;
}

/// Unified registry of plugin state contributors, needs-you contributors, and message block
/// decorators shared with [`crate::plugins::PluginRegistry`].
pub use crate::plugins::PluginStateRegistry;

/// Builds the state.
#[derive(Clone, Debug)]
pub struct StateService {
    rooms: RoomStore,
    snapshots: SnapshotStore,
    live: LiveHub,
    auth: AuthService,
    auth_mode: AuthMode,
    clock: Arc<dyn Clock>,
    sections: Sections,
    push: Option<PushService>,
    room_badges: Option<opensecond_db::RoomBadgeStore>,
    plugin_states: PluginStateRegistry,
    versioner: crate::services::state_version::StateVersioner,
    compute: Arc<std::sync::OnceLock<crate::services::compute::ComputeService>>,
    inner: Arc<std::sync::OnceLock<std::sync::Weak<crate::app::Inner>>>,
}

impl StateService {
    /// A service over the stores, the live values, the device sessions and the sections'
    /// services, telling the time with `clock`.
    #[must_use]
    pub fn new(
        rooms: RoomStore,
        snapshots: SnapshotStore,
        live: LiveHub,
        auth: AuthService,
        auth_mode: AuthMode,
        clock: Arc<dyn Clock>,
        sections: Sections,
    ) -> Self {
        Self {
            rooms,
            snapshots,
            live,
            auth,
            auth_mode,
            clock,
            sections,
            push: None,
            room_badges: None,
            plugin_states: PluginStateRegistry::default(),
            versioner: crate::services::state_version::StateVersioner::new(),
            compute: Arc::default(),
            inner: Arc::default(),
        }
    }

    /// Binds a weak reference to `AppState`'s `Inner` so `enrich_rooms` can read canonical thread
    /// summaries without introducing a reference cycle.
    pub(crate) fn bind(&self, inner: std::sync::Weak<crate::app::Inner>) {
        drop(self.inner.set(inner));
    }

    fn app(&self) -> Option<crate::app::AppState> {
        self.inner
            .get()
            .and_then(std::sync::Weak::upgrade)
            .map(crate::app::AppState::from_inner)
    }

    /// Attaches [`ComputeService`](crate::services::compute::ComputeService) so `room_rows`
    /// reflects per-room compute overrides with a single batched lookup.
    pub fn use_compute(&self, compute: crate::services::compute::ComputeService) {
        drop(self.compute.set(compute));
    }

    /// The same service, saying in the state's `push` whether `push` can push.
    #[must_use]
    pub fn with_push(mut self, push: PushService) -> Self {
        self.push = Some(push);
        self
    }

    /// Attaches a [`PluginStateRegistry`] so plugins can contribute state sections and runtime
    /// fingerprints without modifying [`Sections`] or [`Self::new`].
    #[must_use]
    pub fn with_plugin_state_registry(mut self, plugin_states: PluginStateRegistry) -> Self {
        self.plugin_states = plugin_states;
        self
    }

    /// Attaches [`opensecond_db::RoomBadgeStore`] so plugin-contributed room badges populate
    /// `State.room_badges`.
    #[must_use]
    pub fn with_room_badges(mut self, room_badges: opensecond_db::RoomBadgeStore) -> Self {
        self.room_badges = Some(room_badges);
        self
    }

    /// The registered plugin state contributors.
    #[must_use]
    pub fn plugin_state_registry(&self) -> &PluginStateRegistry {
        &self.plugin_states
    }

    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) backing
    /// pre-query `304` checks, response caching, and build telemetry.
    #[must_use]
    pub fn with_versioner(
        mut self,
        versioner: crate::services::state_version::StateVersioner,
    ) -> Self {
        self.versioner = versioner;
        self
    }

    /// The versioner tracking mutations affecting `GET /api/state`.
    #[must_use]
    pub fn versioner(&self) -> &crate::services::state_version::StateVersioner {
        &self.versioner
    }

    /// The room `asked` for, when it exists; Main otherwise (the contract has no error for an
    /// unknown room).
    ///
    /// # Errors
    ///
    /// [`StateError::Database`].
    pub async fn resolve(&self, asked: Option<RoomId>) -> Result<RoomId, StateError> {
        match asked {
            None | Some(RoomId::MAIN) => Ok(RoomId::MAIN),
            Some(room) if self.rooms.get(room).await?.is_some() => Ok(room),
            Some(_) => Ok(RoomId::MAIN),
        }
    }

    /// Like [`Self::resolve`], skipping the database lookup when `room` is Main or already
    /// verified at `(global, db_version)`.
    ///
    /// # Errors
    ///
    /// [`StateError::Database`].
    pub async fn resolve_cached(
        &self,
        asked: Option<RoomId>,
        global: u64,
        db_version: u64,
    ) -> Result<RoomId, StateError> {
        let Some(room) = asked else {
            return Ok(RoomId::MAIN);
        };
        if self.versioner.is_known_room(room, global, db_version) {
            return Ok(room);
        }
        if self.rooms.get(room).await?.is_some() {
            self.versioner.remember_room(room, global, db_version);
            Ok(room)
        } else {
            Ok(RoomId::MAIN)
        }
    }

    /// Computes the current [`StateStamp`](crate::services::state_version::StateStamp) using an
    /// already-read SQLite `db_version`.
    pub async fn stamp_with_db(
        &self,
        shape: crate::services::state_version::StateShape,
        db_version: u64,
    ) -> crate::services::state_version::StateStamp {
        let now = self.clock.now();
        let runtime = self.runtime_fingerprint(now).await;
        self.versioner
            .stamp(shape, db_version, now, self.sections.tasks.zone(), runtime)
    }

    /// Reads SQLite `PRAGMA data_version` and computes the current
    /// [`StateStamp`](crate::services::state_version::StateStamp).
    ///
    /// # Errors
    ///
    /// [`StateError::Database`].
    pub async fn current_stamp(
        &self,
        shape: crate::services::state_version::StateShape,
    ) -> Result<crate::services::state_version::StateStamp, StateError> {
        let db_version = self.versioner.db_version().await?;
        Ok(self.stamp_with_db(shape, db_version).await)
    }

    async fn runtime_fingerprint(&self, now: jiff::Timestamp) -> u64 {
        use std::hash::{Hash as _, Hasher as _};

        let (push_ready, voice_ready) =
            tokio::join!(self.push_ready(), self.sections.voice.ready());
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        push_ready.hash(&mut hasher);
        voice_ready.hash(&mut hasher);
        self.sections.browser.state_fingerprint().hash(&mut hasher);
        self.sections
            .browser
            .chrome()
            .state_fingerprint()
            .hash(&mut hasher);
        if self.sections.live_screen.has_active_sessions() {
            now.as_second().hash(&mut hasher);
        } else {
            0_i64.hash(&mut hasher);
        }
        if !self.plugin_states.is_empty() {
            self.plugin_states
                .runtime_fingerprint(now)
                .hash(&mut hasher);
        }
        hasher.finish()
    }

    /// The state for `room` as a request by `viewer` reads it: [`Self::state`], without what
    /// only a signed-in device reads (the agents and the pending approvals) for a request
    /// without a session, which report mode lets through.
    ///
    /// # Errors
    ///
    /// [`StateError`] when a store fails.
    pub async fn state_for(
        &self,
        room: RoomId,
        viewer: Option<opensecond_core::DeviceId>,
    ) -> Result<State, StateError> {
        self.state_for_shape(room, viewer, false).await
    }

    /// Like [`Self::state_for`], skipping work whose output `slim` discards (finding details and
    /// source freshness).
    ///
    /// # Errors
    ///
    /// [`StateError`] when a store fails.
    pub async fn state_for_shape(
        &self,
        room: RoomId,
        viewer: Option<opensecond_core::DeviceId>,
        slim: bool,
    ) -> Result<State, StateError> {
        let mut state = Box::pin(self.build(room, slim)).await?;
        if viewer.is_none() {
            state.agents.clear();
            state.approvals.clear();
        }
        Ok(state)
    }

    /// The approvals waiting, the one needs-you count over them and the work rows, and the
    /// Tasks list's views with their counts.
    async fn needs_and_views(
        &self,
        now: jiff::Timestamp,
        working: &[opensecond_api::work::WorkRow],
        issues: &[opensecond_api::tasks::Issue],
    ) -> Result<
        (
            Vec<opensecond_api::approvals::Approval>,
            opensecond_api::task_filter::NeedsCount,
            Vec<opensecond_api::task_filter::TaskView>,
        ),
        StateError,
    > {
        let approvals = self
            .sections
            .approvals
            .pending()
            .await
            .map_err(StateError::section)?;
        let today = now
            .to_zoned_datetime(self.sections.tasks.zone().clone())
            .date();
        let needs = crate::services::tasks::needs_count(working, issues, &approvals, today);
        let views = self
            .sections
            .tasks
            .state_views()
            .await
            .map_err(StateError::section)?;
        Ok((approvals, needs, views))
    }

    async fn plan_state(
        &self,
        slim: bool,
    ) -> Result<crate::services::tasks::PlanState, StateError> {
        self.sections
            .tasks
            .plan_state_for(slim)
            .await
            .map_err(StateError::section)
    }

    async fn health_now(&self) -> Result<api::health_today::HealthToday, StateError> {
        self.sections
            .health_data
            .now()
            .await
            .map_err(StateError::section)
    }

    async fn load_room_extras(
        &self,
        room: RoomId,
    ) -> Result<
        (
            Option<api::node::NodeCard>,
            Vec<api::node::NodeLink>,
            Vec<api::talk::QueuedMessage>,
            api::talk::BusySendMode,
        ),
        StateError,
    > {
        let (node_card, node_links) = self.load_node_graph(room).await?;
        let queued = self.sections.talk.queued(room);
        let busy_send_mode = self
            .sections
            .talk
            .busy_send_mode()
            .await
            .map_err(StateError::section)?;
        Ok((node_card, node_links, queued, busy_send_mode))
    }

    async fn push_ready(&self) -> bool {
        match &self.push {
            Some(push) => push.ready().await,
            None => false,
        }
    }

    /// The state for `room` (which must exist: see [`Self::resolve`]), as a signed-in device
    /// reads it.
    ///
    /// # Errors
    ///
    /// [`StateError`] when a store fails.
    pub async fn state(&self, room: RoomId) -> Result<State, StateError> {
        // Boxed: the state's own future is large, and many callers await it.
        Box::pin(self.build(room, false)).await
    }

    /// [`Self::state`]'s work.
    #[expect(
        clippy::too_many_lines,
        reason = "every section of the state, read in one place in the order it is written"
    )]
    async fn build(&self, room: RoomId, slim: bool) -> Result<State, StateError> {
        self.versioner.record_build();
        let now = self.clock.now();
        let labelled_at = whole_minutes(now, 1);
        let mut live = self.live.now(room);
        if let Some(active) = live.as_mut()
            && active.thinking_steps.is_empty()
        {
            if active.plan.is_empty() {
                active.thinking_steps = self.sections.tasks.thinking_steps_for_room(room).await;
            } else {
                active.thinking_steps =
                    crate::services::live::live_plan_to_thinking_steps(&active.plan);
            }
        }
        let (
            chat_res,
            threads_res,
            followed_res,
            running_res,
            plan_res,
            agents_res,
            all_rooms_res,
            thread_stats_res,
            extras_res,
            room_context_res,
            show_context_res,
            runner_sessions_res,
            meta_res,
        ) = tokio::join!(
            self.load_chat(room, labelled_at),
            self.sections.threads.recent(),
            self.sections.threads.followed(),
            self.sections.threads.running(room),
            self.plan_state(slim),
            self.sections.agents.state_rows(),
            self.rooms.list(),
            self.rooms.all_task_thread_stats(),
            self.load_room_extras(room),
            self.sections.room_context.get(room),
            self.sections.room_context.show_indicator(),
            self.sections.runners.state_and_my_sessions(),
            async {
                tokio::join!(
                    self.sections.wake.is_on(),
                    self.sections.wake.pending(),
                    async { Vec::<api::runner::agents::AgentNow>::new() },
                    async {
                        match &self.sections.theme {
                            Some(theme) => theme.choice().await,
                            None => Ok(api::theme::ThemeChoice::default()),
                        }
                    },
                    self.sections.ember_name.name(),
                    self.sections.room_targets.badge(room),
                    self.sections.display.ui(),
                    self.sections.accounts.state_account(),
                    self.auth_info(),
                    self.push_ready(),
                    self.sections.builds.latest(),
                    self.sections.plan.loops(),
                    self.sections.plan.focus(),
                    self.sections.plan.jobs(),
                    self.sections.wake.checkins(),
                    self.sections.wake.watches(),
                    self.did(labelled_at),
                    async {
                        if slim {
                            Ok(Vec::new())
                        } else {
                            self.sections.awareness.sources(now).await
                        }
                    },
                    self.sections.context.context_at(),
                    self.sections.accounts.all(),
                    self.sections.accounts.usage_card(),
                    self.sections.accounts.assistant(),
                    self.sections.voice.ready(),
                    self.sections.voice.last_call(),
                    self.sections.calls.recording(),
                    self.sections.health_data.health_at(),
                    self.health_now(),
                    self.sections.health_data.screentime_at(),
                    self.sections.browser.summary(),
                    self.sections.browser.chrome().summary(),
                    self.sections.cloud_vm.state_summary(),
                    self.sections.live_screen.state_summary(),
                )
            },
        );
        let (snapshot, mut chat) = chat_res?;
        let unread = snapshot.current_unread > 0;
        let threads = threads_res?;
        let followed = followed_res?;
        let running = running_res?;
        let mut plan = plan_res?;
        let mut agents = agents_res?;
        let all_rooms = all_rooms_res?;
        let thread_stats = thread_stats_res?;
        let (node_card, node_links, queued, busy_send_mode) = extras_res?;
        let room_context = room_context_res?;
        let show_context_indicator = show_context_res?;
        let (sessions, my_sessions) = runner_sessions_res?;
        let supervision_tree = crate::services::executions::build_agent_tree(&agents);
        let name_to_id: BTreeMap<String, String> = agents
            .iter()
            .filter(|agent| !agent.id.is_main())
            .map(|agent| (agent.name.clone(), agent.id.as_str().to_owned()))
            .collect();
        for issue in &mut plan.issues {
            if let Some(thread_room) = issue.thread_room {
                let rid = crate::convert::room_from_api(thread_room);
                let live_now = self.live.now(rid).filter(|l| l.agent_id.is_some());
                if live_now.is_some() || !self.live.lanes(rid).is_empty() {
                    crate::services::tasks::promote_live_room_turn(
                        issue,
                        live_now.and_then(|l| l.doing),
                    );
                }
            }
            crate::services::executions::apply_issue_projection(
                &supervision_tree,
                &name_to_id,
                issue,
                now,
            );
        }
        let (thread, mut task_threads, rollups) = self
            .load_thread_rows(room, &all_rooms, &thread_stats, &plan, &mut chat)
            .await?;
        let mut rows = self.room_rows(&snapshot, &plan, now);
        for row in &mut rows {
            if let Some(&extra) = rollups.get(&crate::convert::room_from_api(row.id)) {
                row.unread = row.unread.saturating_add(extra);
            }
        }
        let issue_by_id: BTreeMap<i64, &api::tasks::Issue> =
            plan.issues.iter().map(|i| (i.id.get(), i)).collect();
        for anchor in &mut task_threads {
            crate::services::executions::apply_anchor_projection(
                &supervision_tree,
                &name_to_id,
                anchor,
                issue_by_id.get(&anchor.task.get()).copied(),
                now,
            );
        }
        let today = now
            .to_zoned_datetime(self.sections.tasks.zone().clone())
            .date();
        let working =
            crate::services::tasks::working::working_at(&plan.issues, &threads, now, today);
        let (needs_res, scopes_res) = tokio::join!(
            self.needs_and_views(now, &working, &plan.issues),
            self.with_scopes(rows),
        );
        let (approvals, needs, task_views) = needs_res?;
        let (mut rows, starred, external_connections) = scopes_res?;
        self.enrich_rooms(&mut rows, now).await;
        let mut executions = crate::services::executions::executions_with_tree(
            &plan.issues,
            sessions.iter().chain(&my_sessions),
            &all_rooms,
            &supervision_tree,
            &name_to_id,
            now,
        );
        if let Ok(thread_metas) = self.rooms.all_thread_metas().await {
            let existing_threads: BTreeSet<i64> = executions
                .iter()
                .filter_map(|e| e.thread_id.map(api::ids::RoomId::get))
                .collect();
            for room_row in &all_rooms {
                if room_row.task.is_some()
                    || room_row.is_archived()
                    || existing_threads.contains(&room_row.id.get())
                {
                    continue;
                }
                let Some(meta) = thread_metas.get(&room_row.id) else {
                    continue;
                };
                if meta.delegation_state
                    != Some(opensecond_core::delegation::DelegationState::WaitingApproval)
                {
                    continue;
                }
                let host_room = room_row.parent.unwrap_or(RoomId::MAIN);
                executions.push(api::execution::Execution {
                    id: format!("thread-{}", room_row.id.get()),
                    policy: api::execution::ExecutionPolicy::Direct,
                    state: api::execution::ExecutionState::Waiting,
                    task: None,
                    key: None,
                    session: None,
                    room: room_to_api(host_room),
                    title: room_row.name.clone(),
                    step: Some("Needs your reply".to_owned()),
                    machine: None,
                    place: None,
                    plan_done: None,
                    plan_total: None,
                    since: Some(timestamp_to_api(meta.updated_at)),
                    updated: timestamp_to_api(meta.updated_at),
                    work_state: Some(api::execution::SuperviseWorkState::Escalated),
                    thread_group: Some(api::execution::ThreadGroup::Waiting),
                    thread_state: Some(api::execution::ThreadState::Waiting),
                    surface: Some(api::execution::AttentionSurface::NeedsYou),
                    drawer_lead: None,
                    status_label: Some("Needs you".to_owned()),
                    status_summary: Some("Needs your reply".to_owned()),
                    thread_id: Some(room_to_api(room_row.id)),
                    thread_status: Some(api::execution::ThreadStatus::NeedsYou),
                    execution_activity: Some(api::execution::ExecutionActivity::WaitingInput),
                    phase: None,
                });
            }
        }
        let budgets = opensecond_core::supervise::compute_budget_summaries(
            &supervision_tree,
            agents
                .iter()
                .map(|row| opensecond_core::supervise::AgentBudgetInput {
                    id: row.id.as_str(),
                    limit_cents: row.budget_limit_cents,
                    own_spent_cents: row.budget_spent_cents,
                }),
        );
        let room_to_agent: BTreeMap<i64, String> = agents
            .iter()
            .filter_map(|row| row.room.map(|r| (r.get(), row.id.as_str().to_owned())))
            .collect();
        let mut pending_owner_approvals: BTreeMap<String, u32> = BTreeMap::new();
        for approval in &approvals {
            if approval.waits_on_owner {
                *pending_owner_approvals
                    .entry(approval.agent.as_str().to_owned())
                    .or_default() += 1;
            }
        }
        let mut escalated_agents: BTreeSet<String> = BTreeSet::new();
        for row in &agents {
            let hard_brake = budgets
                .get(row.id.as_str())
                .is_some_and(|b| b.brake == opensecond_core::supervise::BudgetStatus::HardBrake);
            if row.escalation_note.is_some() || hard_brake {
                escalated_agents.insert(row.id.as_str().to_owned());
            }
        }
        let mut work_facts: Vec<(
            String,
            opensecond_core::supervise::AttentionSurface,
            bool,
            bool,
        )> = Vec::new();
        let mut seen_tasks: BTreeSet<i64> = BTreeSet::new();
        for exec in &executions {
            if let Some(tid) = exec.task {
                seen_tasks.insert(tid.get());
            }
            let owner = exec
                .task
                .and_then(|tid| issue_by_id.get(&tid.get()))
                .and_then(|issue| {
                    crate::services::executions::resolve_agent_id(
                        issue.agent.as_deref(),
                        &name_to_id,
                    )
                    .map(str::to_owned)
                })
                .or_else(|| room_to_agent.get(&exec.room.get()).cloned())
                .unwrap_or_else(|| opensecond_core::supervise::DEFAULT_AGENT_ID.to_owned());
            let surface = match exec
                .surface
                .as_ref()
                .map(api::execution::AttentionSurface::as_str)
            {
                Some("needs_you") => opensecond_core::supervise::AttentionSurface::NeedsYou,
                Some("team_drawer") => opensecond_core::supervise::AttentionSurface::TeamDrawer,
                _ => opensecond_core::supervise::AttentionSurface::HomeDirect,
            };
            let is_active = matches!(
                exec.state,
                api::execution::ExecutionState::Running | api::execution::ExecutionState::Queued
            );
            let is_escalated = exec
                .work_state
                .as_ref()
                .map(api::execution::SuperviseWorkState::as_str)
                == Some("escalated")
                || surface == opensecond_core::supervise::AttentionSurface::NeedsYou;
            work_facts.push((owner, surface, is_active, is_escalated));
        }
        for issue in &plan.issues {
            if seen_tasks.contains(&issue.id.get()) {
                continue;
            }
            let Some(live) = issue.live.as_ref() else {
                continue;
            };
            let owner =
                crate::services::executions::resolve_agent_id(issue.agent.as_deref(), &name_to_id)
                    .map_or_else(
                        || opensecond_core::supervise::DEFAULT_AGENT_ID.to_owned(),
                        str::to_owned,
                    );
            let surface = match live
                .surface
                .as_ref()
                .map(api::execution::AttentionSurface::as_str)
            {
                Some("needs_you") => opensecond_core::supervise::AttentionSurface::NeedsYou,
                Some("team_drawer") => opensecond_core::supervise::AttentionSurface::TeamDrawer,
                _ => opensecond_core::supervise::AttentionSurface::HomeDirect,
            };
            let is_active = matches!(
                live.thread_group
                    .as_ref()
                    .map(api::execution::ThreadGroup::as_str),
                Some("working")
            );
            let is_escalated = live
                .work_state
                .as_ref()
                .map(api::execution::SuperviseWorkState::as_str)
                == Some("escalated")
                || surface == opensecond_core::supervise::AttentionSurface::NeedsYou;
            work_facts.push((owner, surface, is_active, is_escalated));
        }
        let work_summaries = opensecond_core::supervise::compute_agent_work_summaries(
            &supervision_tree,
            agents.iter().map(|r| r.id.as_str()),
            work_facts
                .iter()
                .map(|(agent_id, surface, is_active, is_escalated)| {
                    opensecond_core::supervise::AgentWorkFact {
                        agent_id: agent_id.as_str(),
                        surface: *surface,
                        is_active: *is_active,
                        is_escalated: *is_escalated,
                    }
                }),
            &pending_owner_approvals,
            &escalated_agents,
        );
        for row in &mut agents {
            let budget = budgets.get(row.id.as_str()).copied();
            let has_human_escalation = approvals
                .iter()
                .any(|a| a.agent.as_str() == row.id.as_str() && a.waits_on_owner)
                || row.escalation_note.is_some()
                || budget.is_some_and(|b| {
                    b.brake == opensecond_core::supervise::BudgetStatus::HardBrake
                })
                || plan.issues.iter().any(|issue| {
                    issue.live.as_ref().and_then(|l| l.surface.as_ref())
                        == Some(&api::execution::AttentionSurface::NeedsYou)
                        && issue
                            .agent
                            .as_deref()
                            .is_some_and(|a| a == row.id.as_str() || a == row.name)
                });
            if let Ok(proj) = opensecond_core::supervise::project_agent(
                &supervision_tree,
                row.id.as_str(),
                has_human_escalation,
            ) {
                row.surface = Some(api::execution::AttentionSurface::from(
                    proj.surface.as_str(),
                ));
                row.drawer_lead = proj.drawer_lead;
            }
            if let Ok(sup_id) = opensecond_core::supervise::supervise_agent_id(row.id.as_str()) {
                row.role_tier = supervision_tree
                    .get(&sup_id)
                    .map(|n| crate::services::agents::wire::role_tier_to_api(n.role_tier));
                row.depth = supervision_tree
                    .depth_of(&sup_id)
                    .and_then(|d| u32::try_from(d).ok());
            }
            row.budget = budget.map(crate::services::agents::wire::budget_summary_to_api);
            row.work_summary = work_summaries
                .get(row.id.as_str())
                .copied()
                .map(crate::services::agents::wire::work_summary_to_api);
        }
        populate_agent_last_active_at_state(
            &mut agents,
            &rows,
            &plan.issues,
            &task_threads,
            &name_to_id,
        );
        let live_busy =
            live.is_some() || !queued.is_empty() || thread.as_ref().is_some_and(|t| t.running);
        let (
            wake_on_res,
            pending_res,
            agents_now_res,
            theme_res,
            ember_name_res,
            room_target_res,
            ui_res,
            account_res,
            auth_res,
            push_ready,
            builds_res,
            loops_res,
            focus_res,
            jobs_res,
            checkins_res,
            watches_res,
            did_res,
            awareness_res,
            context_at_res,
            all_accounts_res,
            usage_res,
            assistant_account_res,
            voice_ready,
            last_call_res,
            recording_res,
            health_at_res,
            health_res,
            screentime_at_res,
            browser_summary,
            chrome_res,
            cloud_vms_res,
            live_screen_summary,
        ) = meta_res;
        let room_badges = match &self.room_badges {
            Some(store) => {
                let ids: Vec<RoomId> = rows
                    .iter()
                    .map(|r| crate::convert::room_from_api(r.id))
                    .chain(std::iter::once(room))
                    .collect();
                let mut grouped: BTreeMap<String, Vec<api::plugins::PluginRoomBadge>> =
                    BTreeMap::new();
                if let Ok(badges) = store.badges_for_rooms(&ids).await {
                    for b in badges {
                        grouped
                            .entry(b.room_id.get().to_string())
                            .or_default()
                            .push(api::plugins::PluginRoomBadge {
                                plugin_id: b.plugin_id,
                                kind: b.kind,
                                label: b.label,
                                count: b.count,
                                tone: b.tone,
                                updated_at: api::time::Timestamp::new(b.updated_at),
                            });
                    }
                }
                grouped
            }
            None => BTreeMap::new(),
        };
        let mut state = State {
            room: room_to_api(room),
            rooms: rows,
            starred,
            external_connections,
            on: wake_on_res?,
            busy: live_busy,
            live,
            unread,
            pending: u32::try_from(pending_res?).unwrap_or(u32::MAX),
            chat,
            earlier: snapshot.earlier,
            issues: plan.issues,
            working,
            agents_now: agents_now_res,
            executions,
            sessions,
            today: plan.today,
            today_spaces: plan.today_spaces,
            projects: plan.projects,
            goals: plan.goals,
            theme: Some(theme_res.map_err(StateError::section)?),
            ember_name: Some(ember_name_res?),
            room_target: Some(room_target_res?),
            ui: Some(ui_res?),
            account: Some(account_res?),
            room_notifications: snapshot
                .notifications
                .get(&room)
                .filter(|prefs| !prefs.is_default())
                .map(prefs_to_api),
            auth: Some(auth_res?),
            push: push_ready,
            builds: Some(builds_res?),
            threads,
            followed,
            t3_running: running,
            loops: loops_res?,
            todos: plan.todos,
            week_start: plan.week_start,
            focus: focus_res?,
            areas: plan.areas,
            report: plan.report,
            tasks: jobs_res?,
            checkins: checkins_res?,
            watches: watches_res?,
            did: did_res?,
            awareness: awareness_res?,
            context_at: context_at_res?,
            my_sessions,
            machines: self.machine_errors(),
            accounts: all_accounts_res?,
            usage: usage_res?,
            assistant_account: Some(assistant_account_res?),
            voice: voice_ready,
            last_call: last_call_res.map_err(StateError::section)?,
            recording: recording_res.map_err(StateError::section)?,
            health_at: health_at_res.map_err(StateError::section)?,
            health: Some(health_res?),
            screentime_at: screentime_at_res.map_err(StateError::section)?,
            browser: Some(browser_summary),
            chrome: chrome_res.map_err(StateError::section)?,
            chrome_pairing: self.sections.browser.chrome().pairings(),
            chrome_latest: Some(self.sections.browser.chrome().latest()),
            agents,
            approvals,
            needs: Some(needs),
            task_views,
            thread,
            task_threads,
            node_card,
            node_links,
            pinned: snapshot_pins(&snapshot),
            queued,
            busy_send_mode: Some(busy_send_mode),
            room_context,
            show_context_indicator: Some(show_context_indicator),
            cloud_vms: cloud_vms_res.map_err(StateError::section)?,
            live_screen: live_screen_summary,
            plugin_state: BTreeMap::new(),
            room_badges,
            api_version: api::compat::API_VERSION,
            min_api_version: api::compat::MIN_CLIENT_API_VERSION,
            features: api::compat::features(),
        };
        self.plugin_states
            .apply_all(PluginStateContext { room, now, slim }, &mut state)
            .await?;
        Ok(state)
    }

    async fn load_chat(
        &self,
        room: RoomId,
        now: jiff::Timestamp,
    ) -> Result<(opensecond_db::Snapshot, Vec<api::chat::ChatMessage>), StateError> {
        let snapshot = self.snapshots.read(room).await?;
        let mut chat = chat_lines(
            &snapshot.chat,
            &snapshot.quoted,
            &snapshot.quotes,
            &snapshot.reply_quotes,
            &snapshot.files,
            &snapshot.pinned_ids,
            now,
        );
        crate::services::sync::fill_recalled_from(&self.sections.messages, &mut chat).await;
        let all_ids: Vec<MessageId> = chat
            .iter()
            .map(|line| crate::convert::message_from_api(line.id))
            .collect();
        let non_mine_ids: Vec<MessageId> = chat
            .iter()
            .filter(|line| !line.mine)
            .map(|line| crate::convert::message_from_api(line.id))
            .collect();
        let assistant_ids: Vec<MessageId> = chat
            .iter()
            .filter(|line| !line.mine && !line.event)
            .map(|line| crate::convert::message_from_api(line.id))
            .collect();
        let (refs_map, traces_map, proposals_map, replies_map, blocks_map) = tokio::try_join!(
            self.sections.refs.of_messages(&all_ids),
            self.sections.traces.summaries_of(&assistant_ids),
            self.sections.proposals.of_messages(&non_mine_ids),
            self.sections.suggested_replies.of_messages(&assistant_ids),
            self.sections.blocks.of_messages(&all_ids),
        )?;
        crate::services::refs::apply(&refs_map, &mut chat);
        crate::services::traces::apply(&traces_map, &mut chat);
        crate::services::suggested_replies::apply(replies_map, &mut chat);
        crate::services::message_blocks::apply(blocks_map, &mut chat);
        if self.plugin_states.has_message_decorators() {
            self.plugin_states.decorate_messages(&mut chat).await;
        } else {
            crate::services::message_blocks::apply_proposals(proposals_map, &mut chat);
            crate::services::message_blocks::hydrate_decisions(
                self.sections.tasks.store(),
                &mut chat,
            )
            .await?;
            crate::services::message_blocks::hydrate_issue_blocks(
                self.sections.tasks.store(),
                &self.rooms,
                self.sections.agents.store(),
                Some(&self.sections.tasks),
                Some(&self.live),
                &mut chat,
            )
            .await?;
        }
        Ok((snapshot, chat))
    }

    async fn load_node_graph(
        &self,
        room: RoomId,
    ) -> Result<(Option<api::node::NodeCard>, Vec<api::node::NodeLink>), StateError> {
        let card = match self.sections.nodes.card(room).await {
            Ok(resp) => resp.card,
            Err(crate::services::nodes::NodeError::Database(db)) => return Err(db.into()),
            Err(_) => return Ok((None, Vec::new())),
        };
        let links = match self.sections.nodes.links(room).await {
            Ok(resp) => resp.links,
            Err(crate::services::nodes::NodeError::Database(db)) => return Err(db.into()),
            Err(_) => Vec::new(),
        };
        Ok((card, links))
    }

    async fn load_thread_rows(
        &self,
        room: RoomId,
        all_rooms: &[opensecond_core::room::Room],
        thread_stats: &BTreeMap<RoomId, opensecond_db::ThreadStats>,
        plan: &crate::services::tasks::PlanState,
        chat: &mut [api::chat::ChatMessage],
    ) -> Result<
        (
            Option<api::task_thread::ThreadMeta>,
            Vec<api::task_thread::AnchorThread>,
            BTreeMap<RoomId, u32>,
        ),
        DbError,
    > {
        let (_, thread_res, threads_rollups_res) = tokio::join!(
            self.sections.task_threads.fill_anchors(chat, &plan.issues),
            self.sections.task_threads.thread_meta(room),
            self.sections
                .task_threads
                .state_threads_and_rollups_with_stats(
                    all_rooms,
                    thread_stats,
                    &plan.issues,
                    THREADS_KEPT,
                ),
        );
        self.sections
            .task_threads
            .apply_queued_flags(room, chat)
            .await?;
        let thread = thread_res?;
        let (task_threads, rollups) = threads_rollups_res?;
        Ok((thread, task_threads, rollups))
    }

    /// The activity log's newest [`DID_LINES`] lines, newest first.
    async fn did(&self, now: jiff::Timestamp) -> Result<Vec<api::wake::DidLine>, DbError> {
        Ok(self
            .sections
            .log
            .recent(DID_LINES)
            .await?
            .into_iter()
            .map(|line| api::wake::DidLine {
                time: opensecond_core::message::age_label(line.at, now),
                at: timestamp_to_api(line.at),
                text: line.text,
            })
            .collect())
    }

    /// Each machine the server reaches for coding threads and its error at the last look: the
    /// coding-thread app's machines, then the runners.
    fn machine_errors(&self) -> BTreeMap<String, Option<String>> {
        let mut errors = self.sections.threads.machine_errors();
        errors.extend(self.sections.runners.errors());
        errors
    }

    /// Every room's line for the switcher, in its order, with its project, asks, and unified
    /// live/device/provider metadata.
    fn room_rows(
        &self,
        snapshot: &opensecond_db::Snapshot,
        plan: &crate::services::tasks::PlanState,
        now: jiff::Timestamp,
    ) -> Vec<RoomRow> {
        let mut rows: Vec<RoomRow> = snapshot
            .rooms
            .iter()
            .map(|line| self.room_row(line, &snapshot.files, &snapshot.notifications))
            .collect();
        let projects_of: BTreeMap<i64, ProjectId> = snapshot
            .rooms
            .iter()
            .filter_map(|line| Some((line.room.id.get(), ProjectId::new(line.room.project?.get()))))
            .collect();
        let today = now
            .to_zoned_datetime(self.sections.tasks.zone().clone())
            .date();
        crate::services::room_asks::fill(
            &mut rows,
            &projects_of,
            &plan.projects,
            &plan.issues,
            today,
        );
        sort_rooms(&mut rows);
        rows
    }

    /// Enriches `rows` after `with_scopes` has populated `space`, `kind`, and `agents`, matching
    /// canonical thread summaries fail-open so `GET /api/state` never fails if thread listing does.
    async fn enrich_rooms(&self, rows: &mut [RoomRow], now: jiff::Timestamp) {
        if rows.is_empty() {
            return;
        }
        let (default_provider_driver, room_overrides, threads) = tokio::join!(
            async {
                self.sections
                    .ember_models
                    .default()
                    .await
                    .ok()
                    .flatten()
                    .map(|choice| choice.provider.as_str().to_owned())
            },
            async {
                match self.compute.get() {
                    Some(compute) => compute
                        .list_room_overrides()
                        .await
                        .unwrap_or_else(|error| {
                            tracing::debug!(%error, "state: failed to read room compute overrides");
                            Vec::new()
                        })
                        .into_iter()
                        .map(|ov| (ov.room_id, ov))
                        .collect::<BTreeMap<RoomId, opensecond_core::compute::RoomComputeOverride>>(
                        ),
                    None => BTreeMap::new(),
                }
            },
            self.canonical_thread_summaries(),
        );
        crate::services::room_meta::enrich_room_rows(
            rows,
            &crate::services::room_meta::RoomMetaContext {
                live: &self.live,
                room_targets: &self.sections.room_targets,
                runners: &self.sections.runners,
                threads: &threads,
                room_overrides: &room_overrides,
                default_provider_driver: default_provider_driver.as_deref(),
                now,
            },
        )
        .await;
    }

    async fn canonical_thread_summaries(&self) -> Vec<api::canonical_threads::ThreadSummary> {
        let Some(app) = self.app() else {
            return Vec::new();
        };
        let query = api::canonical_threads::ThreadListQuery {
            include_archived: Some(true),
            ..api::canonical_threads::ThreadListQuery::default()
        };
        match Box::pin(app.canonical_threads().list(&query, None)).await {
            Ok(page) => page.threads,
            Err(error) => {
                tracing::warn!(%error, "state: failed to read canonical thread summaries");
                Vec::new()
            }
        }
    }

    /// A room's line for the switcher.
    fn room_row(
        &self,
        entry: &RoomLine,
        files: &BTreeMap<MessageId, Vec<StoredFile>>,
        notifications: &BTreeMap<RoomId, RoomNotificationPrefs>,
    ) -> RoomRow {
        let RoomLine { room, last, unread } = entry;
        let live = self.live.now(room.id);
        let working: Vec<String> = live
            .iter()
            .chain(self.live.lanes(room.id).iter())
            .filter_map(|live| live.agent_id.clone())
            .collect();
        let archived = room.is_archived() && !room.is_main();
        RoomRow {
            id: room_to_api(room.id),
            name: room.name.clone(),
            project: None,
            goal: None,
            active: !archived,
            status: if archived {
                ProjectStatus::Archived
            } else {
                ProjectStatus::Active
            },
            paused_until: None,
            unread: if archived {
                0
            } else {
                u32::try_from(*unread).unwrap_or(u32::MAX)
            },
            needs: 0,
            ask: None,
            ask_id: None,
            busy: live.is_some() || !working.is_empty(),
            doing: live.and_then(|live| live.doing),
            working,
            last: last.as_ref().map(|message| {
                let text = one_line(&message.text);
                if text.is_empty() && files.contains_key(&message.id) {
                    SENT_A_FILE.to_owned()
                } else {
                    preview(&text, LAST_LENGTH)
                }
            }),
            last_at: last
                .as_ref()
                .map(|message| timestamp_to_api(message.created_at)),
            last_mine: last
                .as_ref()
                .is_some_and(|message| message.author == Author::User),
            last_id: last
                .as_ref()
                .map(|message| crate::convert::message_to_api(message.id)),
            parent: room.parent.map(room_to_api),
            task: room.task.map(crate::convert::task_to_api),
            anchor: room.anchor.map(crate::convert::message_to_api),
            notifications: notifications
                .get(&room.id)
                .filter(|prefs| !prefs.is_default())
                .map(prefs_to_api),
            space: None,
            visibility: None,
            kind: None,
            starred: None,
            agents: None,
            external_connections: None,
            group_brief: room.group_brief.clone(),
            group_brief_version: u32::try_from(room.group_brief_version.max(0)).unwrap_or(0),
            group_brief_updated_by: room.group_brief_updated_by.clone(),
            lead_agent_id: room
                .lead_agent_id
                .as_ref()
                .map(|id| api::ids::ConfiguredAgentId::new(id.as_str())),
            can_report: false,
            assigned_agent_id: None,
            provider_driver: None,
            project_name: None,
            device_name: None,
            device_online: None,
            device_last_seen: None,
            device_is_cloud: false,
            branch: None,
            worktree: false,
            diff_added: None,
            diff_removed: None,
            diff_files: None,
            pr_number: None,
            pr_state: None,
            settled: false,
        }
    }

    /// Report to Ops host bridge backing `RoomRow::can_report` and thread `can_report`.
    #[must_use]
    pub(crate) fn ops_host(&self) -> &crate::plugins::KernelOpsHost {
        &self.sections.ops_host
    }

    /// The rooms' lines with what they are as Scopes (ADR 0045), the person's starred Scopes,
    /// and every standing external connection.
    async fn with_scopes(
        &self,
        mut rows: Vec<RoomRow>,
    ) -> Result<
        (
            Vec<RoomRow>,
            Option<Vec<api::ids::RoomId>>,
            Option<Vec<api::scopes::ExternalConnection>>,
        ),
        StateError,
    > {
        let scopes = &self.sections.scopes;
        let row_ids: Vec<RoomId> = rows.iter().map(|row| RoomId::new(row.id.get())).collect();
        let (
            metas_res,
            rosters_res,
            external_res,
            stars_res,
            snapshot_agents_res,
            space_names_res,
            has_ops_target,
            family_rooms,
        ) = tokio::join!(
            scopes.store().metas_of(&row_ids),
            scopes.store().rosters_of(&row_ids),
            scopes.store().external(),
            scopes.store().stars(STAR_USER),
            scopes.agents_and_names(),
            scopes.space_names(),
            self.sections.ops_host.has_target_room(),
            self.sections.ops_host.family_room_ids(),
        );
        let mut metas = metas_res?;
        let mut stored = rosters_res?;
        let external_all = external_res?;
        let stars = stars_res?;
        let (agents, names, dm_agents) = snapshot_agents_res?;
        let space_names = space_names_res?;
        // Resolve any parent rooms needed for bounded rows not already in `row_ids`.
        let mut missing_parents: Vec<RoomId> = metas
            .values()
            .filter(|m| m.lifetime == opensecond_core::scope::ScopeLifetime::Bounded)
            .filter_map(|m| m.parent)
            .filter(|p| !metas.contains_key(p))
            .collect();
        missing_parents.sort();
        missing_parents.dedup();
        if !missing_parents.is_empty() {
            metas.extend(scopes.store().metas_of(&missing_parents).await?);
            stored.extend(scopes.store().rosters_of(&missing_parents).await?);
        }
        let snapshot = crate::services::scopes::ScopeSnapshot {
            metas,
            stored,
            external: external_all,
            dm_agents,
            agents,
            at: Some(self.clock.now()),
        };
        let starred_set: BTreeSet<RoomId> = stars.iter().map(|(id, _)| *id).collect();
        for row in &mut rows {
            let id = RoomId::new(row.id.get());
            let is_family = family_rooms.contains(&id)
                || row
                    .parent
                    .is_some_and(|p| family_rooms.contains(&RoomId::new(p.get())));
            row.can_report = has_ops_target && row.status != ProjectStatus::Archived && !is_family;
            let Some(meta) = snapshot.metas.get(&id) else {
                continue;
            };
            row.space = Some(meta.space.get());
            row.visibility = Some(meta.visibility.as_str().to_owned());
            row.kind = Some(meta.lifetime.as_str().to_owned());
            row.starred = Some(starred_set.contains(&id));
            row.agents = Some(scope_agents(
                &snapshot.roster(id),
                &names,
                &snapshot.agents,
                &space_names,
                meta.lead_agent_id.as_ref(),
            ));
            let external: Vec<_> = snapshot.external_of(id).map(external_to_api).collect();
            row.external_connections = (!external.is_empty()).then_some(external);
        }
        let starred = stars.into_iter().map(|(id, _)| room_to_api(id)).collect();
        let external = snapshot.external.iter().map(external_to_api).collect();
        Ok((rows, Some(starred), Some(external)))
    }

    /// Sign-in as the state shows it: the mode and the signed-in devices.
    ///
    /// # Errors
    ///
    /// [`StateError::Devices`] when the devices can't be read.
    pub async fn auth_info(&self) -> Result<api::auth::AuthInfo, StateError> {
        let devices = self.auth.devices().await?;
        Ok(api::auth::AuthInfo {
            mode: self.auth_mode.to_api(),
            // opensecond binds no outside identity: a server with a signed-in device is in use.
            bound: !devices.is_empty(),
            devices: devices
                .into_iter()
                .map(|device| api::auth::Device {
                    id: device_to_api(device.id),
                    name: Some(device.name),
                    model: Some(device.model),
                    created: Some(timestamp_to_api(device.created_at)),
                    seen: Some(timestamp_to_api(whole_minutes(
                        device.seen_at,
                        SEEN_MINUTES,
                    ))),
                })
                .collect(),
        })
    }
}

/// The last whole `minutes` minutes at or before `at`.
///
/// What only says how long ago something was (an age label, when a device was last seen) is
/// given as of these, so it all turns over together: each at its own second, a poll of an idle
/// server would find a new state nearly every time and download it all again.
pub(crate) fn whole_minutes(at: jiff::Timestamp, minutes: i64) -> jiff::Timestamp {
    let second = at.as_second();
    jiff::Timestamp::from_second(second - second.rem_euclid(minutes * 60)).unwrap_or(at)
}

/// Keeps, of every task thread (newest first), the state's tasks' own, the unread ones and the
/// newest [`THREADS_KEPT`].
#[cfg(test)]
fn keep_threads(threads: &mut Vec<api::task_thread::AnchorThread>, issues: &[api::tasks::Issue]) {
    let listed: BTreeSet<_> = issues.iter().map(|issue| issue.id).collect();
    let mut place = 0;
    threads.retain(|thread| {
        place += 1;
        place <= THREADS_KEPT || thread.unread > 0 || listed.contains(&thread.task)
    });
}

/// Leaves out of `state` what a phone reads elsewhere, words itself or doesn't show, so it is
/// small and its tag changes only when something happened: each area's findings (their counts
/// stay), the briefs of the assistant's tasks (`GET /api/tasks/{id}` has them), the age labels
/// (every line has its `at`) and the sources' freshness.
pub fn slim(state: &mut State) {
    for area in &mut state.areas {
        area.findings.unlanded.clear();
    }
    for issue in &mut state.issues {
        if issue.owner == Owner::Assistant.as_str() {
            issue.body = None;
        }
    }
    for message in &mut state.chat {
        message.time.clear();
    }
    for line in &mut state.did {
        line.time.clear();
    }
    state.awareness.clear();
}

fn snapshot_pins(snapshot: &opensecond_db::Snapshot) -> Vec<api::chat::PinnedMessage> {
    snapshot
        .pinned
        .iter()
        .map(|entry| crate::services::chat::pinned_message(entry, &snapshot.files))
        .collect()
}

/// Updates `AgentRow::last_active_at` to the latest of each agent's DM room `last_at` and the
/// latest `updated` / thread `last_at` of issues assigned to that agent.
fn populate_agent_last_active_at_state(
    agents: &mut [api::agents::AgentRow],
    rows: &[RoomRow],
    issues: &[api::tasks::Issue],
    task_threads: &[api::task_thread::AnchorThread],
    name_to_id: &BTreeMap<String, String>,
) {
    let room_last_at: BTreeMap<i64, api::time::Timestamp> = rows
        .iter()
        .filter_map(|r| r.last_at.as_ref().map(|ts| (r.id.get(), ts.clone())))
        .collect();
    let thread_last_by_task: BTreeMap<i64, api::time::Timestamp> = task_threads
        .iter()
        .filter_map(|t| t.last_at.as_ref().map(|ts| (t.task.get(), ts.clone())))
        .collect();
    let mut latest_by_agent: BTreeMap<String, api::time::Timestamp> = BTreeMap::new();
    let bump = |map: &mut BTreeMap<String, api::time::Timestamp>,
                agent_id: &str,
                ts: &api::time::Timestamp| {
        if let Some(existing) = map.get_mut(agent_id) {
            if ts > existing {
                existing.clone_from(ts);
            }
        } else {
            map.insert(agent_id.to_owned(), ts.clone());
        }
    };
    for issue in issues {
        let Some(agent_id) =
            crate::services::executions::resolve_agent_id(issue.agent.as_deref(), name_to_id)
        else {
            continue;
        };
        bump(&mut latest_by_agent, agent_id, &issue.updated);
        if let Some(thread_room) = issue.thread_room
            && let Some(ts) = room_last_at.get(&thread_room.get())
        {
            bump(&mut latest_by_agent, agent_id, ts);
        }
        if let Some(ts) = thread_last_by_task.get(&issue.id.get()) {
            bump(&mut latest_by_agent, agent_id, ts);
        }
    }
    for agent in agents {
        let mut best = agent.last_active_at.clone();
        if let Some(dm_id) = agent.dm_room_id.or(agent.room)
            && let Some(ts) = room_last_at.get(&dm_id.get())
            && best.as_ref().is_none_or(|cur| ts > cur)
        {
            best = Some(ts.clone());
        }
        if let Some(ts) = latest_by_agent.get(agent.id.as_str())
            && best.as_ref().is_none_or(|cur| ts > cur)
        {
            best = Some(ts.clone());
        }
        agent.last_active_at = best;
    }
}

/// Main first, then the rooms most recently talked in, then the rooms with nothing said by name.
fn sort_rooms(rows: &mut [RoomRow]) {
    rows.sort_by(|a, b| {
        b.is_main()
            .cmp(&a.is_main())
            .then_with(|| b.last_at.cmp(&a.last_at))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Whose stars the state shows: the owner's (one person per server for now).
pub(crate) const STAR_USER: &str = opensecond_core::scope::OWNER_USER;

pub(crate) fn agent_mode_to_api(mode: opensecond_core::scope::AgentMode) -> api::scopes::AgentMode {
    match mode {
        opensecond_core::scope::AgentMode::Active => api::scopes::AgentMode::Active,
        opensecond_core::scope::AgentMode::Listen => api::scopes::AgentMode::Listen,
        opensecond_core::scope::AgentMode::Mention => api::scopes::AgentMode::Mention,
    }
}

/// A roster on the wire.
pub(crate) fn scope_agents(
    roster: &[opensecond_core::scope::RosterEntry],
    names: &BTreeMap<opensecond_core::agents::AgentId, String>,
    agents: &BTreeMap<opensecond_core::agents::AgentId, opensecond_core::agents::Agent>,
    space_names: &BTreeMap<opensecond_core::SpaceId, String>,
    lead_agent_id: Option<&opensecond_core::agents::AgentId>,
) -> Vec<api::scopes::ScopeAgent> {
    roster
        .iter()
        .map(|entry| {
            let record = agents.get(&entry.agent);
            api::scopes::ScopeAgent {
                agent: entry.agent.as_str().to_owned(),
                name: names.get(&entry.agent).cloned(),
                mode: entry.mode.as_str().to_owned(),
                is_lead: lead_agent_id.map(|lead| lead == &entry.agent),
                lane_policy: entry.lane_policy.as_str().to_owned(),
                role: entry.role.as_str().to_owned(),
                home_space: record.map(|a| a.home_space.get()),
                principal_kind: record.map(|a| {
                    crate::services::agents::wire::principal_kind_to_api(a.principal_kind)
                }),
                share_past_messages: Some(entry.share_past_messages),
                is_guest: Some(entry.role.is_guest()),
                home_space_name: record.and_then(|a| space_names.get(&a.home_space).cloned()),
                joined_at: Some(timestamp_to_api(entry.added_at)),
            }
        })
        .collect()
}

/// An external connection on the wire.
pub(crate) fn external_to_api(
    connection: &opensecond_core::scope::ExternalConnection,
) -> api::scopes::ExternalConnection {
    api::scopes::ExternalConnection {
        id: connection.id,
        room: room_to_api(connection.scope),
        address: connection.address.clone(),
        name: connection.name.clone(),
        role: connection.role.as_str().to_owned(),
        created_at: timestamp_to_api(connection.created_at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, name: &str, last_at: Option<&str>) -> RoomRow {
        RoomRow {
            id: api::ids::RoomId::new(id),
            name: name.to_owned(),
            project: None,
            goal: None,
            active: true,
            status: ProjectStatus::Active,
            paused_until: None,
            unread: 0,
            needs: 0,
            ask: None,
            ask_id: None,
            busy: false,
            doing: None,
            working: Vec::new(),
            last: None,
            last_at: last_at.map(api::time::Timestamp::from),
            last_mine: false,
            last_id: None,
            parent: None,
            task: None,
            anchor: None,
            notifications: None,
            space: None,
            visibility: None,
            kind: None,
            starred: None,
            agents: None,
            external_connections: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
            can_report: false,
            assigned_agent_id: None,
            provider_driver: None,
            project_name: None,
            device_name: None,
            device_online: None,
            device_last_seen: None,
            device_is_cloud: false,
            branch: None,
            worktree: false,
            diff_added: None,
            diff_removed: None,
            diff_files: None,
            pr_number: None,
            pr_state: None,
            settled: false,
        }
    }

    #[test]
    fn ages_turn_over_together_on_the_whole_minutes() {
        let at = |text: &str| text.parse::<jiff::Timestamp>().unwrap();
        for second in ["00", "31", "59.999"] {
            let then = at(&format!("2026-11-24T10:07:{second}Z"));
            assert_eq!(whole_minutes(then, 1), at("2026-11-24T10:07:00Z"));
            assert_eq!(whole_minutes(then, 10), at("2026-11-24T10:00:00Z"));
        }
        assert_eq!(
            whole_minutes(at("1969-12-31T23:59:30Z"), 1),
            at("1969-12-31T23:59:00Z")
        );
    }

    #[test]
    fn of_the_old_threads_the_newest_and_the_unread_are_kept() {
        let thread = |n: i64, unread: u32| api::task_thread::AnchorThread {
            room: api::ids::RoomId::new(n),
            task: api::ids::TaskId::new(n),
            key: format!("T-{n}"),
            title: format!("Task {n}"),
            status: api::tasks::TaskStatus::Done,
            live: None,
            plan_done: None,
            plan_total: None,
            replies: 0,
            unread,
            last_at: None,
            thread_group: None,
            surface: None,
            status_summary: None,
            thread_status: None,
            execution_activity: None,
            phase: None,
        };
        let mut threads: Vec<_> = (1..=1_000)
            .rev()
            .map(|n| thread(n, u32::from(n == 7)))
            .collect();
        keep_threads(&mut threads, &[]);
        assert_eq!(threads.len(), THREADS_KEPT + 1);
        assert_eq!(threads[0].task.get(), 1_000);
        assert_eq!(threads.last().unwrap().task.get(), 7);
    }

    #[test]
    fn main_first_then_by_last_activity_then_by_name() {
        let mut rows = [
            row(4, "Room 4", None),
            row(2, "Room 2", Some("2026-11-24T10:00:00.000Z")),
            row(3, "Room 3", Some("2026-11-24T11:00:00.000Z")),
            row(5, "Atrium", None),
            row(1, "Main", None),
        ];
        sort_rooms(&mut rows);
        let ids: Vec<i64> = rows.iter().map(|r| r.id.get()).collect();
        assert_eq!(ids, [1, 3, 2, 5, 4]);
    }

    #[derive(Debug)]
    struct TestStateContributor {
        id: &'static str,
        fingerprint: u64,
        mark_voice: bool,
    }

    impl PluginStateContributor for TestStateContributor {
        fn id(&self) -> &str {
            self.id
        }

        fn runtime_fingerprint(&self, _now: jiff::Timestamp) -> u64 {
            self.fingerprint
        }

        fn apply<'a>(
            &'a self,
            ctx: PluginStateContext,
            state: &'a mut State,
        ) -> futures_util::future::BoxFuture<'a, Result<(), StateError>> {
            let mark_voice = self.mark_voice;
            Box::pin(async move {
                if mark_voice {
                    state.voice = ctx.slim;
                }
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn plugin_state_registry_orders_fingerprints_and_applies() {
        let registry = PluginStateRegistry::new();
        assert!(registry.is_empty());
        registry.register(Arc::new(TestStateContributor {
            id: "alpha",
            fingerprint: 7,
            mark_voice: false,
        }));
        registry.register(Arc::new(TestStateContributor {
            id: "beta",
            fingerprint: 42,
            mark_voice: true,
        }));
        assert_eq!(registry.len(), 2);
        assert_eq!(registry.ids(), vec!["alpha", "beta"]);

        let now = "2026-11-24T10:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let fp1 = registry.runtime_fingerprint(now);
        let fp2 = registry.runtime_fingerprint(now);
        assert_eq!(fp1, fp2);

        let mut state: State = serde_json::from_value(serde_json::json!({
            "room": 1,
            "rooms": [],
            "on": true,
            "busy": false,
            "live": null,
            "unread": false,
            "pending": 0,
            "chat": [],
            "earlier": false
        }))
        .unwrap();
        assert!(!state.voice);
        registry
            .apply_all(
                PluginStateContext {
                    room: RoomId::MAIN,
                    now,
                    slim: true,
                },
                &mut state,
            )
            .await
            .unwrap();
        assert!(state.voice);
    }
}
