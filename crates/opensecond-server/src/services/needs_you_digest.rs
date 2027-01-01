//! Periodic Needs You urgency nudge & 1-hour `#general` digest rollup service.
//!
//! - Sends at most one follow-up reminder at 30 minutes for unresolved `Now`-tier items.
//! - Posts one calm channel digest rollup card on the hour only when at least one Needs You item
//!   is waiting (zero noise when empty).
//! - Persists small JSON state inside [`SettingStore`] so restarts preserve cooldowns and never
//!   require a schema migration.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use opensecond_api::approvals::ApprovalState;
use opensecond_api::chat::MessageBlock;
use opensecond_api::needs_you::{
    NeedsYouDigestBlock, NeedsYouDigestItem, UrgencyTier as ApiUrgencyTier,
};
use opensecond_api::tasks::{Issue, TaskStatus};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::needs_you::{
    AskUrgencyInput, DigestItem, EXPIRING_SOON_WINDOW, NotificationPlan, UrgencyTier,
    apply_stale_age_downgrade, build_digest_rollup, classify_ask_urgency,
    effective_approval_urgency, has_live_imminent_hard_deadline, initial_notification_plan,
    is_system_start_failure_ask, named_task_key, prepare_digest_items, should_post_digest,
    should_send_nudge,
};
use opensecond_core::task::{Owner, Status, TaskId};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    DbError, MessageBlockStore, MessageStore, RoomStore, SettingKey, SettingStore,
};
use tokio_util::sync::CancellationToken;

use crate::app::AppState;
use crate::convert::{room_to_api, task_to_api, timestamp_to_api};
use crate::services::approvals::ApprovalService;
use crate::services::live::LiveHub;
use crate::services::push::PushService;
use crate::services::tasks::TaskService;

/// Default tick interval for checking 30-minute nudges and hourly digests.
pub const DIGEST_TICK: Duration = Duration::from_mins(1);

const LAST_POSTED_KEY: SettingKey<String> = SettingKey::new("needs_you.digest.last_posted_at");
const NUDGED_KEY: SettingKey<BTreeMap<String, u8>> = SettingKey::new("needs_you.nudged");

/// Summary of one [`NeedsYouDigestService::tick`] pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DigestTickReport {
    /// Number of 30-minute `Now` nudges sent.
    pub nudges_sent: usize,
    /// Whether a 1-hour digest rollup card was posted.
    pub digest_posted: bool,
}

/// Evaluates Needs You 30-minute `Now` nudges and 1-hour `#general` rollup cards.
#[derive(Clone)]
pub struct NeedsYouDigestService {
    tasks: TaskService,
    approvals: ApprovalService,
    push: PushService,
    live: LiveHub,
    messages: MessageStore,
    blocks: MessageBlockStore,
    rooms: RoomStore,
    settings: SettingStore,
    plugin_states: crate::plugins::PluginStateRegistry,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for NeedsYouDigestService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NeedsYouDigestService")
            .finish_non_exhaustive()
    }
}

impl NeedsYouDigestService {
    /// Constructs a digest service reusing existing services from `state`.
    #[must_use]
    pub fn from_state(state: &AppState) -> Self {
        Self {
            tasks: state.tasks().clone(),
            approvals: state.approvals().clone(),
            push: state.push().clone(),
            live: state.live().clone(),
            messages: state.messages().clone(),
            blocks: state.tasks().message_blocks().clone(),
            rooms: state.rooms().store().clone(),
            settings: state.tasks().settings().clone(),
            plugin_states: state.plugins().state_registry().clone(),
            clock: state.tasks().clock_arc(),
        }
    }

