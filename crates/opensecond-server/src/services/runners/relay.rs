//! Live SSE relay, transcript enrichment, and plain-text session reading.

use std::sync::PoisonError;

use futures_util::StreamExt as _;
use jiff::Timestamp;
use opensecond_api::live::TurnEndReason;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

use super::RunnerService;
use super::parse::{form, js, step_line, text, truthy};
use super::types::{LiveRelay, RunnerThreads, SessionError, SessionId};
use crate::convert::timestamp_to_api;
use crate::services::live_steps::Activity;
use crate::services::runner_api::{ByteStream, Verb};
use crate::services::talk::LiveSink;

struct RelayTask {
    rt: RunnerThreads,
    machine: String,
    session_id: String,
    room: RoomId,
    task: TaskId,
    runner_turn: String,
    live_turn: u64,
    cancel: CancellationToken,
}

impl RunnerService {
    #[expect(
        clippy::too_many_arguments,
        reason = "spawns one live SSE relay per active (thread_room, session, turn)"
    )]
    pub(super) fn start_live_relay(
        &self,
        rt: &RunnerThreads,
        machine: &str,
        session_id: &str,
        room: RoomId,
        task: TaskId,
        runner_turn: &str,
        at: Timestamp,
    ) {
        let key = (room, session_id.to_owned());
        {
            let relays = self
                .live_relays
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(existing) = relays.get(&key)
                && (existing.runner_turn == runner_turn || runner_turn.is_empty())
            {
                return;
            }
        }
        let previous = self
            .live_relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        if let Some(prev) = previous {
            prev.cancel.cancel();
            rt.live
                .end_turn(room, Some(prev.live_turn), TurnEndReason::Idle, None);
        }
        let live_turn = rt
            .live
            .begin_turn(room, timestamp_to_api(at), Some("Starting".to_owned()));
        let cancel = CancellationToken::new();
        self.live_relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                key,
                LiveRelay {
                    runner_turn: runner_turn.to_owned(),
                    live_turn,
                    cancel: cancel.clone(),
                },
            );
        let this = self.clone();
        let job = RelayTask {
            rt: rt.clone(),
            machine: machine.to_owned(),
            session_id: session_id.to_owned(),
            room,
            task,
            runner_turn: runner_turn.to_owned(),
            live_turn,
            cancel,
        };
        tokio::spawn(async move { this.pump_live_relay(job).await });
    }

    async fn pump_live_relay(self, job: RelayTask) {
        let key = (job.room, job.session_id.clone());
        let path = format!("/sessions/{}/live?after=0", job.session_id);
        let mut stream = match self.parts.api.stream(&job.machine, &path).await {
            Ok(stream) => stream,
            Err(error) => {
                tracing::debug!(machine = %job.machine, session = %job.session_id, %error, "runner live relay unavailable");
                self.remove_live_relay_if(&key, job.live_turn);
                return;
            }
        };
        let sink =
            LiveSink::new(job.rt.live.clone(), job.room).with_private(job.rt.private.clone());
        let mut activity = Activity::new(sink.clone());
        activity.set_session(&job.session_id);
        let mut buf: Vec<u8> = Vec::new();
        let mut last_text = String::new();
        let mut end_outcome: Option<String> = None;
        loop {
            let next = tokio::select! {
                () = job.cancel.cancelled() => break,
                item = stream.next() => item,
            };
            let Some(Ok(bytes)) = next else {
                break;
            };
            buf.extend_from_slice(&bytes);
            let mut questions = Vec::new();
            crate::services::traces::drain_runner_live_sse(
                &mut buf,
                &job.runner_turn,
                &mut activity,
                &mut last_text,
                &mut end_outcome,
                &mut questions,
            );
            for question in questions {
                let q_turn = question
                    .get("turn")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!job.runner_turn.is_empty()).then_some(job.runner_turn.as_str()));
                let _ = self
                    .mirror_session_question(
                        &job.rt,
                        job.room,
                        job.task,
                        &job.session_id,
                        q_turn,
                        &question,
                        Some(job.live_turn),
                        self.parts.clock.now(),
                    )
                    .await;
            }
            if end_outcome.is_some() {
                break;
            }
        }
        activity.finish();
        if !job.cancel.is_cancelled()
            && !job.runner_turn.is_empty()
            && let Some(trace) = sink.take_trace()
        {
            self.relay_traces
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert((job.room, job.runner_turn), trace);
        }
        self.remove_live_relay_if(&key, job.live_turn);
    }

    pub(super) fn stop_live_relay(&self, room: RoomId, session_id: &str) -> Option<u64> {
        let key = (room, session_id.to_owned());
        let relay = self
            .live_relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key)?;
        relay.cancel.cancel();
        Some(relay.live_turn)
    }

    fn remove_live_relay_if(&self, key: &(RoomId, String), live_turn: u64) {
        let mut relays = self
            .live_relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if relays
            .get(key)
            .is_some_and(|relay| relay.live_turn == live_turn)
        {
            relays.remove(key);
        }
    }

    /// The transcript of the session `id`: the runner's, `after` the step it names and at most
    /// `limit` of them, its head with what the server knows of it added.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Malformed`] when the runner's answer has no
    /// session.
    pub async fn transcript(
        &self,
        id: &SessionId,
        after: &str,
        limit: &str,
    ) -> Result<Map<String, Value>, SessionError> {
        let machine = self.machine_of(id).await?;
        let query = form(&[("after", after), ("limit", limit)]);
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Get,
                &format!("/sessions/{id}/transcript?{query}"),
                None,
            )
            .await?;
        let Value::Object(mut answer) = answer else {
            return Err(SessionError::Malformed(
                "the runner's transcript is not an object".to_owned(),
            ));
        };
        let Some(Value::Object(mut head)) = answer.remove("session") else {
            return Err(SessionError::Malformed(
                "the runner's transcript has no session".to_owned(),
            ));
        };
        head.insert("place".to_owned(), Value::String(self.place(&machine)));
        let account = head
            .get("account")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let name = self.account_name(&machine, account.as_deref()).await?;
        head.insert(
            "accountName".to_owned(),
            name.map_or(Value::Null, Value::String),
        );
        if let Some(mine) = self.parts.store.get(&machine, id.as_str()).await? {
            let accounts = self.parts.usage.all().await?;
            let tasks = if self.parts.tasks.keeps_plans() || self.threads.get().is_some() {
                self.parts.tasks.session_tasks(id.as_str()).await?
            } else {
                Vec::new()
            };
            let thread_room = if let Some(rt) = self.threads.get()
                && !tasks.is_empty()
            {
                let rooms = rt.rooms.of_tasks(&tasks).await?;
                tasks.iter().find_map(|tid| rooms.get(tid).map(|r| r.id))
            } else {
                None
            };
            let row = self.row(&mine, &accounts, Some(&tasks), thread_room);
            head.insert("accountName".to_owned(), json!(row.account_name));
            head.insert("tasks".to_owned(), json!(row.tasks));
            head.insert("doing".to_owned(), json!(row.doing));
            head.insert("project".to_owned(), json!(row.project));
            head.insert("threadRoom".to_owned(), json!(row.thread_room));
        }
        answer.insert("session".to_owned(), Value::Object(head));
        if !answer.get("events").is_some_and(Value::is_array) {
            answer.insert("events".to_owned(), Value::Array(Vec::new()));
        }
        Ok(answer)
    }

    /// The session `id`'s live stream from its runner, from the step after `after`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn live(&self, id: &SessionId, after: &str) -> Result<ByteStream, SessionError> {
        let machine = self.machine_of(id).await?;
        let after = after
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        let path = format!(
            "/sessions/{id}/live?after={}",
            opensecond_core::machine::num(after.trunc())
        );
        Ok(self.parts.api.stream(&machine, &path).await?)
    }

    /// The `session_read` tool: the session `id`'s last `limit` steps, plainly, after a line
    /// about it.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Malformed`] when the transcript has no steps.
    pub async fn read(&self, id: &SessionId, limit: usize) -> Result<String, SessionError> {
        let machine = self.machine_of(id).await?;
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Get,
                &format!("/sessions/{id}/transcript?limit={}", limit.min(400)),
                None,
            )
            .await?;
        let Some(events) = answer.get("events").and_then(Value::as_array) else {
            return Err(SessionError::Malformed(
                "the runner's transcript has no steps".to_owned(),
            ));
        };
        let lines: Vec<String> = events.iter().filter_map(step_line).collect();
        let head = answer.get("session").unwrap_or(&Value::Null);
        let account = self
            .account_name(&machine, head.get("account").and_then(Value::as_str))
            .await?
            .unwrap_or_else(|| "null".to_owned());
        let running = if truthy(head.get("running")) {
            ", running"
        } else {
            ""
        };
        let direct = if truthy(head.pointer("/meta/direct")) {
            " (the person's own session)"
        } else {
            ""
        };
        let branch = text(head, "branch")
            .filter(|branch| !branch.is_empty())
            .map_or_default(|branch| format!(" (branch {branch})"));
        Ok(format!(
            "{} [{}{running}]{direct} on the {}'s runner, account {account}, in {}{branch}\n{}",
            js(head.get("title")),
            js(head.get("status")),
            self.place(&machine),
            js(head.get("cwd")),
            lines.join("\n")
        ))
    }
}
