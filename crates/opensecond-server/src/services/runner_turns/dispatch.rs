//! Dispatching room turns to new or existing runner hut sessions.

use std::collections::BTreeMap;
use std::time::Duration;

use opensecond_api::mcp::SERVER_NAME;
use opensecond_api::runners::{McpEntry, Permission, SendToSession, SessionKind};
use opensecond_api::wire::mcp::{SESSION_HEADER, SESSION_HEADER_VALUE, TOKEN_HEADER_VALUE};
use opensecond_core::RoomId;
use opensecond_core::compute::DriverKind as ComputeDriverKind;
use opensecond_core::message::HistoryQuery;
use opensecond_core::providers::models;
use opensecond_core::room_target::{ResolvedTarget, handover_prompt};
use opensecond_db::DbError;
use serde_json::{Value, json};

use super::recovery::speaker_line;
use super::{ActiveSession, Applied, RunnerAssistant, RunnerTurnError};
use crate::convert::room_to_api;
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::claude::{KeptSession, kept_key};
use crate::services::ember_model::Provider;
use crate::services::runner_api::{RunnerError, Verb, by};
use crate::services::runners::SessionId;
use crate::services::talk::{LiveSink, Turn};
use crate::services::turn_timing::TurnTiming;

struct PreparedTurn {
    machine: String,
    hut_label: String,
    cwd: String,
    worktree: bool,
    kept: KeptSession,
    existing_id: Option<String>,
    prompt_fingerprint: Option<String>,
    prev_compacted_at: Option<opensecond_api::time::Timestamp>,
    permission: Option<Permission>,
    token: opensecond_core::Token,
    prompt: String,
    by_str: &'static str,
}

