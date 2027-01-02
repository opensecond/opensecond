//! Running one turn on a Claude CLI session, including failover, relinking, and recovery.

use std::sync::Arc;
use std::time::Duration;

use opensecond_core::RoomId;
use opensecond_core::compute::{DEFAULT_MAX_COOLDOWN_MS, QuotaHit};
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_core::failover::{FailoverEvent, LimitHit, PoolPickRequest};
use opensecond_core::providers::DriverKind;
use opensecond_core::providers::continuation::{ContinuationOutcome, STARTED_AFRESH_PREFACE};
use opensecond_db::DbError;

use super::ClaudeAssistant;
use super::agent_room;
use super::launch::{reusable, with_mode};
use super::types::{
    CANT_THINK, CARRY_ON, ClaudeError, EXIT_WAIT, Ending, InTurn, KeptSession, PendingFailover,
    Session, lane_kept_key,
};
use crate::services::agent_provider::{AgentLogin, Heard, ProviderEnv};
use crate::services::session_envelope::{
    self as envelope, COMPACTED_PREFACE, Engine, Prepared, RETIRED_PREFACE, SessionEnvelope,
};
use crate::services::talk::{LiveSink, Turn};
use crate::services::turn_timing::TurnTiming;

struct TurnContext {
    envelope: SessionEnvelope,
    kept: KeptSession,
    session: Option<Session>,
    delivery: Prepared,
    prompt: String,
    provider: Option<ProviderEnv>,
    model: Option<String>,
    permissions: Option<crate::services::agent_permissions::EffectivePermissions>,
    effort: Option<String>,
    kept_open: bool,
    afresh: bool,
    pending_failover: Option<PendingFailover>,
    timing: Arc<TurnTiming>,
}

struct RelinkAsk<'a> {
    room: RoomId,
    lane: &'a ExecutionLaneKey,
    from: Option<&'a str>,
    next: &'a str,
    cwd: Option<&'a str>,
    old_session_id: Option<&'a str>,
    allowed: Option<&'a [String]>,
}

enum StepAction {
    Continue,
    Return(Option<String>),
}