    /// Overrides the clock (used by deterministic tests with [`opensecond_core::ManualClock`]).
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Runs one nudge + hourly rollup evaluation pass.
    ///
    /// # Errors
    ///
    /// Returns [`DbError`] if reading or writing digest state fails.
    #[expect(
        clippy::too_many_lines,
        reason = "coordinates 30-minute nudges and hourly digest posting with persisted state"
    )]
    pub async fn tick(&self) -> Result<DigestTickReport, DbError> {
        let now = self.clock.now();
        let items = prepare_digest_items(&self.collect_items(now).await, now);
        let mut nudged: BTreeMap<String, u8> =
            self.settings.get(&NUDGED_KEY).await?.unwrap_or_default();
        let active_keys: BTreeSet<&str> = items.iter().map(|i| i.key.as_str()).collect();
        let prev_len = nudged.len();
        nudged.retain(|k, _| active_keys.contains(k.as_str()));
        let mut dirty = nudged.len() != prev_len;
        let mut report = DigestTickReport::default();

        for item in &items {
            let sent = nudged.get(&item.key).copied().unwrap_or(0);
            if should_send_nudge(item.urgency, item.waiting_since, sent, now)
                && let NotificationPlan::UrgentPush {
                    priority,
                    sound,
                    summary,
                    ..
                } = initial_notification_plan(
                    item.urgency,
                    &item.agent_name,
                    item.ask_kind.as_deref(),
                )
            {
                let room = item.room_id.unwrap_or(RoomId::MAIN);
                let reminder_body = format!("Reminder: {}", item.title);
                self.push
                    .notify_needs_you(room, &summary, &reminder_body, priority, sound)
                    .await;
                nudged.insert(item.key.clone(), sent.saturating_add(1));
                report.nudges_sent += 1;
                dirty = true;
            }
        }
        if dirty {
            self.settings.set(&NUDGED_KEY, &nudged).await?;
        }

        let last_posted_at = self
            .settings
            .get(&LAST_POSTED_KEY)
            .await?
            .and_then(|raw| raw.parse::<Timestamp>().ok());
        if should_post_digest(&items, last_posted_at, now)
            && let Some(rollup) = build_digest_rollup(&items, now)
        {
            let target_room = self.digest_room().await?;
            let msg = self
                .messages
                .append_attributed(
                    NewMessage {
                        room: target_room,
                        author: Author::Assistant,
                        text: rollup.markdown,
                        reply_to: None,
                    },
                    Some(&opensecond_core::agents::AgentId::MAIN),
                    0,
                    None,
                    now,
                )
                .await?;
            let block = MessageBlock::NeedsYouDigest(Box::new(NeedsYouDigestBlock {
                title: rollup.header,
                generated_at: timestamp_to_api(now),
                items: rollup
                    .items
                    .into_iter()
                    .map(|row| NeedsYouDigestItem {
                        key: row.key,
                        urgency: urgency_to_api(row.urgency),
                        agent_name: row.agent_name,
                        title: row.title,
                        waiting_since: timestamp_to_api(row.waiting_since),
                        waiting_label: row.waiting_label,
                        task_id: row.task_id.map(task_to_api),
                        approval_id: row
                            .approval_id
                            .map(|id| opensecond_api::ids::ApprovalId::new(id.get())),
                        room_id: row.room_id.map(room_to_api),
                        action_label: row.action_label,
                    })
                    .collect(),
            }));
            if let Err(error) = crate::services::message_blocks::keep(
                &self.blocks,
                msg.id,
                std::slice::from_ref(&block),
                now,
            )
            .await
            {
                tracing::warn!(%error, "needs-you digest block could not be saved");
            }
            let chat_msg =
                crate::services::runners::chat_message_from_stored(&msg, now, vec![block]);
            self.live.push_message(target_room, None, chat_msg);
            self.settings
                .set(&LAST_POSTED_KEY, &now.to_string())
                .await?;
            report.digest_posted = true;
        }
        Ok(report)
    }

    /// Runs [`Self::tick`] every `every` until `stop` is cancelled.
    pub async fn keep_ticking(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            if let Err(error) = self.tick().await {
                tracing::warn!(%error, "needs-you digest tick failed");
            }
        }
    }

    async fn digest_room(&self) -> Result<RoomId, DbError> {
        let rooms = self.rooms.list().await?;
        Ok(rooms
            .into_iter()
            .find(|r| {
                r.task.is_none()
                    && r.archived_at.is_none()
                    && matches!(
                        r.name.trim().to_ascii_lowercase().as_str(),
                        "general" | "#general"
                    )
            })
            .map_or(RoomId::MAIN, |r| r.id))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "gathers pending owner approvals and waiting owner tasks into one digest list"
    )]
    async fn collect_items(&self, now: Timestamp) -> Vec<DigestItem> {
        let mut items = Vec::new();
        let zone = self.tasks.zone().clone();
        let today = now.to_zoned_datetime(zone.clone()).date();
        let plan_issues: Vec<Issue> = self
            .tasks
            .plan_state_for(true)
            .await
            .map_or_default(|plan| plan.issues);
        let issue_status_by_id: BTreeMap<i64, TaskStatus> = plan_issues
            .iter()
            .map(|issue| (issue.id.get(), issue.status.clone()))
            .collect();
        if let Ok(approvals) = self.approvals.pending().await {
            for approval in approvals {
                if approval.state != ApprovalState::Pending || !approval.waits_on_owner {
                    continue;
                }
                let expires_at = approval
                    .expires_at
                    .as_ref()
                    .and_then(|t| t.as_str().parse::<Timestamp>().ok());
                if expires_at.is_some_and(|exp| exp <= now) {
                    continue;
                }
                if let Some(tid) = approval.task {
                    let core_tid = TaskId::new(tid.get());
                    let closed = match issue_status_by_id.get(&tid.get()) {
                        Some(status) => matches!(status, TaskStatus::Done | TaskStatus::Canceled),
                        None => matches!(
                            self.tasks.status_of(core_tid).await.ok().flatten(),
                            Some(Status::Done | Status::Canceled)
                        ),
                    };
                    if closed {
                        continue;
                    }
                }
                let kind = opensecond_core::approvals::ActionKind::parse(approval.kind.as_str())
                    .unwrap_or(opensecond_core::approvals::ActionKind::Other);
                let waiting_since = approval
                    .created_at
                    .as_str()
                    .parse::<Timestamp>()
                    .unwrap_or(now);
                let urgency = effective_approval_urgency(
                    kind,
                    waiting_since,
                    expires_at,
                    approval.amount_cents,
                    now,
                );
                let room_id = match approval.task {
                    Some(tid) => self.tasks.alert_room(TaskId::new(tid.get())).await.ok(),
                    None => Some(RoomId::MAIN),
                };
                items.push(DigestItem {
                    key: format!("approval:{}", approval.id.get()),
                    urgency,
                    agent_name: approval
                        .agent_name
                        .unwrap_or_else(|| approval.agent.as_str().to_owned()),
                    title: approval.summary,
                    waiting_since,
                    task_id: approval.task.map(|t| TaskId::new(t.get())),
                    approval_id: Some(opensecond_core::ApprovalId::new(approval.id.get())),
                    room_id,
                    action_label: "Review".to_owned(),
                    ask_kind: Some("approve".to_owned()),
                    deadline: expires_at,
                    has_live_imminent_hard_deadline: expires_at.is_some_and(|exp| {
                        exp > now && exp.duration_since(now) <= EXPIRING_SOON_WINDOW
                    }),
                });
            }
        }
        let default_agent_name = crate::services::ember_name::custom_name(&self.settings)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| "Assistant".to_owned());
        for issue in &plan_issues {
            if issue.status != TaskStatus::Waiting
                || issue.kind.as_deref() == Some("finding")
                || (issue.agent.is_some() && issue.decision.is_none())
                || is_system_start_failure_ask(
                    issue.action.as_deref(),
                    issue.decision.as_ref().and_then(|d| d.context.as_deref()),
                )
            {
                continue;
            }
            match crate::services::tasks::ask_of(issue, &plan_issues) {
                None => continue,
                Some(target) if target.id != issue.id => continue,
                Some(_) => {}
            }
            if issue.decision.is_none()
                && let Some(named_id) = issue.action.as_deref().and_then(named_task_key)
                && named_id != issue.id.get()
                && !issue_status_by_id.contains_key(&named_id)
                && self
                    .tasks
                    .status_of(TaskId::new(named_id))
                    .await
                    .ok()
                    .flatten()
                    != Some(Status::Waiting)
            {
                continue;
            }
            let paused = issue
                .live
                .as_ref()
                .is_some_and(|l| l.state == opensecond_api::task_live::LiveState::Parked);
            let decide_by_days = issue
                .decide_by
                .as_ref()
                .or(issue.deadline.as_ref())
                .and_then(|d| d.as_str().get(..10)?.parse::<jiff::civil::Date>().ok())
                .map(|d| i64::from((d - today).get_days()));
            let waiting_since = issue
                .decision
                .as_ref()
                .and_then(|d| d.asked.as_ref())
                .or(Some(&issue.updated))
                .and_then(|t| t.as_str().parse::<Timestamp>().ok())
                .unwrap_or(now);
            let waiting_age = Some(now.duration_since(waiting_since));
            let hard_deadline = issue.hard_deadline || issue.hard;
            let base_urgency = issue
                .decision
                .as_ref()
                .and_then(|d| d.urgency.as_ref())
                .and_then(|u| UrgencyTier::parse(u.as_str()))
                .unwrap_or_else(|| {
                    classify_ask_urgency(AskUrgencyInput {
                        kind: issue
                            .decision
                            .as_ref()
                            .and_then(|d| d.kind.as_ref())
                            .map(opensecond_api::tasks::AskKind::as_str),
                        priority: issue.priority,
                        hard_deadline,
                        decide_by_days,
                        blocks_active_work: issue.owner == Owner::Assistant.as_str(),
                        paused,
                        waiting_age,
                    })
                });
            let urgency =
                apply_stale_age_downgrade(base_urgency, waiting_age, hard_deadline, decide_by_days);
            let explicit_deadline = issue
                .deadline
                .as_ref()
                .or_else(|| hard_deadline.then_some(issue.decide_by.as_ref()).flatten())
                .and_then(|d| d.as_str().get(..10)?.parse::<jiff::civil::Date>().ok())
                .and_then(|d| zone.to_timestamp(d.at(23, 59, 59, 0)).ok());
            let title = issue
                .action
                .clone()
                .or_else(|| issue.decision.as_ref().map(|d| d.question.clone()))
                .unwrap_or_else(|| issue.title.clone());
            let room_id = issue
                .thread_room
                .or(issue.channel_id)
                .map(|r| RoomId::new(r.get()))
                .or(Some(RoomId::MAIN));
            items.push(DigestItem {
                key: format!("task:{}", issue.id.get()),
                urgency,
                agent_name: issue
                    .agent
                    .clone()
                    .unwrap_or_else(|| default_agent_name.clone()),
                title,
                waiting_since,
                task_id: Some(TaskId::new(issue.id.get())),
                approval_id: None,
                room_id,
                action_label: "Open".to_owned(),
                ask_kind: issue
                    .decision
                    .as_ref()
                    .and_then(|d| d.kind.as_ref())
                    .map(|k| k.as_str().to_owned()),
                deadline: explicit_deadline,
                has_live_imminent_hard_deadline: has_live_imminent_hard_deadline(
                    hard_deadline,
                    decide_by_days,
                ),
            });
        }
        // Append plugin-contributed NeedsYou items via the generic NeedsYouContributor socket.
        for plugin_item in self.plugin_states.collect_needs_you(None).await {
            let waiting_since = plugin_item.updated_at.parse::<Timestamp>().unwrap_or(now);
            let urgency = match plugin_item.urgency.as_str() {
                "critical" | "high" | "now" => UrgencyTier::Now,
                "normal" | "soon" => UrgencyTier::Soon,
                _ => UrgencyTier::Quiet,
            };
            items.push(DigestItem {
                key: format!("plugin:{}:{}", plugin_item.plugin_id, plugin_item.item_id),
                urgency,
                agent_name: plugin_item.plugin_id,
                title: plugin_item.title,
                waiting_since,
                task_id: None,
                approval_id: None,
                room_id: plugin_item.room_id.or(Some(RoomId::MAIN)),
                action_label: "Open".to_owned(),
                ask_kind: None,
                deadline: None,
                has_live_imminent_hard_deadline: false,
            });
        }
        items
    }
}

/// Converts a core [`UrgencyTier`] into its API wire representation.
#[must_use]
pub(crate) fn urgency_to_api(tier: UrgencyTier) -> ApiUrgencyTier {
    ApiUrgencyTier::from(tier.as_str())
}
