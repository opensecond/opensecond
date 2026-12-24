//! Approvals: every OK an agent's outward step needs, for exactly the payload the server hashed,
//! decided once by the approver the agent's policy names, and used once.
//!
//! - A step asks ([`ApprovalService::request`]): its kind is raised by the fixed core when its
//!   words are about money, a credential, a secret or account security; the policy names who
//!   approves; the files are read by the server from the paths given; a payment must fit the
//!   agent's monthly cap. The request is made, or the pending one for the same payload found,
//!   and a new one is routed to its approver (`route`).
//! - A decision counts only as its channel proves it (`decide`): the owner from a signed-in
//!   device, a Slack button under Slack's signature from the approver's own team and user, a
//!   one-time signed link, or the approver's app under their HMAC. An agent's word never does.
//! - A step uses an approval once (`using`), hashed again from the step itself, while the
//!   agent's policy still names the approver who gave it; [`ApprovalService::gate`] is the
//!   same for the guard rails, asking when nothing matches.
//! - Requests expire in the background ([`ApprovalService::keep_expiring`]); every change is
//!   an `approvals` event on the live stream ([`ApprovalEvents`]).

pub mod channels;

mod decide;
mod events;
pub(crate) mod files;
mod route;
mod secrets;
mod using;
mod view;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::approvals::{Approval, ApprovalsEvent};
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::approvals::fixed_core::raise;
use opensecond_core::approvals::{
    ActionKind, ApprovalRequest, Approver, MonthKey, NewApproval, RequestError, RequestState,
    within_cap,
};
use opensecond_core::task::TaskId;
use opensecond_core::{ApprovalId, Clock, RandomSource};
use opensecond_db::{
    AgentStore, AgentStoreError, ApprovalFilter, ApprovalStore, ApprovalStoreError, DbError,
    OverCap, TaskStore,
};
use tokio_util::task::TaskTracker;

use self::channels::{ApprovalDeps, SlackDm, Webhook};
pub use self::decide::{InboundCall, LinkView};
pub use self::events::ApprovalEvents;
use self::files::StepFile;
pub use self::files::{FILE_MAX, FileRefused};
pub use self::route::Delivery;
use self::secrets::SecretFiles;
pub use self::secrets::{LINK_KEY, SecretError};
pub use self::using::{Gate, StepUse, UseOutcome};
use crate::services::agents::scope::{self, AgentRoots, TaskOwner};
use crate::services::agents::wire;
use crate::services::private::PrivatePaths;

