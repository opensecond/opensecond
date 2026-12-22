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
    DbError, LogStore, MessageBlockStore, MessageProposalStore, MessageRefStore, MessageTraceStore,
    RoomLine, RoomStore, SnapshotStore, SuggestedReplyStore,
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
const SEEN_MINUTES: i64 = 10;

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
    /// `theme`: the theme choice.
    pub theme: ThemeService,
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
    /// `working` and `agentsNow`: the work in flight, and the agents running now.
    pub workers: crate::services::workers::WorkerService,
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
}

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
        }
    }

    /// The same service, saying in the state's `push` whether `push` can push.
    #[must_use]
    pub fn with_push(mut self, push: PushService) -> Self {
        self.push = Some(push);
        self
    }

    /// The room `asked` for, when it exists; Main otherwise (the contract has no error for an
    /// unknown room).
    ///
    /// # Errors
    ///
    /// [`StateError::Database`].
    pub async fn resolve(&self, asked: Option<RoomId>) -> Result<RoomId, StateError> {
        match asked {
            Some(room) if self.rooms.get(room).await?.is_some() => Ok(room),
            _ => Ok(RoomId::MAIN),
        }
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
        let mut state = self.state(room).await?;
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

    async fn plan_state(&self) -> Result<crate::services::tasks::PlanState, StateError> {
        self.sections
            .tasks
            .plan_state()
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
        Box::pin(self.build(room)).await
    }

    /// [`Self::state`]'s work.
    #[expect(
        clippy::too_many_lines,
        reason = "every section of the state, read in one place in the order it is written"
    )]
    async fn build(&self, room: RoomId) -> Result<State, StateError> {
        let now = self.clock.now();
        let labelled_at = whole_minutes(now, 1);
        let (snapshot, mut chat) = self.load_chat(room, labelled_at).await?;
        let unread = snapshot.current_unread > 0;
        let live = self.live.now(room);
        let threads = self.sections.threads.recent().await?;
        let followed = self.sections.threads.followed().await?;
        let running = self.sections.threads.running(room).await?;
        let mut plan = self.plan_state().await?;
        let mut agents = self.sections.agents.state_rows().await?;
        let supervision_tree = crate::services::executions::build_agent_tree(&agents);
        let name_to_id: BTreeMap<String, String> = agents
            .iter()
            .filter(|agent| !agent.id.is_main())
            .map(|agent| (agent.name.clone(), agent.id.as_str().to_owned()))
            .collect();
        for issue in &mut plan.issues {
            crate::services::executions::apply_issue_projection(
                &supervision_tree,
                &name_to_id,
                issue,
                now,
            );
        }
        let (thread, mut task_threads, rows) = self
            .load_thread_rows(room, &snapshot, &plan, &mut chat, now)
            .await?;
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
        let working = self.sections.workers.working(&plan.issues, &threads);
        let (approvals, needs, task_views) =
            self.needs_and_views(now, &working, &plan.issues).await?;
        let (sessions, my_sessions, executions) =
            Box::pin(self.load_sessions(&plan.issues, &supervision_tree, &name_to_id, now)).await?;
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
        let (node_card, node_links, queued, busy_send_mode) = self.load_room_extras(room).await?;
        let room_context = self.sections.room_context.get(room).await?;
        let show_context_indicator = self.sections.room_context.show_indicator().await?;
        let live_busy =
            live.is_some() || !queued.is_empty() || thread.as_ref().is_some_and(|t| t.running);
        let (rows, starred, external_connections) = self.with_scopes(rows).await?;
        Ok(State {
            room: room_to_api(room),
            rooms: rows,
            starred,
            external_connections,
            on: self.sections.wake.is_on().await?,
            busy: live_busy,
            live,
            unread,
            pending: u32::try_from(self.sections.wake.pending().await?).unwrap_or(u32::MAX),
            chat,
            earlier: snapshot.earlier,
            issues: plan.issues,
            working,
            agents_now: self.sections.workers.agents_now().await?,
            executions,
            sessions,
            today: plan.today,
            today_spaces: plan.today_spaces,
            projects: plan.projects,
            goals: plan.goals,
            theme: Some(
                self.sections
                    .theme
                    .choice()
                    .await
                    .map_err(StateError::section)?,
            ),
            ember_name: Some(self.sections.ember_name.name().await?),
            room_target: Some(self.sections.room_targets.badge(room).await?),
            ui: Some(self.sections.display.ui().await?),
            account: Some(self.sections.accounts.state_account().await?),
            room_notifications: snapshot
                .notifications
                .get(&room)
                .filter(|prefs| !prefs.is_default())
                .map(prefs_to_api),
            auth: Some(self.auth_info().await?),
            push: self.push_ready().await,
            builds: Some(self.sections.builds.latest().await?),
            threads,
            followed,
            t3_running: running,
            loops: self.sections.plan.loops().await?,
            todos: plan.todos,
            week_start: plan.week_start,
            focus: self.sections.plan.focus().await?,
            areas: plan.areas,
            report: plan.report,
            tasks: self.sections.plan.jobs().await?,
            checkins: self.sections.wake.checkins().await?,
            watches: self.sections.wake.watches().await?,
            did: self.did(labelled_at).await?,
            awareness: self.sections.awareness.sources(now).await?,
            context_at: self.sections.context.context_at().await?,
            my_sessions,
            machines: self.machine_errors(),
            accounts: self.sections.accounts.all().await?,
            usage: self.sections.accounts.usage_card().await?,
            assistant_account: Some(self.sections.accounts.assistant().await?),
            voice: self.sections.voice.ready().await,
            last_call: self
                .sections
                .voice
                .last_call()
                .await
                .map_err(StateError::section)?,
            recording: self
                .sections
                .calls
                .recording()
                .await
                .map_err(StateError::section)?,
            health_at: self.sections.health_data.health_at().await?,
            health: Some(self.health_now().await?),
            screentime_at: self.sections.health_data.screentime_at().await?,
            browser: Some(self.sections.browser.summary().await),
            chrome: self
                .sections
                .browser
                .chrome()
                .summary()
                .await
                .map_err(StateError::section)?,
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
            cloud_vms: self
                .sections
                .cloud_vm
                .state_summary()
                .await
                .map_err(StateError::section)?,
            live_screen: self.sections.live_screen.state_summary().await,
            api_version: api::compat::API_VERSION,
            min_api_version: api::compat::MIN_CLIENT_API_VERSION,
            features: api::compat::features(),
        })
    }

    /// The runners' sessions (`sessions`, `mySessions`) and the work going on as one list
    /// (`executions`, ADR 0044) over them and `issues`.
    async fn load_sessions(
        &self,
        issues: &[api::tasks::Issue],
        supervision_tree: &opensecond_core::supervise::SupervisionTree,
        name_to_id: &BTreeMap<String, String>,
        now: jiff::Timestamp,
    ) -> Result<
        (
            Vec<api::work::RunnerSession>,
            Vec<api::work::RunnerSession>,
            Vec<api::execution::Execution>,
        ),
        StateError,
    > {
        let sessions = self.sections.runners.state_sessions().await?;
        let my_sessions = self.sections.runners.my_sessions().await?;
        let executions = crate::services::executions::executions_with_tree(
            issues,
            sessions.iter().chain(&my_sessions),
            &self.rooms.list().await?,
            supervision_tree,
            name_to_id,
            now,
        );
        Ok((sessions, my_sessions, executions))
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
        crate::services::refs::fill(&self.sections.refs, &mut chat).await?;
        crate::services::traces::fill(&self.sections.traces, &mut chat).await?;
        crate::services::proposals::fill(&self.sections.proposals, &mut chat).await?;
        crate::services::suggested_replies::fill(&self.sections.suggested_replies, &mut chat)
            .await?;
        crate::services::message_blocks::fill(&self.sections.blocks, &mut chat).await?;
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
        snapshot: &opensecond_db::Snapshot,
        plan: &crate::services::tasks::PlanState,
        chat: &mut [api::chat::ChatMessage],
        now: jiff::Timestamp,
    ) -> Result<
        (
            Option<api::task_thread::ThreadMeta>,
            Vec<api::task_thread::AnchorThread>,
            Vec<RoomRow>,
        ),
        DbError,
    > {
        self.sections
            .task_threads
            .fill_anchors(chat, &plan.issues)
            .await?;
        let thread = self.sections.task_threads.thread_meta(room).await?;
        let mut task_threads = self
            .sections
            .task_threads
            .all_anchor_threads(&plan.issues)
            .await?;
        keep_threads(&mut task_threads, &plan.issues);
        let rollups = self.sections.task_threads.unread_rollup_by_root().await?;
        let mut rows = self.room_rows(snapshot, plan, now);
        for row in &mut rows {
            if let Some(&extra) = rollups.get(&crate::convert::room_from_api(row.id)) {
                row.unread = row.unread.saturating_add(extra);
            }
        }
        Ok((thread, task_threads, rows))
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

    /// Every room's line for the switcher, in its order, with its project and its asks from
    /// the board `plan`.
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
        }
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
        let snapshot = scopes.snapshot().await?;
        let stars = scopes.store().stars(STAR_USER).await?;
        let names = scopes.agent_names().await?;
        for row in &mut rows {
            let id = RoomId::new(row.id.get());
            let Some(meta) = snapshot.metas.get(&id) else {
                continue;
            };
            row.space = Some(meta.space.get());
            row.visibility = Some(meta.visibility.as_str().to_owned());
            row.kind = Some(meta.lifetime.as_str().to_owned());
            row.starred = Some(stars.iter().any(|(starred, _)| *starred == id));
            row.agents = Some(scope_agents(&snapshot.roster(id), &names, &snapshot.agents));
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

/// A roster on the wire.
pub(crate) fn scope_agents(
    roster: &[opensecond_core::scope::RosterEntry],
    names: &BTreeMap<opensecond_core::agents::AgentId, String>,
    agents: &BTreeMap<opensecond_core::agents::AgentId, opensecond_core::agents::Agent>,
) -> Vec<api::scopes::ScopeAgent> {
    roster
        .iter()
        .map(|entry| {
            let record = agents.get(&entry.agent);
            api::scopes::ScopeAgent {
                agent: entry.agent.as_str().to_owned(),
                name: names.get(&entry.agent).cloned(),
                mode: entry.mode.as_str().to_owned(),
                lane_policy: entry.lane_policy.as_str().to_owned(),
                role: entry.role.as_str().to_owned(),
                home_space: record.map(|a| a.home_space.get()),
                principal_kind: record.map(|a| {
                    crate::services::agents::wire::principal_kind_to_api(a.principal_kind)
                }),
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
}