impl RunnerAssistant {
    pub(super) async fn run_turn(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> Result<Option<String>, RunnerTurnError> {
        live.timing().set_engine("runner");
        let room = turn.room;
        let prep = self.prepare_turn(&turn).await?;
        let dispatch_start = tokio::time::Instant::now();
        let (session_id, turn_id, applied, started_fresh, set_model_elapsed) = self
            .dispatch_turn(
                room,
                Some(turn.lane.agent()),
                turn.is_event,
                turn.is_guest,
                &prep.machine,
                &prep.cwd,
                prep.worktree,
                prep.existing_id.as_deref(),
                Applied {
                    account: prep.kept.account.clone(),
                    effort: prep.kept.effort.clone(),
                    model: prep.kept.model.clone(),
                },
                &prep.prompt,
                prep.by_str,
                &turn.files,
                prep.token.as_str(),
                prep.permission,
                live.timing(),
            )
            .await?;
        live.timing().record_session_start(
            dispatch_start.elapsed().saturating_sub(set_model_elapsed),
            started_fresh,
        );
        if let Some(model) = applied.model.as_deref() {
            live.timing().set_model(model);
        }

        let mut kept = prep.kept;
        self.record_active_session(
            room,
            turn.lane.agent(),
            &prep.machine,
            &session_id,
            prep.prompt_fingerprint,
            applied,
            &mut kept,
            &live,
        )
        .await?;
        let stream_result = self
            .follow_live(
                &turn,
                &live,
                &prep.machine,
                &prep.hut_label,
                &session_id,
                &turn_id,
                started_fresh,
                prep.prev_compacted_at.as_ref(),
            )
            .await;
        self.finish_turn_stream(room, kept, turn_id, stream_result)
            .await
    }

    #[expect(
        clippy::too_many_lines,
        reason = "resolves hut target, session invalidation, execution token, and turn prompt"
    )]
    async fn prepare_turn(&self, turn: &Turn) -> Result<PreparedTurn, RunnerTurnError> {
        let room = turn.room;
        let ResolvedTarget::Hut {
            pinned, hut_label, ..
        } = self.parts.targets.resolve_for(room).await?
        else {
            return Err(RunnerTurnError::Msg(
                "room is not targeting a hut".to_owned(),
            ));
        };
        let machine = pinned.machine;
        let mut kept: KeptSession = self
            .parts
            .settings
            .get(&kept_key(room))
            .await?
            .unwrap_or_default();
        let current_agent = turn.lane.agent().as_str();
        let kept_agent = kept
            .agent
            .as_deref()
            .unwrap_or(opensecond_core::agents::AgentId::MAIN.as_str());
        let agent_changed = kept_agent != current_agent;
        if turn.fresh_session || agent_changed {
            self.active().remove(&room);
            if agent_changed {
                kept.huts.clear();
                kept.hut_prompt_hashes.clear();
            } else {
                kept.huts.remove(&machine);
                kept.hut_prompt_hashes.remove(&machine);
            }
            kept.agent = Some(current_agent.to_owned());
            self.parts.settings.set(&kept_key(room), &kept).await?;
            self.clear_room_context(room).await;
        }
        let prompt_fingerprint = self
            .room_prompt_fingerprint(room, Some(turn.lane.agent()), turn.is_guest)
            .await?;
        let (existing_id, prompt_refresh_handover) = self
            .invalidate_on_prompt_change(
                room,
                current_agent,
                &machine,
                prompt_fingerprint.as_deref(),
                &mut kept,
            )
            .await?;
        let prev_compacted_at = match self.room_context.get() {
            Some(service) => service
                .get(room)
                .await
                .ok()
                .flatten()
                .and_then(|c| c.compacted_at),
            None => None,
        };
        let permission = self.turn_permission(&machine, turn.from_owner).await?;
        let space_id = match turn
            .scope_snapshot
            .as_deref()
            .and_then(|snap| snap.metas.get(&room))
            .map(|meta| meta.space)
        {
            Some(space) => space,
            None => self
                .parts
                .targets
                .room_space(room)
                .await
                .ok()
                .flatten()
                .unwrap_or(opensecond_core::SpaceId::PERSONAL),
        };
        let identity = ExecutionTokenRegistry::chat_identity(
            turn.lane.agent().clone(),
            space_id,
            room,
            None,
            1,
            turn.lane.clone(),
        )
        .with_guest(turn.is_guest);
        let token = self.parts.execution_tokens.issue_or_reuse_chat(
            identity,
            opensecond_core::execution::EndpointKind::Hut,
            None,
            Some(machine.clone()),
        )?;
        let prompt = self
            .build_turn_prompt(room, turn, existing_id.is_some(), prompt_refresh_handover)
            .await?;
        let by_str = if turn.from_owner {
            by::PERSON
        } else {
            by::ASSISTANT
        };
        Ok(PreparedTurn {
            machine,
            hut_label,
            cwd: pinned.cwd,
            worktree: pinned.worktree,
            kept,
            existing_id,
            prompt_fingerprint,
            prev_compacted_at,
            permission,
            token,
            prompt,
            by_str,
        })
    }

    async fn invalidate_on_prompt_change(
        &self,
        room: RoomId,
        current_agent: &str,
        machine: &str,
        prompt_fingerprint: Option<&str>,
        kept: &mut KeptSession,
    ) -> Result<(Option<String>, bool), RunnerTurnError> {
        let Some(old_id) = kept.huts.get(machine).cloned() else {
            return Ok((None, false));
        };
        let Some(now_fp) = prompt_fingerprint else {
            return Ok((Some(old_id), false));
        };
        if kept.hut_prompt_hashes.get(machine).map(String::as_str) == Some(now_fp) {
            return Ok((Some(old_id), false));
        }
        tracing::info!(
            %room,
            agent = current_agent,
            %machine,
            "agent system prompt changed: reopening warm hut session with handover history"
        );
        self.active().remove(&room);
        kept.huts.remove(machine);
        kept.hut_prompt_hashes.remove(machine);
        self.parts.settings.set(&kept_key(room), kept).await?;
        self.clear_room_context(room).await;
        drop(
            self.parts
                .api
                .call(
                    machine,
                    Verb::Post,
                    &format!("/sessions/{old_id}/stop"),
                    None,
                )
                .await,
        );
        Ok((None, true))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "persists room, active agent, hut session, and applied compute state together"
    )]
    async fn record_active_session(
        &self,
        room: RoomId,
        agent: &opensecond_core::agents::AgentId,
        machine: &str,
        session_id: &str,
        prompt_fingerprint: Option<String>,
        applied: Applied,
        kept: &mut KeptSession,
        live: &LiveSink,
    ) -> Result<(), DbError> {
        kept.agent = Some(agent.as_str().to_owned());
        kept.machine = Some(machine.to_owned());
        kept.account = applied.account;
        kept.effort = applied.effort;
        kept.model = applied.model;
        kept.huts.insert(machine.to_owned(), session_id.to_owned());
        match prompt_fingerprint {
            Some(hash) => {
                kept.hut_prompt_hashes.insert(machine.to_owned(), hash);
            }
            None => {
                kept.hut_prompt_hashes.remove(machine);
            }
        }
        live.set_executed_target(crate::services::talk::ExecutedTarget::Hut {
            machine: machine.to_owned(),
            session: Some(session_id.to_owned()),
        });
        self.parts.settings.set(&kept_key(room), kept).await?;
        self.active().insert(
            room,
            ActiveSession {
                machine: machine.to_owned(),
                session_id: session_id.to_owned(),
                used_at: self.parts.clock.now(),
                dropped: None,
            },
        );
        Ok(())
    }

    async fn turn_permission(
        &self,
        machine: &str,
        from_owner: bool,
    ) -> Result<Option<Permission>, RunnerTurnError> {
        if from_owner {
            Ok(Some(Permission::Ask))
        } else if self.parts.targets.unattended_allowed(machine).await? {
            Ok(None)
        } else {
            Ok(Some(Permission::DontAsk))
        }
    }

    async fn build_turn_prompt(
        &self,
        room: RoomId,
        turn: &Turn,
        has_existing: bool,
        prompt_refresh_handover: bool,
    ) -> Result<String, RunnerTurnError> {
        let target_handover = self.parts.targets.take_handover(room);
        if !(target_handover || prompt_refresh_handover) || has_existing {
            return Ok(turn.prompt.clone());
        }
        let card_block = if let Some(nodes) = self.nodes.get() {
            match nodes.card(room).await {
                Ok(resp) => resp
                    .card
                    .map(|c| format!("Node card:\n{}", c.summary.trim())),
                Err(error) => {
                    tracing::warn!(%room, %error, "node card could not be read for handover");
                    None
                }
            }
        } else {
            None
        };
        let mut recent: Vec<(String, String)> = self
            .parts
            .messages
            .page(room, HistoryQuery::default())
            .await?
            .into_iter()
            .filter(|m| m.id != turn.said.id)
            .rev()
            .take(opensecond_core::tree::MAX_RECENT_MESSAGES)
            .map(speaker_line)
            .collect();
        recent.reverse();
        let history_block = if target_handover {
            handover_prompt(&recent)
        } else {
            prompt_refresh_handover_block(&recent)
        };
        let prefix = match (card_block, history_block.is_empty()) {
            (Some(card), false) => format!("{card}\n\n{history_block}"),
            (Some(card), true) => card,
            (None, false) => history_block,
            (None, true) => String::new(),
        };
        if prefix.is_empty() {
            Ok(turn.prompt.clone())
        } else {
            Ok(format!("{prefix}\n\n{}", turn.prompt))
        }
    }

    async fn resolve_turn_compute(
        &self,
        room: RoomId,
        agent: Option<&opensecond_core::agents::AgentId>,
        is_event: bool,
    ) -> Result<Applied, RunnerTurnError> {
        if let Some(compute) = self.compute.get() {
            match compute
                .resolve_chat(crate::services::compute::roles::ChatAsk {
                    room,
                    agent,
                    event: is_event,
                })
                .await
            {
                Ok(Some(resolved)) => {
                    let target = resolved.decision.selected;
                    let is_acp = target.driver == ComputeDriverKind::Acp;
                    let effort = (!is_acp)
                        .then(|| resolved.options.get(models::REASONING).cloned())
                        .flatten();
                    let account = (!is_acp).then_some(target.instance_id);
                    return Ok(Applied {
                        account,
                        effort,
                        model: Some(target.model),
                    });
                }
                Err(crate::services::compute::ComputeError::Routing(err))
                    if matches!(
                        err,
                        opensecond_core::compute::RoutingError::NoPermittedTargetsInSpace { .. }
                    ) || compute
                        .agent_strict_provider(room, agent)
                        .await
                        .unwrap_or(false) =>
                {
                    return Err(RunnerTurnError::Msg(err.to_string()));
                }
                Ok(None) | Err(_) => {}
            }
        }
        let choice = self.parts.models.of(room).await?.map(|(c, _)| c);
        let model = choice.as_ref().map(|c| c.model.clone());
        let is_claude = choice
            .as_ref()
            .is_none_or(|c| c.provider == Provider::Claude);
        let account = if is_claude {
            choice.and_then(|c| c.account)
        } else {
            None
        };
        Ok(Applied {
            account,
            effort: None,
            model,
        })
    }

    async fn sync_existing_session_settings(
        &self,
        machine: &str,
        id: &str,
        previous: &Applied,
        target: &Applied,
        timing: &TurnTiming,
    ) -> (Option<String>, Duration) {
        let mut applied_model = previous.model.clone();
        let mut set_model_elapsed = Duration::ZERO;
        if let Some(target_model) = target.model.as_deref()
            && previous.model.as_deref() != Some(target_model)
        {
            let set_model_start = tokio::time::Instant::now();
            match self
                .parts
                .api
                .call(
                    machine,
                    Verb::Post,
                    &format!("/sessions/{id}/settings"),
                    Some(json!({ "model": target_model })),
                )
                .await
            {
                Ok(_) => {
                    let elapsed = set_model_start.elapsed();
                    timing.record_set_model(elapsed);
                    set_model_elapsed = elapsed;
                    applied_model = Some(target_model.to_owned());
                }
                Err(err) => tracing::warn!(
                    %machine,
                    session = %id,
                    model = %target_model,
                    %err,
                    "failed updating hut session model before turn"
                ),
            }
        }
        for (field, prev, next) in [
            (
                "account",
                previous.account.as_deref(),
                target.account.as_deref(),
            ),
            (
                "effort",
                previous.effort.as_deref(),
                target.effort.as_deref(),
            ),
        ] {
            if let Some(value) = next
                && prev != Some(value)
                && let Err(err) = self
                    .parts
                    .api
                    .call(
                        machine,
                        Verb::Post,
                        &format!("/sessions/{id}/settings"),
                        Some(json!({ field: value })),
                    )
                    .await
            {
                tracing::warn!(
                    %machine,
                    session = %id,
                    field,
                    value,
                    %err,
                    "failed updating hut session setting before turn"
                );
            }
        }
        (applied_model, set_model_elapsed)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "dispatches to an existing or new runner room session, its account and effort \
                  brought up to date first"
    )]
    async fn dispatch_turn(
        &self,
        room: RoomId,
        agent: Option<&opensecond_core::agents::AgentId>,
        is_event: bool,
        is_guest: bool,
        machine: &str,
        cwd: &str,
        worktree: bool,
        existing_id: Option<&str>,
        previous: Applied,
        prompt: &str,
        by_str: &str,
        files: &[crate::services::uploads::Attachment],
        token: &str,
        permission: Option<Permission>,
        timing: &TurnTiming,
    ) -> Result<(String, String, Applied, bool, Duration), RunnerTurnError> {
        let target = self.resolve_turn_compute(room, agent, is_event).await?;
        let Some(id) = existing_id else {
            let system = self.room_system_prompt(room, agent, is_guest).await?;
            let (sid, tid) = self
                .open_and_send(
                    room,
                    machine,
                    cwd,
                    worktree,
                    prompt,
                    by_str,
                    files,
                    (target.model.as_deref(), target.effort.as_deref()),
                    target.account.as_deref(),
                    system.as_deref(),
                    token,
                    None,
                    permission,
                )
                .await?;
            return Ok((sid, tid, target, true, Duration::ZERO));
        };
        let (applied_model, set_model_elapsed) = self
            .sync_existing_session_settings(machine, id, &previous, &target, timing)
            .await;
        match self
            .send_existing(
                machine,
                id,
                prompt,
                by_str,
                files,
                token,
                permission.clone(),
            )
            .await
        {
            Ok(tid) => Ok((
                id.to_owned(),
                tid,
                Applied {
                    account: target.account,
                    effort: target.effort,
                    model: applied_model,
                },
                false,
                set_model_elapsed,
            )),
            Err(RunnerError::Refused(_)) => {
                self.clear_room_context(room).await;
                let system = self.room_system_prompt(room, agent, is_guest).await?;
                let (sid, tid) = self
                    .open_and_send(
                        room,
                        machine,
                        cwd,
                        worktree,
                        prompt,
                        by_str,
                        files,
                        (target.model.as_deref(), target.effort.as_deref()),
                        target.account.as_deref(),
                        system.as_deref(),
                        token,
                        None,
                        permission,
                    )
                    .await?;
                Ok((sid, tid, target, true, set_model_elapsed))
            }
            Err(err) => Err(err.into()),
        }
    }

    async fn finish_turn_stream(
        &self,
        room: RoomId,
        kept: KeptSession,
        turn_id: String,
        stream_result: Result<Option<String>, RunnerTurnError>,
    ) -> Result<Option<String>, RunnerTurnError> {
        match stream_result {
            Ok(Some(text)) => {
                if let Some(entry) = self.active().get_mut(&room) {
                    entry.used_at = self.parts.clock.now();
                    entry.dropped = None;
                }
                let mut latest_kept = self
                    .parts
                    .settings
                    .get(&kept_key(room))
                    .await?
                    .unwrap_or(kept);
                if latest_kept.last_turn.as_deref() == Some(&turn_id) {
                    return Ok(None);
                }
                latest_kept.last_turn = Some(turn_id);
                self.parts
                    .settings
                    .set(&kept_key(room), &latest_kept)
                    .await?;
                Ok(Some(text))
            }
            Ok(None) => {
                if let Some(entry) = self.active().get_mut(&room) {
                    entry.used_at = self.parts.clock.now();
                }
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "sending a turn passes room context, files, token, and permission together"
    )]
    async fn send_existing(
        &self,
        machine: &str,
        session_id: &str,
        prompt: &str,
        by_who: &str,
        files: &[crate::services::uploads::Attachment],
        token: &str,
        permission: Option<Permission>,
    ) -> Result<String, RunnerError> {
        if !files.is_empty()
            && let Ok(sid) = SessionId::parse(session_id)
        {
            for att in files {
                if let Err(error) = self
                    .parts
                    .transfer
                    .push(machine, &sid, &att.path.to_string_lossy(), by_who)
                    .await
                {
                    tracing::warn!(%machine, session = %session_id, %error, "failed pushing attachment to hut session");
                }
            }
        }
        let payload = SendToSession {
            text: Some(prompt.to_owned()),
            files: Vec::new(),
            token: Some(token.to_owned()),
            permission,
        };
        let mut body = serde_json::to_value(&payload)
            .map_err(|e| RunnerError::Local(format!("serialize send body: {e}")))?;
        if let Some(obj) = body.as_object_mut() {
            obj.insert("prompt".to_owned(), Value::String(prompt.to_owned()));
            obj.insert("by".to_owned(), Value::String(by_who.to_owned()));
        }
        let resp = self
            .parts
            .api
            .call(
                machine,
                Verb::Post,
                &format!("/sessions/{session_id}/send"),
                Some(body),
            )
            .await?;
        resp.get("turn")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| RunnerError::Refused("runner did not return a turn id".to_owned()))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "opening a room session maps NewSession fields cleanly"
    )]
    async fn open_and_send(
        &self,
        room: RoomId,
        machine: &str,
        cwd: &str,
        worktree: bool,
        prompt: &str,
        by_who: &str,
        files: &[crate::services::uploads::Attachment],
        (model, effort): (Option<&str>, Option<&str>),
        account: Option<&str>,
        system: Option<&str>,
        token: &str,
        resume: Option<&str>,
        permission: Option<Permission>,
    ) -> Result<(String, String), RunnerTurnError> {
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_owned(), TOKEN_HEADER_VALUE.to_owned());
        headers.insert(SESSION_HEADER.to_owned(), SESSION_HEADER_VALUE.to_owned());
        let mcp = BTreeMap::from([(
            SERVER_NAME.to_owned(),
            McpEntry {
                kind: Some("http".to_owned()),
                url: self.parts.mcp_url.clone(),
                headers,
            },
        )]);
        let open_prompt = if files.is_empty() { prompt } else { "" };
        let mut obj = serde_json::Map::new();
        obj.insert(
            "kind".to_owned(),
            Value::String(SessionKind::Room.to_string()),
        );
        obj.insert("room".to_owned(), json!(room_to_api(room).get()));
        obj.insert("cwd".to_owned(), Value::String(cwd.to_owned()));
        if worktree {
            obj.insert("worktree".to_owned(), Value::Bool(true));
        }
        if !open_prompt.is_empty() {
            obj.insert("text".to_owned(), Value::String(open_prompt.to_owned()));
            obj.insert("prompt".to_owned(), Value::String(open_prompt.to_owned()));
            obj.insert("by".to_owned(), Value::String(by_who.to_owned()));
        }
        if let Some(m) = model {
            obj.insert("model".to_owned(), Value::String(m.to_owned()));
        }
        if let Some(e) = effort {
            obj.insert("effort".to_owned(), Value::String(e.to_owned()));
        }
        if let Some(a) = account.filter(|a| !a.trim().is_empty()) {
            obj.insert("account".to_owned(), Value::String(a.to_owned()));
        }
        if let Some(s) = system.filter(|s| !s.trim().is_empty()) {
            obj.insert("system".to_owned(), Value::String(s.to_owned()));
        }
        obj.insert(
            "mcp".to_owned(),
            serde_json::to_value(mcp).unwrap_or(Value::Null),
        );
        obj.insert("token".to_owned(), Value::String(token.to_owned()));
        if let Some(r) = resume {
            obj.insert("resume".to_owned(), Value::String(r.to_owned()));
        }
        if let Some(p) = &permission {
            obj.insert("permission".to_owned(), Value::String(p.to_string()));
        }

        let resp = self
            .parts
            .api
            .call(machine, Verb::Post, "/sessions", Some(Value::Object(obj)))
            .await?;
        let session_id = resp
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| resp.pointer("/session/id").and_then(Value::as_str))
            .map(str::to_owned)
            .ok_or_else(|| RunnerTurnError::Msg("runner did not return a session id".to_owned()))?;
        if let Some(tid) = resp.get("turn").and_then(Value::as_str)
            && !tid.is_empty()
            && files.is_empty()
        {
            return Ok((session_id, tid.to_owned()));
        }
        let tid = self
            .send_existing(
                machine,
                &session_id,
                prompt,
                by_who,
                files,
                token,
                permission,
            )
            .await?;
        Ok((session_id, tid))
    }

    pub(super) async fn interrupt_remote(&self, machine: &str, session_id: &str) {
        drop(
            self.parts
                .api
                .call(
                    machine,
                    Verb::Post,
                    &format!("/sessions/{session_id}/interrupt"),
                    None,
                )
                .await,
        );
    }

    async fn room_system_prompt(
        &self,
        room: RoomId,
        agent: Option<&opensecond_core::agents::AgentId>,
        is_guest: bool,
    ) -> Result<Option<String>, DbError> {
        let Some(weak) = self.assistant.get() else {
            return Ok(None);
        };
        let Some(assistant) = weak.upgrade() else {
            return Ok(None);
        };
        match agent {
            Some(agent) => assistant.room_prompt_for(room, agent, is_guest).await,
            None if is_guest => Ok(None),
            None => assistant.room_prompt(room).await,
        }
    }

    async fn room_prompt_fingerprint(
        &self,
        room: RoomId,
        agent: Option<&opensecond_core::agents::AgentId>,
        is_guest: bool,
    ) -> Result<Option<String>, DbError> {
        let Some(agent) = agent else {
            return Ok(None);
        };
        let Some(weak) = self.assistant.get() else {
            return Ok(None);
        };
        let Some(assistant) = weak.upgrade() else {
            return Ok(None);
        };
        assistant
            .room_prompt_fingerprint(room, agent, is_guest)
            .await
    }
}

fn prompt_refresh_handover_block(recent: &[(String, String)]) -> String {
    let start = recent
        .len()
        .saturating_sub(opensecond_core::room_target::HANDOVER_MESSAGES);
    let body: Vec<String> = recent[start..]
        .iter()
        .filter_map(|(who, text)| {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| format!("{who}: {trimmed}"))
        })
        .collect();
    if body.is_empty() {
        return String::new();
    }
    format!(
        "(Continuing this room's conversation in a refreshed session after an agent prompt update. Here are the latest messages before this turn:)\n\n{}\n\n",
        body.join("\n")
    )
}
