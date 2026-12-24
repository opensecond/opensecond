//! Scoped `/mcp/runner` execution token lease issuance, binding, and revocation.

use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use serde_json::{Map, Value};

use super::RunnerService;

impl RunnerService {
    /// Issues a durable per-session `CodingRunner` lease and writes `meta.mcp.opensecond`.
    pub(super) async fn issue_runner_mcp_lease(
        &self,
        machine: &str,
        task_id: Option<TaskId>,
        meta: &mut Map<String, Value>,
    ) -> Option<(
        opensecond_core::Token,
        opensecond_core::agents::AgentId,
        u64,
    )> {
        let tokens = self.execution_tokens.get()?;
        let (actor_agent_id, space_id, scope_id, thread_id, fence_token) =
            if let Some(tid) = task_id {
                let agent = match self.parts.tasks.store().assignee_of_task(tid).await {
                    Ok(Some((_, opensecond_core::task::ThreadAssignee::Agent(id)))) => id,
                    _ => opensecond_core::agents::AgentId::MAIN,
                };
                let room_row = match self.threads.get().map(|t| t.rooms.clone()) {
                    Some(rs) => rs.of_task(tid).await.ok().flatten(),
                    None => None,
                };
                let scope = room_row.as_ref().map_or(RoomId::MAIN, |r| r.id);
                let space = self
                    .parts
                    .tasks
                    .store()
                    .space_of_room(scope)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(opensecond_core::SpaceId::PERSONAL);
                let fence = self
                    .parts
                    .tasks
                    .store()
                    .fence_token_of_task(tid)
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(1);
                (agent, space, scope, room_row.map(|r| r.id), fence)
            } else {
                (
                    opensecond_core::agents::AgentId::MAIN,
                    opensecond_core::SpaceId::PERSONAL,
                    RoomId::MAIN,
                    None,
                    1,
                )
            };
        let lane = match thread_id {
            Some(tid) => opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                thread_id: tid,
                agent_id: actor_agent_id.clone(),
            },
            None => opensecond_core::execution::ExecutionLaneKey::Channel {
                scope_id,
                agent_id: actor_agent_id.clone(),
            },
        };
        let is_guest = if actor_agent_id.is_main() {
            false
        } else {
            match self.threads.get().map(|t| &t.scopes) {
                Some(scopes) => scopes
                    .roster(scope_id)
                    .await
                    .ok()
                    .and_then(|r| r.into_iter().find(|e| e.agent == actor_agent_id))
                    .is_some_and(|e| e.role.is_guest()),
                None => false,
            }
        };
        let identity = opensecond_core::execution::ExecutionIdentity {
            actor_agent_id: actor_agent_id.clone(),
            space_id,
            scope_id,
            thread_id,
            run_id: None,
            session_id: None,
            runtime_kind: opensecond_core::execution::RuntimeKind::CodingRunner,
            policy: opensecond_core::execution::ExecutionPolicy::Coding,
            lane,
            fence_token,
            delegation: None,
            is_guest,
        };
        match tokens
            .issue(
                identity,
                opensecond_core::execution::EndpointKind::Runner,
                task_id,
                Some(machine.to_owned()),
                None,
            )
            .await
        {
            Ok(tok) => {
                self.insert_runner_mcp_entry(meta, tok.as_str(), thread_id);
                Some((tok, actor_agent_id, fence_token))
            }
            Err(error) => {
                tracing::warn!(machine = %machine, %error, "failed to issue durable runner lease");
                None
            }
        }
    }

    /// Resolves the thread or task handle appended to a direct session's opening prompt.
    pub(super) async fn direct_thread_handle(&self, task: Option<TaskId>) -> Option<String> {
        let task = task?;
        match self.threads.get() {
            Some(rt) => match rt.rooms.of_task(task).await {
                Ok(Some(room)) => Some(format!("thread-{}", room.id.get())),
                _ => Some(task.key()),
            },
            None => Some(task.key()),
        }
    }

    /// Inserts the scoped `/mcp/runner` entry into `meta.mcp`.
    fn insert_runner_mcp_entry(
        &self,
        meta: &mut Map<String, Value>,
        token: &str,
        thread_id: Option<RoomId>,
    ) {
        let mut headers = Map::new();
        headers.insert(
            "Authorization".to_owned(),
            Value::String(format!("Bearer {token}")),
        );
        headers.insert(
            opensecond_api::wire::mcp::SESSION_HEADER.to_owned(),
            Value::String(opensecond_api::wire::mcp::SESSION_HEADER_VALUE.to_owned()),
        );
        if let Some(tid) = thread_id {
            headers.insert(
                opensecond_api::wire::mcp::THREAD_HEADER.to_owned(),
                Value::String(format!("thread-{}", tid.get())),
            );
        }
        let mut entry = Map::new();
        entry.insert("type".to_owned(), Value::String("http".to_owned()));
        let base = self
            .mcp_base_url
            .get()
            .map_or("http://127.0.0.1", String::as_str);
        entry.insert(
            "url".to_owned(),
            Value::String(format!(
                "{}{}",
                base.trim_end_matches('/'),
                opensecond_api::paths::MCP_RUNNER
            )),
        );
        entry.insert("headers".to_owned(), Value::Object(headers));
        let mut mcp_map = meta
            .get("mcp")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        mcp_map.insert(
            opensecond_api::wire::mcp::SERVER_NAME.to_owned(),
            Value::Object(entry),
        );
        meta.insert("mcp".to_owned(), Value::Object(mcp_map));
    }

    /// Binds the opened runner `session_id` onto the lease and stamps thread attribution.
    pub(super) async fn finalize_runner_mcp_lease(
        &self,
        machine: &str,
        session_id: &str,
        lease: Option<(
            opensecond_core::Token,
            opensecond_core::agents::AgentId,
            u64,
        )>,
    ) {
        let (Some(tokens), Some((tok, actor_agent_id, fence_token))) =
            (self.execution_tokens.get(), lease)
        else {
            return;
        };
        if let Err(error) = tokens.bind_session(tok.as_str(), session_id).await {
            tracing::warn!(session = %session_id, %error, "failed to bind session to runner lease");
        }
        if let Err(error) = self
            .parts
            .threads
            .set_attribution(machine, session_id, &actor_agent_id, fence_token)
            .await
        {
            tracing::warn!(session = %session_id, %error, "failed to stamp thread attribution");
        }
    }

    /// Revokes an issued lease when opening the runner session fails.
    pub(super) async fn revoke_runner_mcp_lease(
        &self,
        lease: Option<(
            opensecond_core::Token,
            opensecond_core::agents::AgentId,
            u64,
        )>,
    ) {
        if let (Some(tokens), Some((tok, _, _))) = (self.execution_tokens.get(), lease) {
            tokens.revoke_token(tok.as_str()).await;
        }
    }
}