/// Why an approval could not be asked for, decided, withdrawn or used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ApprovalError {
    /// There is no such agent.
    #[error("no agent {0}")]
    NoAgent(AgentId),
    /// The agent is disabled: it asks for and uses no approval.
    #[error("agent {0} is disabled")]
    Disabled(AgentId),
    /// There is no such request (or not one of this agent's).
    #[error("no such approval request")]
    NotFound,
    /// A step's file can't be sent.
    #[error(transparent)]
    File(#[from] FileRefused),
    /// The request is not what a request may be.
    #[error(transparent)]
    Invalid(#[from] RequestError),
    /// A payment the agent's monthly cap does not leave room for.
    #[error(transparent)]
    OverCap(#[from] OverCap),
    /// A call that can't be read.
    #[error("{0}")]
    Malformed(&'static str),
    /// A call that doesn't prove where it came from: no signature, a wrong one, a stale one.
    #[error("{0}")]
    Unproven(&'static str),
    /// A decision from someone who is not the request's approver.
    #[error("{0}")]
    NotYours(&'static str),
    /// A decision on a payload hash that isn't the request's.
    #[error("the payload hash is not the request's: the request changed, or was not shown")]
    Mismatch,
    /// The request no longer takes this: decided, withdrawn, used or expired.
    #[error("the request is no longer open: it was decided, withdrawn or used, or has expired")]
    Closed,
    /// A cross-Space guest outward action requires an external guest owner approver.
    #[error(
        "cross-space guest outward actions require a configured external guest owner approver (guest_owner_approver_required)"
    )]
    GuestOwnerRequired,
    /// A signed link that no longer works, or never did.
    #[error("this link has expired or was already used")]
    Gone,
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
    /// A secret could not be read or made.
    #[error(transparent)]
    Secret(#[from] SecretError),
    /// The approvals' store failed otherwise.
    #[error("the approvals' store failed")]
    Store(#[source] ApprovalStoreError),
    /// The agents' store failed otherwise.
    #[error("the agents' store failed")]
    AgentStore(#[source] AgentStoreError),
}

impl From<ApprovalStoreError> for ApprovalError {
    fn from(error: ApprovalStoreError) -> Self {
        match error {
            ApprovalStoreError::Invalid(error) => Self::Invalid(error),
            ApprovalStoreError::NoAgent(agent) => Self::NoAgent(agent),
            ApprovalStoreError::OverCap(over) => Self::OverCap(over),
            ApprovalStoreError::Disabled(agent) => Self::Disabled(agent),
            ApprovalStoreError::Db(error) => Self::Db(error),
            other => Self::Store(other),
        }
    }
}

impl From<AgentStoreError> for ApprovalError {
    fn from(error: AgentStoreError) -> Self {
        match error {
            AgentStoreError::NoAgent(agent) => Self::NoAgent(agent),
            AgentStoreError::Db(error) => Self::Db(error),
            other => Self::AgentStore(other),
        }
    }
}

/// What a step asks approval for, as the agent (or the guard rails) gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepAsk {
    /// The kind of action, before the fixed core reads its words.
    pub kind: ActionKind,
    /// Where it goes.
    pub target: String,
    /// One line of the agent's.
    pub summary: String,
    /// The exact words, if any.
    pub text: Option<String>,
    /// The absolute paths of its files, read by the server.
    pub files: Vec<PathBuf>,
    /// A payment's amount, in cents.
    pub amount_cents: Option<u64>,
    /// The task whose step asks, if one does.
    pub task: Option<TaskId>,
    /// `true` when executed inside a room where the agent participates as a cross-Space guest.
    pub in_guest_room: bool,
}

/// A request asked for: made now or found pending, and how its approver hears of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requested {
    /// The request.
    pub request: ApprovalRequest,
    /// Whether it was made now (not found pending).
    pub made: bool,
    /// How its approver hears of it.
    pub delivery: Delivery,
}

/// What asking for an approval came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// Nobody approves this kind for the agent: the step needs no request.
    NotNeeded(ActionKind),
    /// Covered by a server-verified trusted requester for this agent.
    TrustedRequest {
        /// The raised kind of action.
        kind: ActionKind,
        /// The trusted requester's display name.
        requester: String,
    },
    /// The request waits on its approver.
    Waiting(Box<Requested>),
}

/// What the approvals service is built from.
#[derive(Clone, Debug)]
pub struct ApprovalParts {
    /// The requests.
    pub approvals: ApprovalStore,
    /// The agents, their policies, channels and approvers.
    pub agents: AgentStore,
    /// The tasks (used to verify task ownership and server-recorded requester identity).
    pub tasks: TaskStore,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// Where link nonces and keys come from.
    pub random: Arc<dyn RandomSource>,
    /// The server's time zone: the month a payment counts in.
    pub zone: TimeZone,
    /// The secrets directory.
    pub secrets_dir: PathBuf,
    /// What never leaves the server: no request carries one of these files.
    pub private: PrivatePaths,
    /// The outside services requests are routed through.
    pub deps: ApprovalDeps,
    /// The folders a configured agent's files may come from.
    pub roots: AgentRoots,
}

/// Asks for, routes, decides, uses and expires approvals. Cheap to clone.
#[derive(Clone, Debug)]
pub struct ApprovalService {
    inner: Arc<Inner>,
}

/// Maximum automatic Slack DM delivery retries for an undelivered pending request.
const MAX_DELIVERY_RETRIES: u32 = 8;
/// Initial backoff in seconds after a failed Slack DM delivery.
const INITIAL_RETRY_SECS: i64 = 60;
/// Maximum backoff in seconds between automatic Slack DM retries.
const MAX_RETRY_SECS: i64 = 3600;

/// Per-request retry backoff state for failed Slack DM deliveries.
#[derive(Clone, Copy, Debug)]
struct RetryState {
    attempts: u32,
    next_at: Timestamp,
}

/// RAII guard keeping a request marked in-flight while Slack DM delivery runs.
pub(super) struct InFlightGuard {
    inner: Arc<Inner>,
    id: ApprovalId,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.inner
            .in_flight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

#[derive(Debug)]
struct Inner {
    approvals: ApprovalStore,
    agents: AgentStore,
    tasks: TaskStore,
    clock: Arc<dyn Clock>,
    random: Arc<dyn RandomSource>,
    zone: TimeZone,
    secrets: SecretFiles,
    private: PrivatePaths,
    roots: AgentRoots,
    slack: Arc<dyn SlackDm>,
    webhook: Arc<dyn Webhook>,
    public_url: Option<String>,
    events: ApprovalEvents,
    /// What follows a decision (its live event, its DM's update), done in the background.
    followups: TaskTracker,
    /// Requests currently attempting Slack DM delivery.
    in_flight: Mutex<HashSet<ApprovalId>>,
    /// Exponential backoff state per request for failed Slack DM deliveries.
    retries: Mutex<HashMap<ApprovalId, RetryState>>,
    /// Push notification service bound after construction for urgency-tier routing.
    push: OnceLock<crate::services::push::PushService>,
    /// Delta sync hub bound after construction for SSE `v=5` `approval_updated` broadcasts.
    sync: OnceLock<crate::services::sync::SyncService>,
}

/// A request ready to be made: its agent, the request, and its files as read.
#[derive(Clone, Debug)]
struct Ready {
    agent: Agent,
    new: NewApproval,
    files: Vec<StepFile>,
}

/// A step's ask, read: nobody approves it, a verified trusted requester covers it, or it is
/// ready to be made.
#[derive(Clone, Debug)]
enum Prepared {
    NotNeeded(ActionKind),
    TrustedRequest { kind: ActionKind, requester: String },
    Ready(Box<Ready>),
}

impl ApprovalService {
    /// The service over `parts`.
    #[must_use]
    pub fn new(parts: ApprovalParts) -> Self {
        let ApprovalParts {
            approvals,
            agents,
            tasks,
            clock,
            random,
            zone,
            secrets_dir,
            private,
            deps,
            roots,
        } = parts;
        Self {
            inner: Arc::new(Inner {
                approvals,
                agents,
                tasks,
                clock,
                random,
                zone,
                secrets: SecretFiles::new(secrets_dir),
                private,
                roots,
                slack: deps.slack,
                webhook: deps.webhook,
                public_url: deps
                    .public_url
                    .map(|url| url.trim_end_matches('/').to_owned())
                    .filter(|url| !url.is_empty()),
                events: ApprovalEvents::default(),
                followups: TaskTracker::new(),
                in_flight: Mutex::new(HashSet::new()),
                retries: Mutex::new(HashMap::new()),
                push: OnceLock::new(),
                sync: OnceLock::new(),
            }),
        }
    }

    /// Binds [`PushService`](crate::services::push::PushService) so owner-facing approvals route
    /// notifications according to their urgency tier.
    pub fn use_push(&self, push: crate::services::push::PushService) {
        drop(self.inner.push.set(push));
    }

    /// Binds [`SyncService`](crate::services::sync::SyncService) so approval state changes emit
    /// typed SSE `v=5` `approval_updated` events.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.inner.sync.set(sync));
    }

    pub(super) fn try_claim_delivery(&self, id: ApprovalId) -> Option<InFlightGuard> {
        let inserted = self
            .inner
            .in_flight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
        inserted.then(|| InFlightGuard {
            inner: Arc::clone(&self.inner),
            id,
        })
    }

    pub(super) fn record_delivery_failure(&self, id: ApprovalId) {
        let now = self.now();
        let mut retries = self
            .inner
            .retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = retries.entry(id).or_insert(RetryState {
            attempts: 0,
            next_at: now,
        });
        entry.attempts = entry.attempts.saturating_add(1);
        let shift = entry.attempts.saturating_sub(1).min(6);
        let backoff_secs = INITIAL_RETRY_SECS
            .saturating_mul(1_i64 << shift)
            .min(MAX_RETRY_SECS);
        entry.next_at = now + SignedDuration::from_secs(backoff_secs);
    }

    pub(super) fn clear_delivery_retry(&self, id: ApprovalId) {
        self.inner
            .retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }

    pub(super) fn can_retry_delivery(&self, id: ApprovalId, now: Timestamp) -> bool {
        let retries = self
            .inner
            .retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match retries.get(&id) {
            None => true,
            Some(state) => state.attempts < MAX_DELIVERY_RETRIES && now >= state.next_at,
        }
    }

    pub(super) fn prune_delivery_retries(&self, active_ids: &HashSet<ApprovalId>) {
        self.inner
            .retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|id, _| active_ids.contains(id));
    }

    /// The live stream's approvals events.
    #[must_use]
    pub fn events(&self) -> &ApprovalEvents {
        &self.inner.events
    }

    /// Waits until what follows every decision so far (its live event, its DM's update) is
    /// done.
    pub async fn settled(&self) {
        let followups = &self.inner.followups;
        followups.close();
        followups.wait().await;
        followups.reopen();
    }

    /// What an agent is told of an approval it used: whose (as a role, never who) and when.
    #[must_use]
    pub fn receipt(&self, used: &ApprovalRequest) -> String {
        let at = used.decided.as_ref().map_or_else(String::new, |decided| {
            format!(
                " at {}",
                self.inner.zone.to_datetime(decided.at).strftime("%H:%M")
            )
        });
        format!(
            "Used request {} on {}'s approval{at}.",
            used.id,
            used.approver.role()
        )
    }

    fn now(&self) -> Timestamp {
        self.inner.clock.now()
    }

    fn month(&self, at: Timestamp) -> MonthKey {
        MonthKey::of(at, &self.inner.zone)
    }

    /// Asks for an approval of `ask` for `agent`, which is the agent whose room's token called
    /// (never an argument of the call): the request made, or the pending one for the same
    /// payload; or that nobody approves this kind for the agent.
    ///
    /// # Errors
    ///
    /// [`ApprovalError::NoAgent`], [`ApprovalError::Disabled`] for a disabled agent,
    /// [`ApprovalError::File`] for a file that can't be sent,
    /// [`ApprovalError::Invalid`], [`ApprovalError::OverCap`] for a payment the month's cap
    /// does not leave room for, or the database's.
    pub async fn request(&self, agent: &AgentId, ask: &StepAsk) -> Result<Asked, ApprovalError> {
        match self.prepare(agent, ask).await? {
            Prepared::NotNeeded(kind) => Ok(Asked::NotNeeded(kind)),
            Prepared::TrustedRequest { kind, requester } => {
                Ok(Asked::TrustedRequest { kind, requester })
            }
            Prepared::Ready(ready) => self
                .make(*ready)
                .await
                .map(|made| Asked::Waiting(Box::new(made))),
        }
    }

    /// Whether an open `task_id` owned by configured `agent` carries a server-verified external
    /// sender identity matching a configured trusted requester for `agent`, walking up parents
    /// at most 8 hops.
    async fn trusted_verified_requester(
        &self,
        agent: &AgentId,
        task_id: TaskId,
    ) -> Result<Option<String>, ApprovalError> {
        let Some(mut current) = self.inner.tasks.get(task_id).await? else {
            return Ok(None);
        };
        if !current.status.is_open() {
            return Ok(None);
        }
        let TaskOwner::Agent(owner) =
            scope::task_owner(&self.inner.tasks, &self.inner.agents, task_id).await?
        else {
            return Ok(None);
        };
        if owner.id != *agent {
            return Ok(None);
        }
        let mut identity = None;
        for _ in 0..8 {
            if let Some(raw) = current.verified_requester.as_deref() {
                identity = wire::verified_requester_from_json(raw);
                break;
            }
            let Some(parent_id) = current.parent else {
                break;
            };
            let Some(parent) = self.inner.tasks.get(parent_id).await? else {
                break;
            };
            current = parent;
        }
        let Some(identity) = identity else {
            return Ok(None);
        };
        let requesters = self.inner.agents.trusted_requesters().await?;
        Ok(requesters
            .into_iter()
            .find(|entry| entry.covers_verified(&identity, agent))
            .map(|entry| entry.requester))
    }

    /// The folders `agent`'s files must be in: a configured agent's roots; none for the
    /// default agent, whose steps are the owner's own.
    async fn within(&self, agent: &Agent) -> Result<Option<Vec<PathBuf>>, ApprovalError> {
        if agent.id.is_main() {
            return Ok(None);
        }
        Ok(Some(self.inner.roots.of(agent).await?))
    }

    /// Reads `ask` for `agent`: the fixed core's raise, then the agent's policy for the raised
    /// kind, verified trusted-requester coverage (non-fixed-core open tasks only), the files,
    /// the request's own checks, and a payment's cap.
    async fn prepare(&self, agent: &AgentId, ask: &StepAsk) -> Result<Prepared, ApprovalError> {
        let agents = &self.inner.agents;
        let agent = agents
            .get(agent)
            .await?
            .ok_or_else(|| ApprovalError::NoAgent(agent.clone()))?;
        if !agent.enabled {
            return Err(ApprovalError::Disabled(agent.id));
        }
        let kind = raise(ask.kind, ask.text.as_deref(), &ask.summary);
        let approver = if ask.in_guest_room {
            let policy = agents.policy(&agent.id, kind).await?;
            let guest_owner = match policy
                .as_ref()
                .filter(|a| matches!(a, Approver::External(_) | Approver::AnyOf(_)))
            {
                Some(a) => Some(a.clone()),
                None => agents.policies(&agent.id).await?.into_iter().find_map(|p| {
                    matches!(p.approver, Approver::External(_) | Approver::AnyOf(_))
                        .then_some(p.approver)
                }),
            };
            opensecond_core::approvals::fixed_core::effective_approver_for_guest(
                kind,
                policy.as_ref(),
                guest_owner.as_ref(),
            )
            .map_err(|_| ApprovalError::GuestOwnerRequired)?
        } else {
            agents.approver_for(&agent.id, kind).await?
        };
        if approver == Approver::Nobody {
            return Ok(Prepared::NotNeeded(kind));
        }
        if !ask.in_guest_room
            && !kind.is_fixed_core()
            && !agent.id.is_main()
            && let Some(task_id) = ask.task
            && let Some(requester) = self.trusted_verified_requester(&agent.id, task_id).await?
        {
            return Ok(Prepared::TrustedRequest { kind, requester });
        }
        let within = self.within(&agent).await?;
        let files = files::read_all(&ask.files, &self.inner.private, within.as_deref()).await?;
        let new = NewApproval {
            agent: agent.id.clone(),
            kind,
            target: ask.target.clone(),
            summary: ask.summary.clone(),
            text: ask.text.clone(),
            files: files.iter().map(|file| file.digest.clone()).collect(),
            approver,
            amount_cents: ask.amount_cents,
            task: ask.task,
            guest_routed: ask.in_guest_room,
        };
        new.validate()?;
        if let Some(amount) = new.amount_cents {
            let month = self.month(self.now());
            let spent = self.inner.approvals.month_spend(&agent.id, &month).await?;
            if !within_cap(spent, amount, agent.spend_cap.as_ref()) {
                return Err(OverCap {
                    amount_cents: amount,
                    spent_cents: spent,
                    cap_cents: agent.spend_cap.as_ref().map_or(0, |cap| cap.cents),
                }
                .into());
            }
        }
        Ok(Prepared::Ready(Box::new(Ready { agent, new, files })))
    }

    /// Makes the request (or finds the pending one), and routes a new one to its approver.
    async fn make(&self, ready: Ready) -> Result<Requested, ApprovalError> {
        let (request, made) = self
            .inner
            .approvals
            .create_or_find_pending(&ready.new, self.now())
            .await?;
        if !made {
            let delivery = if request.state == RequestState::Pending
                && request.approver.is_external()
                && request.shown.is_none()
                && let Some(reason) = request.state_reason.clone()
            {
                Delivery::Failed(reason)
            } else {
                Delivery::AskedBefore
            };
            return Ok(Requested {
                request,
                made,
                delivery,
            });
        }
        let delivery = self.route(&ready.agent, &request, &ready.files).await;
        let request = self
            .inner
            .approvals
            .get(request.id)
            .await?
            .unwrap_or(request);
        self.publish(&request).await;
        if request.approver == Approver::Owner
            && let Some(push) = self.inner.push.get()
        {
            let now = self.now();
            let tier = opensecond_core::needs_you::classify_approval_urgency(
                request.kind,
                request.expires_at(),
                request.amount_cents,
                now,
            );
            match opensecond_core::needs_you::initial_notification_plan(
                tier,
                &ready.agent.name,
                Some("approve"),
            ) {
                opensecond_core::needs_you::NotificationPlan::BadgeOnly => {}
                opensecond_core::needs_you::NotificationPlan::QuietPush {
                    priority,
                    sound,
                    summary,
                    ..
                }
                | opensecond_core::needs_you::NotificationPlan::UrgentPush {
                    priority,
                    sound,
                    summary,
                    ..
                } => {
                    let body = opensecond_core::approvals::shown::shown_summary(&request);
                    let room = match request.task {
                        Some(tid) => self
                            .inner
                            .tasks
                            .room_of(tid)
                            .await
                            .ok()
                            .flatten()
                            .unwrap_or(opensecond_core::RoomId::MAIN),
                        None => opensecond_core::RoomId::MAIN,
                    };
                    push.notify_needs_you(room, &summary, &body, priority, sound)
                        .await;
                }
            }
        }
        Ok(Requested {
            request,
            made,
            delivery,
        })
    }

    /// The request `id`, if it is `agent`'s.
    ///
    /// # Errors
    ///
    /// [`ApprovalError::NotFound`] for no such request or another agent's, or the database's.
    pub async fn status(
        &self,
        agent: &AgentId,
        id: ApprovalId,
    ) -> Result<ApprovalRequest, ApprovalError> {
        self.inner
            .approvals
            .get(id)
            .await?
            .filter(|request| request.agent == *agent)
            .ok_or(ApprovalError::NotFound)
    }

    /// Withdraws the request `id`, pending or approved and unused: by its own agent (`agent`),
    /// or by the owner (none). The request as it is now.
    ///
    /// # Errors
    ///
    /// [`ApprovalError::NotFound`] for no such request (or another agent's),
    /// [`ApprovalError::Closed`] when it can no longer be withdrawn, or the database's.
    pub async fn withdraw(
        &self,
        id: ApprovalId,
        agent: Option<&AgentId>,
        reason: Option<&str>,
    ) -> Result<ApprovalRequest, ApprovalError> {
        let approvals = &self.inner.approvals;
        let found = approvals.get(id).await?;
        if found
            .as_ref()
            .is_none_or(|request| agent.is_some_and(|agent| request.agent != *agent))
        {
            return Err(ApprovalError::NotFound);
        }
        if !approvals.withdraw(id, agent, reason, self.now()).await? {
            return Err(ApprovalError::Closed);
        }
        self.changed(id).await
    }

    /// The request `id` as it is now, after a change: told on the live stream and, when it
    /// was posted to its approver in Slack, said there.
    async fn changed(&self, id: ApprovalId) -> Result<ApprovalRequest, ApprovalError> {
        let request = self
            .inner
            .approvals
            .get(id)
            .await?
            .ok_or(ApprovalError::NotFound)?;
        self.publish(&request).await;
        self.tell_slack(&request).await;
        Ok(request)
    }

    /// Tells the live stream that `request` changed.
    async fn publish(&self, request: &ApprovalRequest) {
        let pending = match self.inner.approvals.pending_counts().await {
            Ok(counts) => counts.iter().map(|(_, n)| *n).sum(),
            Err(error) => {
                tracing::warn!(%error, "approvals: the pending count could not be read");
                0
            }
        };
        self.inner.events.send(ApprovalsEvent {
            id: opensecond_api::ids::ApprovalId::new(request.id.get()),
            state: view::state(request.state),
            pending,
        });
        if let Some(sync) = self.inner.sync.get() {
            sync.publish_approval(request.id, None, false).await;
        }
    }

    /// The requests in `state` (a word of the contract) of `agent`, newest first. A state or
    /// agent no request can have answers none.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn list(
        &self,
        state: Option<&str>,
        agent: Option<&str>,
    ) -> Result<Vec<Approval>, ApprovalError> {
        let state = match state {
            Some(word) => match RequestState::parse(word) {
                Some(state) => Some(state),
                None => return Ok(Vec::new()),
            },
            None => None,
        };
        let agent = match agent {
            Some(id) => match AgentId::parse(id) {
                Ok(agent) => Some(agent),
                Err(_) => return Ok(Vec::new()),
            },
            None => None,
        };
        let found = self
            .inner
            .approvals
            .list(&ApprovalFilter {
                state,
                agent,
                limit: None,
            })
            .await?;
        self.shown(&found).await
    }

    /// The request `id`, as the apps show it.
    ///
    /// # Errors
    ///
    /// [`ApprovalError::NotFound`], or the database's.
    pub async fn approval(&self, id: ApprovalId) -> Result<Approval, ApprovalError> {
        let request = self
            .inner
            .approvals
            .get(id)
            .await?
            .ok_or(ApprovalError::NotFound)?;
        self.shown(std::slice::from_ref(&request))
            .await?
            .into_iter()
            .next()
            .ok_or(ApprovalError::NotFound)
    }

    /// `request` as the apps show it.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn show(&self, request: &ApprovalRequest) -> Result<Approval, ApprovalError> {
        self.shown(std::slice::from_ref(request))
            .await?
            .into_iter()
            .next()
            .ok_or(ApprovalError::NotFound)
    }

    /// The requests waiting on an answer, newest first: the state's `approvals`.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn pending(&self) -> Result<Vec<Approval>, ApprovalError> {
        let found = self
            .inner
            .approvals
            .list(&ApprovalFilter {
                state: Some(RequestState::Pending),
                agent: None,
                limit: None,
            })
            .await?;
        self.shown(&found).await
    }

    /// `requests` as the apps show them, with the agents' and approvers' names.
    async fn shown(&self, requests: &[ApprovalRequest]) -> Result<Vec<Approval>, ApprovalError> {
        let agents = self.inner.agents.list().await?;
        let names = view::Names {
            currencies: agents
                .iter()
                .filter_map(|agent| {
                    let cap = agent.spend_cap.as_ref()?;
                    Some((
                        agent.id.as_str().to_owned(),
                        cap.currency.as_str().to_owned(),
                    ))
                })
                .collect(),
            agents: agents
                .into_iter()
                .map(|agent| (agent.id.as_str().to_owned(), agent.name))
                .collect(),
            approvers: self
                .inner
                .agents
                .approvers()
                .await?
                .into_iter()
                .map(|approver| (approver.id.as_str().to_owned(), approver.name))
                .collect(),
        };
        let now = self.now();
        Ok(requests
            .iter()
            .map(|request| view::approval(request, &names, now))
            .collect())
    }
}