impl ClaudeAssistant {
    /// Answers one turn on `room`'s session.
    pub(super) async fn turn(
        &self,
        turn: &Turn,
        live: &LiveSink,
        agent: &agent_room::AgentLaunchSpec,
    ) -> Result<Option<String>, ClaudeError> {
        live.timing().set_engine("claude");
        let room = turn.room;
        let lane = turn.lane.clone();
        self.state().busy.insert(lane.clone());
        let _busy = InTurn {
            assistant: self,
            lane: lane.clone(),
        };
        self.close_idle_but(Some(&lane));
        let mut ctx = self.prepare_turn_context(turn, live, agent).await?;
        loop {
            let Some(session) = ctx.session.as_mut() else {
                return Err(ClaudeError::SessionEnded);
            };
            let heard = session.heard;
            let read = self
                .read_turn(session, turn, live, &ctx.prompt, &mut ctx.kept)
                .await;
            let unheard = ctx.session.as_ref().is_some_and(|s| s.heard == heard)
                && !turn.stopping.is_cancelled()
                && !turn.interrupt.is_cancelled();
            if ctx.kept_open && unheard && died(&read) {
                ctx.kept_open = false;
                tracing::info!(%room, "the room's agent session had ended; starting it again");
                let account = ctx.session.take().and_then(|s| s.account);
                let start_at = tokio::time::Instant::now();
                let restarted = self
                    .start(
                        room,
                        turn,
                        agent,
                        account,
                        ctx.provider.clone(),
                        ctx.model.as_deref(),
                        ctx.permissions.clone(),
                        ctx.effort.as_deref(),
                        &mut ctx.kept,
                    )
                    .await?;
                ctx.timing.record_session_start(start_at.elapsed(), true);
                ctx.session = Some(restarted);
                continue;
            }
            ctx.kept_open = false;
            match self
                .handle_turn_ending(turn, agent, &mut ctx, read?)
                .await?
            {
                StepAction::Continue => {}
                StepAction::Return(text) => return Ok(text),
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "resolves Space-scoped account grants, session reuse, permissions, and turn envelope together"
    )]
    async fn prepare_turn_context(
        &self,
        turn: &Turn,
        live: &LiveSink,
        agent: &agent_room::AgentLaunchSpec,
    ) -> Result<TurnContext, ClaudeError> {
        let room = turn.room;
        let lane = &turn.lane;
        let mut kept = self.kept(lane).await?;
        let envelope = self.envelope();
        let handover = self
            .prepare_kept_session(room, lane, turn.fresh_session, &envelope, &mut kept)
            .await?;
        let chosen = self.chosen_for_lane(lane);
        let space_allowed = self.allowed_accounts_for_room(room).await;
        let allowed_slice = space_allowed.as_ref().map(|(_, ids)| ids.as_slice());
        if !self.config.accounts.is_empty()
            && let Some((space_id, ids)) = &space_allowed
            && ids.is_empty()
        {
            self.state().open.remove(lane);
            return Err(ClaudeError::NoPermittedAccountInSpace {
                space_id: space_id.get(),
            });
        }
        let is_allowed = |id: &str| allowed_slice.is_none_or(|ids| ids.iter().any(|a| a == id));
        if kept.account.as_deref().is_some_and(|id| !is_allowed(id)) {
            kept.account = None;
        }
        let compute = self
            .room_compute(
                room,
                turn.lane.agent(),
                turn.is_event,
                &chosen,
                allowed_slice,
            )
            .await;
        if compute.requires_codex_runner {
            return Err(ClaudeError::CodexRunnerRequired);
        }
        let model = compute.model.or_else(|| self.config.model.clone());
        if let Some(model_name) = model.as_deref() {
            live.timing().set_model(model_name);
        }
        let target_account = match compute.account {
            Some(account) => Some(account),
            None => {
                self.best_auto_account(&[], kept.account.as_deref(), allowed_slice)
                    .await
            }
        };
        let provider = self.session_provider().await?;
        let permissions = self
            .session_permissions(agent)
            .await?
            .map(|effective| with_mode(effective, compute.mode));
        let effort = compute.effort;
        let taken = self
            .take_open(lane, model.as_deref())
            .filter(|open| open.account.as_deref().is_none_or(is_allowed));
        let name = self.ember_name(agent).await?;
        let taken = reusable(
            room,
            agent,
            &mut kept,
            taken,
            target_account.as_deref(),
            provider.as_ref(),
            name.as_deref(),
            permissions.as_ref(),
            effort.as_deref(),
        );
        let kept_open = taken.is_some();
        let mut session = if let Some(session) = taken {
            live.timing().record_session_start(Duration::ZERO, false);
            session
        } else {
            let current = target_account.as_deref().or(kept.account.as_deref());
            let account = self.choose_in(current, &[], allowed_slice);
            if !self.config.accounts.is_empty()
                && account.is_none()
                && let Some((space_id, _)) = &space_allowed
            {
                return Err(ClaudeError::NoPermittedAccountInSpace {
                    space_id: space_id.get(),
                });
            }
            let start_at = tokio::time::Instant::now();
            let started = self
                .start(
                    room,
                    turn,
                    agent,
                    account,
                    provider.clone(),
                    model.as_deref(),
                    permissions.clone(),
                    effort.as_deref(),
                    &mut kept,
                )
                .await?;
            live.timing().record_session_start(start_at.elapsed(), true);
            started
        };
        let compacted = std::mem::take(&mut session.compacted);
        let handover = if compacted {
            Some(COMPACTED_PREFACE)
        } else {
            handover
        };
        let (delivery, prompt) = self
            .envelope_turn(
                &envelope,
                room,
                turn.lane.agent(),
                agent,
                kept.id.as_deref(),
                handover,
                &turn.prompt,
                turn.scope_snapshot.as_deref(),
            )
            .await;
        live.timing().mark_envelope_done();
        Ok(TurnContext {
            envelope,
            kept,
            session: Some(session),
            delivery,
            prompt,
            provider,
            model,
            permissions,
            effort,
            kept_open,
            afresh: false,
            pending_failover: None,
            timing: Arc::clone(live.timing()),
        })
    }

    async fn prepare_kept_session(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        fresh_session: bool,
        envelope: &SessionEnvelope,
        kept: &mut KeptSession,
    ) -> Result<Option<&'static str>, DbError> {
        if fresh_session {
            self.state().open.remove(lane);
            if let Some(old) = kept.id.take() {
                envelope.forget(&old).await;
                self.settings.set(&lane_kept_key(lane), kept).await?;
            }
            self.clear_room_context(room).await;
            return Ok(None);
        }
        if let Some(old) = kept.id.clone()
            && envelope.is_retired(&old).await?
        {
            tracing::info!(
                %room,
                session = old,
                "retiring a session made under an older prefix epoch"
            );
            self.state().open.remove(lane);
            kept.id = None;
            envelope.forget(&old).await;
            self.settings.set(&lane_kept_key(lane), kept).await?;
            self.clear_room_context(room).await;
            return Ok(Some(RETIRED_PREFACE));
        }
        Ok(None)
    }

    async fn handle_turn_ending(
        &self,
        turn: &Turn,
        agent: &agent_room::AgentLaunchSpec,
        ctx: &mut TurnContext,
        ending: Ending,
    ) -> Result<StepAction, ClaudeError> {
        let room = turn.room;
        let lane = &turn.lane;
        match ending {
            Ending::Answer { text, answered } => {
                self.record_pending_failover(room, &mut ctx.pending_failover)
                    .await;
                if let Some(mut session) = ctx.session.take() {
                    self.delivered(&ctx.envelope, lane, &ctx.kept, &session, &ctx.delivery)
                        .await;
                    session.used_at = self.clock.now();
                    self.state().open.insert(lane.clone(), session);
                }
                if answered {
                    self.hear(Heard::Answered).await?;
                }
                Ok(StepAction::Return(text))
            }
            Ending::SignedOut => Ok(StepAction::Return(self.signed_out(turn).await?)),
            Ending::Out {
                hit,
                answer,
                stepped,
            } => {
                self.handle_account_failover(turn, agent, ctx, hit, answer, stepped)
                    .await
            }
            Ending::Gone { text } => self.handle_gone_conversation(turn, agent, ctx, text).await,
        }
    }

    async fn record_pending_failover(
        &self,
        room: RoomId,
        pending_failover: &mut Option<PendingFailover>,
    ) {
        let Some(pending) = pending_failover.take() else {
            return;
        };
        let (outcome, detail) = if pending.started_afresh {
            (
                ContinuationOutcome::StartedAfresh,
                Some("relink disabled; started afresh".to_owned()),
            )
        } else {
            (
                ContinuationOutcome::Relinked,
                pending
                    .relinked
                    .then(|| "transcript relinked and resumed".to_owned()),
            )
        };
        self.record_failover_event(FailoverEvent {
            id: 0,
            at: self.clock.now(),
            pool_id: crate::services::pools::SERVER_CLAUDE_POOL_ID.to_owned(),
            continuation_family: "claude".to_owned(),
            driver: DriverKind::Claude,
            device: crate::services::providers::SERVER_DEVICE.to_owned(),
            room_id: Some(room),
            session_id: pending.session_id,
            from_instance: pending.from,
            to_instance: Some(pending.to),
            reason: pending.reason,
            outcome,
            detail,
            resume_at: None,
        })
        .await;
    }

    #[expect(
        clippy::too_many_lines,
        reason = "refreshes Space grants, rotates pool account, persists cooldown, records exhaustion event, and relinks session"
    )]
    async fn handle_account_failover(
        &self,
        turn: &Turn,
        agent: &agent_room::AgentLaunchSpec,
        ctx: &mut TurnContext,
        hit: LimitHit,
        answer: String,
        stepped: bool,
    ) -> Result<StepAction, ClaudeError> {
        let room = turn.room;
        let lane = &turn.lane;
        let Some(old_session) = ctx.session.as_ref() else {
            return Err(ClaudeError::SessionEnded);
        };
        self.delivered(&ctx.envelope, lane, &ctx.kept, old_session, &ctx.delivery)
            .await;
        self.record_pending_failover(room, &mut ctx.pending_failover)
            .await;
        let from = old_session.account.clone();
        let space_allowed = self.allowed_accounts_for_room(room).await;
        let allowed_slice = space_allowed.as_ref().map(|(_, ids)| ids.as_slice());
        let Some(next) = self.move_on_in(from.as_deref(), &hit, allowed_slice).await else {
            tracing::warn!(
                %room,
                account = from.as_deref().unwrap_or("-"),
                why = hit.why,
                "the account ran out and no other has room"
            );
            let resume_at = allowed_slice
                .and_then(|ids| ids.iter().filter_map(|id| self.out_until(id)).min())
                .or_else(|| from.as_deref().and_then(|id| self.out_until(id)));
            self.record_failover_event(FailoverEvent {
                id: 0,
                at: self.clock.now(),
                pool_id: crate::services::pools::SERVER_CLAUDE_POOL_ID.to_owned(),
                continuation_family: "claude".to_owned(),
                driver: DriverKind::Claude,
                device: crate::services::providers::SERVER_DEVICE.to_owned(),
                room_id: Some(room),
                session_id: ctx.kept.id.clone(),
                from_instance: from.unwrap_or_else(|| "default".to_owned()),
                to_instance: None,
                reason: hit.why,
                outcome: ContinuationOutcome::Exhausted,
                detail: None,
                resume_at,
            })
            .await;
            if let Some(mut session) = ctx.session.take() {
                session.used_at = self.clock.now();
                self.state().open.insert(lane.clone(), session);
            }
            return Ok(StepAction::Return(Some(answer)));
        };
        tracing::info!(
            %room,
            from = from.as_deref().unwrap_or("-"),
            to = next,
            why = hit.why,
            "moved the session to another account"
        );
        let cwd = match agent {
            agent_room::AgentLaunchSpec::Configured(setup) => Some(setup.folder.as_path()),
            _ => self.config.workdir.as_deref(),
        }
        .and_then(|p| p.to_str());
        let old_session_id = ctx.kept.id.clone();
        let (relinked, started_afresh) = self
            .relink_for_failover(
                RelinkAsk {
                    room,
                    lane,
                    from: from.as_deref(),
                    next: &next,
                    cwd,
                    old_session_id: old_session_id.as_deref(),
                    allowed: allowed_slice,
                },
                &mut ctx.kept,
            )
            .await?;
        ctx.pending_failover = Some(PendingFailover {
            from: from.unwrap_or_else(|| "default".to_owned()),
            to: next.clone(),
            reason: hit.why,
            session_id: old_session_id,
            relinked,
            started_afresh,
        });
        ctx.session = None;
        let start_at = tokio::time::Instant::now();
        let started = self
            .start(
                room,
                turn,
                agent,
                Some(next),
                ctx.provider.clone(),
                ctx.model.as_deref(),
                ctx.permissions.clone(),
                ctx.effort.as_deref(),
                &mut ctx.kept,
            )
            .await?;
        ctx.timing.record_session_start(start_at.elapsed(), true);
        ctx.session = Some(started);
        if stepped {
            CARRY_ON.clone_into(&mut ctx.prompt);
        }
        Ok(StepAction::Continue)
    }

    async fn relink_for_failover(
        &self,
        ask: RelinkAsk<'_>,
        kept: &mut KeptSession,
    ) -> Result<(bool, bool), DbError> {
        if !self.relink_enabled() {
            if kept.id.take().is_some() {
                self.clear_room_context_and_emit(ask.room).await;
                self.settings.set(&lane_kept_key(ask.lane), kept).await?;
            }
            return Ok((false, true));
        }
        if let (Some(session_id), Some(to_dir)) =
            (ask.old_session_id, self.account_config_dir(ask.next))
        {
            let from_dir = ask.from.and_then(|id| self.account_config_dir(id));
            let all_dirs = self.account_dirs_in(ask.allowed);
            return Ok((
                crate::services::continuation::relink_claude_transcript_for_cwd(
                    from_dir.as_deref(),
                    &to_dir,
                    &all_dirs,
                    ask.cwd,
                    session_id,
                ),
                false,
            ));
        }
        Ok((false, false))
    }

    async fn handle_gone_conversation(
        &self,
        turn: &Turn,
        agent: &agent_room::AgentLaunchSpec,
        ctx: &mut TurnContext,
        text: String,
    ) -> Result<StepAction, ClaudeError> {
        let room = turn.room;
        let lane = &turn.lane;
        let Some(gone) = ctx.kept.id.take_if(|_| !ctx.afresh) else {
            return Ok(StepAction::Return(Some(text)));
        };
        ctx.afresh = true;
        ctx.envelope.forget(&gone).await;
        self.clear_room_context_and_emit(room).await;
        tracing::warn!(
            %room,
            session = gone,
            account = ctx.session.as_ref().and_then(|s| s.account.as_deref()).unwrap_or("-"),
            "the room's kept conversation can't be resumed; starting a fresh one"
        );
        self.settings.set(&lane_kept_key(lane), &ctx.kept).await?;
        let account = ctx.session.take().and_then(|s| s.account);
        let event = match ctx.pending_failover.take() {
            Some(pending) => FailoverEvent {
                id: 0,
                at: self.clock.now(),
                pool_id: crate::services::pools::SERVER_CLAUDE_POOL_ID.to_owned(),
                continuation_family: "claude".to_owned(),
                driver: DriverKind::Claude,
                device: crate::services::providers::SERVER_DEVICE.to_owned(),
                room_id: Some(room),
                session_id: Some(gone),
                from_instance: pending.from,
                to_instance: Some(pending.to),
                reason: pending.reason,
                outcome: ContinuationOutcome::StartedAfresh,
                detail: Some("transcript could not be resumed; started afresh".to_owned()),
                resume_at: None,
            },
            None => FailoverEvent {
                id: 0,
                at: self.clock.now(),
                pool_id: crate::services::pools::SERVER_CLAUDE_POOL_ID.to_owned(),
                continuation_family: "claude".to_owned(),
                driver: DriverKind::Claude,
                device: crate::services::providers::SERVER_DEVICE.to_owned(),
                room_id: Some(room),
                session_id: Some(gone),
                from_instance: account.clone().unwrap_or_else(|| "default".to_owned()),
                to_instance: account.clone(),
                reason: "kept conversation could not be resumed".to_owned(),
                outcome: ContinuationOutcome::StartedAfresh,
                detail: None,
                resume_at: None,
            },
        };
        self.record_failover_event(event).await;
        let start_at = tokio::time::Instant::now();
        let started = self
            .start(
                room,
                turn,
                agent,
                account,
                ctx.provider.clone(),
                ctx.model.as_deref(),
                ctx.permissions.clone(),
                ctx.effort.as_deref(),
                &mut ctx.kept,
            )
            .await?;
        ctx.timing.record_session_start(start_at.elapsed(), true);
        ctx.session = Some(started);
        let message = if ctx.prompt == CARRY_ON {
            CARRY_ON.to_owned()
        } else {
            turn.prompt.clone()
        };
        (ctx.delivery, ctx.prompt) = self
            .envelope_turn(
                &ctx.envelope,
                room,
                turn.lane.agent(),
                agent,
                None,
                Some(STARTED_AFRESH_PREFACE),
                &message,
                turn.scope_snapshot.as_deref(),
            )
            .await;
        Ok(StepAction::Continue)
    }

    /// `prompt` after `note` and `room`'s recent context, for a session that lost its
    /// conversation (compacted, or started afresh); `prompt` alone when there is none.
    async fn with_context(
        &self,
        room: RoomId,
        actor: &opensecond_core::agents::AgentId,
        note: &str,
        prompt: String,
    ) -> String {
        let Some(nodes) = self.nodes.get() else {
            return prompt;
        };
        match nodes
            .assemble_start_context_for_agent(room, actor, opensecond_core::tree::Budget::default())
            .await
        {
            Ok(ctx) if !ctx.text.is_empty() => format!("{note}\n{}\n\n{prompt}", ctx.text),
            Ok(_) => prompt,
            Err(error) => {
                tracing::warn!(%room, %error, "the room's recent context could not be assembled");
                prompt
            }
        }
    }

    /// What a turn of `room`'s session `session_id` sends: its envelope (for the default
    /// agent; with `handover` a boot envelope holding it), then `text`. A configured agent's
    /// room is shown nothing but, on a `handover`, its own recent context.
    #[expect(
        clippy::too_many_arguments,
        reason = "carries envelope, room, actor id, launch spec, session id, handover, and prompt"
    )]
    async fn envelope_turn(
        &self,
        envelope: &SessionEnvelope,
        room: RoomId,
        actor: &opensecond_core::agents::AgentId,
        agent: &agent_room::AgentLaunchSpec,
        session_id: Option<&str>,
        handover: Option<&str>,
        text: &str,
        scope: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> (Prepared, String) {
        if !matches!(agent, agent_room::AgentLaunchSpec::Main) {
            let text = match handover {
                Some(note) => self.with_context(room, actor, note, text.to_owned()).await,
                None => text.to_owned(),
            };
            return (Prepared::default(), text);
        }
        let prepared = envelope
            .prepare_for_agent_with_scope(room, actor, session_id, handover, scope)
            .await;
        let prompt = envelope::wrap(&prepared.text, text);
        (prepared, prompt)
    }

    /// Notes in the ledger that `session` was given `delivery` (once its id is known).
    async fn delivered(
        &self,
        envelope: &SessionEnvelope,
        lane: &ExecutionLaneKey,
        kept: &KeptSession,
        session: &Session,
        delivery: &Prepared,
    ) {
        let Some(id) = kept.id.as_deref() else {
            return;
        };
        envelope
            .record_logged(
                id,
                Engine::Claude,
                lane,
                &session.prefix,
                delivery.seen.as_ref(),
            )
            .await;
    }

    /// Marks `from` out for `hit`, persists the cooldown in `ComputeService`, and names the
    /// next permitted account in `allowed` that has room (never crossing Space boundaries).
    async fn move_on_in(
        &self,
        from: Option<&str>,
        hit: &LimitHit,
        allowed: Option<&[String]>,
    ) -> Option<String> {
        let now = self.clock.now();
        let next = self.with_pool_mut(|pool| {
            if let Some(from) = from {
                pool.mark_out(from, hit, now);
            }
            let exclude: Vec<&str> = from.into_iter().collect();
            pool.choose_for(
                &PoolPickRequest {
                    current: from,
                    exclude: &exclude,
                    work_groups: &[],
                    allow_opt_in: true,
                    only_ids: allowed,
                },
                now,
            )
            .map(str::to_owned)
        });
        if let Some(from_id) = from
            && let Some(compute) = self.compute.get()
        {
            let quota_hit = QuotaHit {
                kind: "rate_limit".to_owned(),
                retry_after_ms: None,
                reset_at_ms: hit.until.map(jiff::Timestamp::as_millisecond),
                message: hit.why.clone(),
            };
            if let Err(error) = compute
                .record_quota_hit(
                    crate::services::providers::SERVER_DEVICE,
                    from_id,
                    &quota_hit,
                    DEFAULT_MAX_COOLDOWN_MS,
                )
                .await
            {
                tracing::warn!(account = from_id, %error, "could not persist Claude quota cooldown");
            }
        }
        next
    }

    /// `turn`'s CLI isn't logged in: kept so, and [`CANT_THINK`] for the chat when the owner
    /// asked, or when it is news.
    async fn signed_out(&self, turn: &Turn) -> Result<Option<String>, DbError> {
        tracing::warn!(room = %turn.room, "the agent CLI isn't logged in");
        let new = self.hear(Heard::SignedOut).await?;
        Ok((turn.from_owner || new).then(|| CANT_THINK.to_owned()))
    }

    /// Keeps what a turn showed of the CLI's login; whether that is news (always, with nowhere
    /// to keep it).
    async fn hear(&self, heard: Heard) -> Result<bool, DbError> {
        match &self.providers {
            Some(store) => store.hear(heard).await,
            None => Ok(true),
        }
    }

    /// How the sessions sign in: the configured accounts, or the saved provider.
    pub(super) fn login(&self) -> AgentLogin {
        match self.config.accounts.len() {
            0 => AgentLogin::Saved,
            accounts => AgentLogin::Accounts(accounts),
        }
    }

    /// The account a session on `current` runs on now within `allowed`; none without permitted
    /// accounts.
    fn choose_in(
        &self,
        current: Option<&str>,
        exclude: &[&str],
        allowed: Option<&[String]>,
    ) -> Option<String> {
        let now = self.clock.now();
        self.with_pool(|pool| {
            pool.choose_for(
                &PoolPickRequest {
                    current,
                    exclude,
                    work_groups: &[],
                    allow_opt_in: true,
                    only_ids: allowed,
                },
                now,
            )
            .or_else(|| {
                pool.ids()
                    .iter()
                    .find(|id| allowed.is_none_or(|ids| ids.iter().any(|a| a == *id)))
                    .map(String::as_str)
            })
            .map(str::to_owned)
        })
    }
}

/// Whether a turn's `read` ended because its session's CLI was gone (exited or killed).
fn died(read: &Result<Ending, ClaudeError>) -> bool {
    matches!(read, Err(ClaudeError::SessionEnded | ClaudeError::Stopped))
}

/// Whether a result's error `text` is the CLI's own words for a `--resume` whose conversation it
/// doesn't have (`No conversation found with session ID: <id>`).
pub(super) fn says_no_conversation(text: &str) -> bool {
    text.trim_start()
        .to_lowercase()
        .starts_with("no conversation found with session id")
}

/// Why `session`'s output ended before the turn's result: [`ClaudeError::Stopped`] when a
/// signal ended its CLI, [`ClaudeError::SessionEnded`] otherwise. Its output closes as it
/// exits; how it exited is known a moment later.
pub(super) async fn ended(session: &Session) -> ClaudeError {
    if tokio::time::timeout(EXIT_WAIT, session.pipes.exited.cancelled())
        .await
        .is_err()
    {
        tracing::debug!("the agent CLI's output ended before it exited");
    }
    if session.pipes.killed.is_cancelled() {
        ClaudeError::Stopped
    } else {
        ClaudeError::SessionEnded
    }
}

/// Resolves when `turn` is to stop: the owner stopped it, or the server is shutting down.
pub(super) async fn stopped(turn: &Turn) {
    tokio::select! {
        () = turn.interrupt.cancelled() => {}
        () = turn.stopping.cancelled() => {}
    }
}
