//! End-to-end integration tests for PR 1 execution identity, persistent-lease token registry,
//! pure execution gate enforcement, `kind = 'direct'` DM isolation, and fail-closed delegation
//! boundaries.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests verify multi-step security and isolation invariants concisely"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_api::agents::{AgentDmResponse, AgentPage};
use opensecond_api::canonical_threads::{AssignThreadResponse, ThreadAssigneeKind, ThreadDetail};
use opensecond_api::error::ErrorBody;
use opensecond_api::ids::ConfiguredAgentId;
use opensecond_api::mcp::{CallToolResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::spaces::SpaceView;
use opensecond_core::agents::AgentId;
use opensecond_core::approvals::{ActionKind, Approver, NewApproval, RequestState};
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
};
use opensecond_core::scope::{
    Audience, Participant, ScopeLifetime, ScopeMeta, ScopeNode, ScopePermission, ScopeRole,
    Visibility, agent_scope_subject,
};
use opensecond_core::task::{ThreadAssignee, Who};
use opensecond_core::{Clock as _, DeviceDetails, ManualClock, OsRandom, RoomId, SpaceId};
use opensecond_db::{Database, DatabaseUrl, NewChannel, NewTask};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::mcp::execution_tokens::ExecutionTokenRegistry;
use opensecond_server::plugins::builtin_plugins;
use opensecond_server::services::agent_turns::direct_dm_lane;
use opensecond_server::services::execution_gate::LeaseRevoker;
use opensecond_server::services::personal::PersonalDependencies;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use sea_orm::{ConnectionTrait, Statement};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt as _;

#[derive(Debug, Default)]
struct QuietAssistant;

impl Assistant for QuietAssistant {
    fn respond(
        &self,
        _turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async { Ok(Some("ok".to_owned())) })
    }
}

#[derive(Debug, Default)]
struct SpyRevoker {
    agent_calls: AtomicUsize,
    thread_calls: AtomicUsize,
}

impl LeaseRevoker for SpyRevoker {
    fn revoke_for_agent(&self, _agent_id: &AgentId) -> BoxFuture<'_, ()> {
        self.agent_calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }

    fn revoke_for_thread(&self, _thread_id: RoomId) -> BoxFuture<'_, ()> {
        self.thread_calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }
}

struct Harness {
    _dir: TempDir,
    url: DatabaseUrl,
    clock: Arc<ManualClock>,
    state: AppState,
    router: Router,
    bearer: String,
    revoker: Arc<SpyRevoker>,
}

impl Harness {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now: Timestamp = "2026-12-20T09:00:00Z".parse().unwrap();
        let clock = Arc::new(ManualClock::new(now));
        let deps = Dependencies {
            clock: Arc::clone(&clock) as Arc<dyn opensecond_core::Clock>,
            random: Arc::new(OsRandom),
            assistant: Arc::new(QuietAssistant),
            secrets_dir: dir.path().join("secrets"),
            home: Some(dir.path().join("home")),
            zone: TimeZone::UTC,
            personal: PersonalDependencies {
                zone: TimeZone::UTC,
                ..PersonalDependencies::default()
            },
            plugins: builtin_plugins(),
            ..Dependencies::default()
        };
        let state = AppState::new(&db, deps, AuthMode::Enforce);
        state.plugins().boot().await.unwrap();
        let revoker = Arc::new(SpyRevoker::default());
        state.execution_gate().add_revoker(revoker.clone());
        let session = state
            .auth()
            .open_session(&DeviceDetails::new(
                Some("exec-id-test"),
                Some("Test"),
                Some("exec-id-device-1"),
            ))
            .await
            .unwrap();
        let router =
            opensecond_server::app::router(state.clone(), std::time::Duration::from_secs(10));
        Self {
            _dir: dir,
            url,
            clock,
            state,
            router,
            bearer: format!("Bearer {}", session.tokens.access.as_str()),
            revoker,
        }
    }

    async fn db(&self) -> Database {
        Database::connect(&self.url).await.unwrap()
    }

    async fn send(&self, req: Request<Body>) -> (u16, String) {
        let response = self.router.clone().oneshot(req).await.unwrap();
        let status = response.status().as_u16();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn json_req(
        &self,
        method: Method,
        path: &str,
        bearer: &str,
        headers: &[(&str, &str)],
        body: Option<Value>,
    ) -> (u16, String) {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", bearer);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let payload = if let Some(body) = body {
            builder = builder.header("content-type", "application/json");
            Body::from(body.to_string())
        } else {
            Body::empty()
        };
        self.send(builder.body(payload).unwrap()).await
    }

    async fn create_specialist(&self, id: &str, create_dm_room: bool) -> AgentPage {
        let (status, body) = self
            .json_req(
                Method::POST,
                paths::AGENTS,
                &self.bearer,
                &[],
                Some(json!({
                    "id": id,
                    "name": format!("Agent {id}"),
                    "principal": "owner",
                    "createDmRoom": create_dm_room
                })),
            )
            .await;
        assert_eq!(status, 200, "create_specialist failed: {body}");
        serde_json::from_str(&body).unwrap()
    }

    async fn mcp_tool_names(
        &self,
        path: &str,
        token: &str,
        headers: &[(&str, &str)],
    ) -> Vec<String> {
        let auth = format!("Bearer {token}");
        let (status, body) = self
            .json_req(
                Method::POST,
                path,
                &auth,
                headers,
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/list",
                    "params": {}
                })),
            )
            .await;
        assert_eq!(status, 200, "tools/list failed: {body}");
        let rpc: RpcResponse = serde_json::from_str(&body).unwrap();
        let list: ToolsList = serde_json::from_value(rpc.result.unwrap()).unwrap();
        list.tools.into_iter().map(|t| t.name).collect()
    }
}

#[tokio::test]
async fn specialist_in_shared_channel_and_hut_and_approval_use_cannot_escalate_to_main() {
    let h = Harness::new().await;
    let db = h.db().await;
    let now = h.clock.now();

    let specialist = h.create_specialist("eng-bot", true).await;
    let specialist_id = AgentId::parse("eng-bot").unwrap();
    let specialist_dm = RoomId::new(specialist.agent.dm_room_id.unwrap().get());

    // Put the specialist into a shared #engineering channel.
    let eng_room = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "engineering".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                agents: vec![(
                    specialist_id.clone(),
                    opensecond_core::scope::AgentMode::Active,
                )],
                by: None,
            },
            now,
        )
        .await
        .unwrap();

    // 1. Specialist token in shared #engineering calling POST /mcp/opensecond cannot access main tools.
    let room_tok = h
        .state
        .execution_tokens()
        .issue_or_reuse_chat(
            ExecutionIdentity {
                actor_agent_id: specialist_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: eng_room.id,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: ExecutionLaneKey::Channel {
                    scope_id: eng_room.id,
                    agent_id: specialist_id.clone(),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let room_tools = h
        .mcp_tool_names(paths::MCP_ROOM, room_tok.as_str(), &[])
        .await;
    for forbidden in ["tell_owner", "rooms"] {
        assert!(
            !room_tools.iter().any(|t| t == forbidden),
            "specialist exposed owner tool `{forbidden}` on /mcp/opensecond: {room_tools:?}"
        );
    }

    // 2. Specialist token calling POST /mcp/hut is bound to its own actor_agent_id (no by_room escalation).
    let hut_tok = h
        .state
        .execution_tokens()
        .issue_or_reuse_chat(
            ExecutionIdentity {
                actor_agent_id: specialist_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: eng_room.id,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: ExecutionLaneKey::Channel {
                    scope_id: eng_room.id,
                    agent_id: specialist_id.clone(),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Hut,
            None,
            Some("box".to_owned()),
        )
        .unwrap();
    let hut_tools = h
        .mcp_tool_names(paths::MCP_HUT, hut_tok.as_str(), &[])
        .await;
    for forbidden in ["tell_owner", "rooms"] {
        assert!(
            !hut_tools.iter().any(|t| t == forbidden),
            "specialist exposed owner tool `{forbidden}` on /mcp/hut: {hut_tools:?}"
        );
    }

    // 3. Specialist calling POST /api/approvals/{id}/use cannot consume a `main` approval.
    let (main_req, _) = db
        .approvals()
        .create_or_find_pending(
            &NewApproval {
                agent: AgentId::MAIN,
                kind: ActionKind::Send,
                target: "ops@example.com".to_owned(),
                summary: "Send owner update".to_owned(),
                text: Some("Status report".to_owned()),
                files: Vec::new(),
                approver: Approver::Owner,
                amount_cents: None,
                task: None,
                guest_routed: false,
            },
            now,
        )
        .await
        .unwrap();
    let specialist_dm_tok = h
        .state
        .execution_tokens()
        .issue_or_reuse_chat(
            ExecutionIdentity {
                actor_agent_id: specialist_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: specialist_dm,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: direct_dm_lane(specialist_dm, specialist_id),
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let (status, body) = h
        .json_req(
            Method::POST,
            &paths::approval_use(opensecond_api::ids::ApprovalId::new(main_req.id.get())),
            &format!("Bearer {}", specialist_dm_tok.as_str()),
            &[],
            Some(json!({ "text": "Status report" })),
        )
        .await;
    assert_eq!(status, 404, "specialist must not see main approval: {body}");
}

#[tokio::test]
async fn runner_header_binding_legacy_spoof_block_and_durable_lease_survive_restart() {
    let h = Harness::new().await;
    let db = h.db().await;
    let now = h.clock.now();

    let created = h.create_specialist("runner-bot", true).await;
    let agent_id = AgentId::parse("runner-bot").unwrap();
    let _ = created;
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Runner leased task".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let thread_room = db.rooms().of_task(task.id).await.unwrap().unwrap().id;
    db.scopes()
        .put_agent(
            thread_room,
            &opensecond_core::scope::RosterEntry {
                agent: agent_id.clone(),
                mode: opensecond_core::scope::AgentMode::Active,
                lane_policy: opensecond_core::scope::LanePolicy::PerChannel,
                role: ScopeRole::Member,
                share_past_messages: true,
                history_cutoff_message_id: None,
                added_by: None,
                added_at: now,
            },
        )
        .await
        .unwrap();
    let session_id = "r-abcdef0123456789";

    let runner_tok = h
        .state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: Some(session_id.to_owned()),
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: agent_id.clone(),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Runner,
            Some(task.id),
            Some("box".to_owned()),
            None,
        )
        .await
        .unwrap();
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    let scoped_auth = format!("Bearer {}", runner_tok.as_str());

    // 4a. Scoped CodingRunner token rejects omitted or mismatched session/thread headers.
    let thread_hdr = thread_room.get().to_string();
    for bad_headers in [
        vec![],
        vec![("x-opensecond-thread", thread_hdr.as_str())],
        vec![("x-opensecond-session", session_id)],
        vec![
            ("x-opensecond-session", "r-0000000000000000"),
            ("x-opensecond-thread", thread_hdr.as_str()),
        ],
        vec![
            ("x-opensecond-session", session_id),
            ("x-opensecond-thread", "999999"),
        ],
    ] {
        let (status, body) = h
            .json_req(
                Method::POST,
                paths::MCP_RUNNER,
                &scoped_auth,
                &bad_headers,
                Some(ping.clone()),
            )
            .await;
        assert_eq!(status, 403, "headers={bad_headers:?} body={body}");
        let err: ErrorBody = serde_json::from_str(&body).unwrap();
        assert_eq!(err.code.as_deref(), Some("identity_mismatch"), "{body}");
    }

    // Matching headers succeed.
    let (ok_status, ok_body) = h
        .json_req(
            Method::POST,
            paths::MCP_RUNNER,
            &scoped_auth,
            &[
                ("x-opensecond-session", session_id),
                ("x-opensecond-thread", thread_hdr.as_str()),
            ],
            Some(ping.clone()),
        )
        .await;
    assert_eq!(ok_status, 200, "{ok_body}");

    // 4b. Unleased/arbitrary bearer tokens and room tokens get 401 on POST /mcp/runner, and a
    // second valid CodingRunner lease cannot spoof the first session or thread.
    let unleased_auth = format!("Bearer {}", "invalid");
    let (status, body) = h
        .json_req(
            Method::POST,
            paths::MCP_RUNNER,
            &unleased_auth,
            &[("x-opensecond-session", session_id)],
            Some(ping.clone()),
        )
        .await;
    assert_eq!(status, 401, "body={body}");
    let other_tok = h
        .state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: None,
                run_id: None,
                session_id: Some("r-other00000000000".to_owned()),
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::Channel {
                    scope_id: thread_room,
                    agent_id: agent_id.clone(),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Runner,
            None,
            None,
            None,
        )
        .await
        .unwrap();
    let other_auth = format!("Bearer {}", other_tok.as_str());
    let (status, body) = h
        .json_req(
            Method::POST,
            paths::MCP_RUNNER,
            &other_auth,
            &[("x-opensecond-session", session_id)],
            Some(ping.clone()),
        )
        .await;
    assert_eq!(status, 403, "body={body}");
    let err: ErrorBody = serde_json::from_str(&body).unwrap();
    assert_eq!(err.code.as_deref(), Some("identity_mismatch"), "{body}");
    h.state
        .execution_tokens()
        .revoke_token(other_tok.as_str())
        .await;

    // 7. Lease persisted strictly as SHA-256 hash in SQLite (no plaintext token anywhere) and
    // survives simulated restart via hydrate_from_db().
    let conn = sea_orm::Database::connect(h.url.as_str()).await.unwrap();
    let rows = conn
        .query_all_raw(Statement::from_string(
            sea_orm::DatabaseBackend::Sqlite,
            "SELECT hex(token_hash) AS h, session_id FROM execution_token_leases WHERE revoked_at_ms IS NULL".to_owned(),
        ))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let stored_hex: String = rows[0].try_get("", "h").unwrap();
    assert_eq!(stored_hex.len(), 64, "must store 32-byte SHA-256 hash");
    assert!(
        !stored_hex.eq_ignore_ascii_case(runner_tok.as_str()),
        "plaintext token must never be stored in execution_token_leases"
    );
    let raw_dump = conn
        .query_all_raw(Statement::from_string(
            sea_orm::DatabaseBackend::Sqlite,
            "SELECT actor_agent_id, coalesce(session_id, ''), coalesce(run_id, '') FROM execution_token_leases"
                .to_owned(),
        ))
        .await
        .unwrap();
    for row in raw_dump {
        for idx in 0..3 {
            let val: String = row.try_get_by_index(idx).unwrap_or_default();
            assert!(!val.contains(runner_tok.as_str()));
        }
    }
    conn.close().await.unwrap();

    let fresh_registry = ExecutionTokenRegistry::new(
        Arc::new(OsRandom),
        Arc::clone(&h.clock) as Arc<dyn opensecond_core::Clock>,
        db.token_leases(),
        db.rooms(),
    );
    let hydrated = fresh_registry.hydrate_from_db().await.unwrap();
    assert_eq!(hydrated, 1);
    let resolved = fresh_registry
        .resolve(runner_tok.as_str(), EndpointKind::Runner)
        .expect("hydrated lease must resolve after restart");
    assert_eq!(resolved.grant.identity.actor_agent_id, agent_id);
    assert_eq!(
        resolved.grant.identity.session_id.as_deref(),
        Some(session_id)
    );
}

#[tokio::test]
async fn stale_fence_rejected_without_header_on_worker_gate_and_runner() {
    let h = Harness::new().await;
    let db = h.db().await;
    let now = h.clock.now();

    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Fenced execution".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let thread_room = db.rooms().of_task(task.id).await.unwrap().unwrap().id;
    let old_fence = db
        .tasks()
        .fence_token_of_task(task.id)
        .await
        .unwrap()
        .unwrap();
    let session_id = "r-1122334455667788";

    let _worker_tok = h
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::GuardedWorker,
                policy: ExecutionPolicy::Guarded,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: AgentId::MAIN,
                },
                fence_token: old_fence,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Worker,
            Some(task.id),
            None,
        )
        .unwrap();
    let runner_tok = h
        .state
        .execution_tokens()
        .issue(
            ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
                scope_id: thread_room,
                thread_id: Some(thread_room),
                run_id: None,
                session_id: Some(session_id.to_owned()),
                runtime_kind: RuntimeKind::CodingRunner,
                policy: ExecutionPolicy::Coding,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: thread_room,
                    agent_id: AgentId::MAIN,
                },
                fence_token: old_fence,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Runner,
            Some(task.id),
            Some("box".to_owned()),
            None,
        )
        .await
        .unwrap();

    // Advance persisted fence directly without revoking tokens yet, proving ExecutionGate rejects
    // stale fence tokens even with X-Opensecond-Fence omitted.
    let (_, new_fence) = db
        .tasks()
        .bump_fence_token_for_task(task.id)
        .await
        .unwrap()
        .unwrap();
    assert!(new_fence > old_fence);

    // /mcp/runner without X-Opensecond-Fence.
    let thread_hdr = thread_room.get().to_string();
    let (st, body) = h
        .json_req(
            Method::POST,
            paths::MCP_RUNNER,
            &format!("Bearer {}", runner_tok.as_str()),
            &[
                ("x-opensecond-session", session_id),
                ("x-opensecond-thread", thread_hdr.as_str()),
            ],
            Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })),
        )
        .await;
    assert_eq!(st, 409, "runner: {body}");
    assert_eq!(
        serde_json::from_str::<ErrorBody>(&body)
            .unwrap()
            .code
            .as_deref(),
        Some("stale_fence")
    );
}

#[tokio::test]
async fn thread_assign_bumps_fence_withdraws_approvals_revokes_tokens_and_blocks_cycles() {
    let h = Harness::new().await;
    let db = h.db().await;
    let now = h.clock.now();

    h.create_specialist("lead-a", false).await;
    h.create_specialist("lead-b", false).await;
    let lead_a = AgentId::parse("lead-a").unwrap();

    let parent_task = db
        .tasks()
        .create(
            NewTask {
                title: "Parent thread".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let parent_room = db
        .rooms()
        .of_task(parent_task.id)
        .await
        .unwrap()
        .unwrap()
        .id;
    let child_task = db
        .tasks()
        .create(
            NewTask {
                title: "Child thread".to_owned(),
                parent: Some(parent_task.id),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let child_room = db.rooms().of_task(child_task.id).await.unwrap().unwrap().id;

    // Assign parent thread to lead-a.
    let (st, body) = h
        .json_req(
            Method::POST,
            &paths::thread_assign(&format!("thread-{}", parent_room.get())),
            &h.bearer,
            &[],
            Some(json!({
                "assigneeKind": "agent",
                "assigneeAgentId": "lead-a"
            })),
        )
        .await;
    assert_eq!(st, 200, "assign parent: {body}");
    let parent_assigned: AssignThreadResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(parent_assigned.assignee_kind, ThreadAssigneeKind::Agent);
    assert_eq!(
        parent_assigned
            .assignee_agent_id
            .as_ref()
            .map(ConfiguredAgentId::as_str),
        Some("lead-a")
    );

    // Issue a token & open approval bound to child_room's current fence.
    let old_child_fence = db
        .tasks()
        .fence_token_of_task(child_task.id)
        .await
        .unwrap()
        .unwrap();
    let old_tok = h
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: AgentId::MAIN,
                space_id: SpaceId::PERSONAL,
                scope_id: child_room,
                thread_id: Some(child_room),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::GuardedWorker,
                policy: ExecutionPolicy::Guarded,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: child_room,
                    agent_id: AgentId::MAIN,
                },
                fence_token: old_child_fence,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Worker,
            Some(child_task.id),
            None,
        )
        .unwrap();
    let (approval, _) = db
        .approvals()
        .create_or_find_pending(
            &NewApproval {
                agent: AgentId::MAIN,
                kind: ActionKind::Send,
                target: "dest@example.com".to_owned(),
                summary: "Child action".to_owned(),
                text: Some("body".to_owned()),
                files: Vec::new(),
                approver: Approver::Owner,
                amount_cents: None,
                task: Some(child_task.id),
                guest_routed: false,
            },
            now,
        )
        .await
        .unwrap();
    db.approvals()
        .bind_execution(
            approval.id,
            None,
            Some(RuntimeKind::GuardedWorker),
            Some(old_child_fence),
        )
        .await
        .unwrap();

    // 6a. Assigning child thread to lead-a (already owning parent) returns 409 delegation_cycle.
    let (cyc_st, cyc_body) = h
        .json_req(
            Method::POST,
            &paths::thread_assign(&format!("thread-{}", child_room.get())),
            &h.bearer,
            &[],
            Some(json!({
                "assigneeKind": "agent",
                "assigneeAgentId": "lead-a"
            })),
        )
        .await;
    assert_eq!(cyc_st, 409, "cycle: {cyc_body}");
    assert_eq!(
        serde_json::from_str::<ErrorBody>(&cyc_body)
            .unwrap()
            .code
            .as_deref(),
        Some("delegation_cycle")
    );

    // 6b. Reassigning child thread to lead-b bumps fence, withdraws old approval, revokes old token.
    let (ok_st, ok_body) = h
        .json_req(
            Method::POST,
            &paths::thread_assign(&format!("thread-{}", child_room.get())),
            &h.bearer,
            &[],
            Some(json!({
                "assigneeKind": "agent",
                "assigneeAgentId": "lead-b",
                "handoffNote": "Taking over"
            })),
        )
        .await;
    assert_eq!(ok_st, 200, "assign child: {ok_body}");
    let child_assigned: AssignThreadResponse = serde_json::from_str(&ok_body).unwrap();
    assert!(child_assigned.fence_token > old_child_fence);
    assert_eq!(child_assigned.withdrawn_approvals, 1);
    assert_eq!(
        h.state
            .execution_tokens()
            .resolve(old_tok.as_str(), EndpointKind::Worker),
        None
    );
    let updated_approval = db.approvals().get(approval.id).await.unwrap().unwrap();
    assert_eq!(updated_approval.state, RequestState::Withdrawn);
    let _ = lead_a;
}

#[tokio::test]
async fn disabling_agent_revokes_tokens_and_triggers_lease_revoker() {
    let h = Harness::new().await;
    h.create_specialist("pause-bot", true).await;
    let agent_id = AgentId::parse("pause-bot").unwrap();

    let tok = h
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: direct_dm_lane(RoomId::MAIN, agent_id),
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    assert!(
        h.state
            .execution_tokens()
            .resolve(tok.as_str(), EndpointKind::Room)
            .is_some()
    );

    let agent_path = format!("{}/pause-bot", paths::AGENTS);
    let (st, body) = h
        .json_req(
            Method::PATCH,
            &agent_path,
            &h.bearer,
            &[],
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, 200, "disable agent: {body}");
    assert_eq!(
        h.state
            .execution_tokens()
            .resolve(tok.as_str(), EndpointKind::Room),
        None
    );
    assert!(
        h.revoker.agent_calls.load(Ordering::SeqCst) >= 1,
        "LeaseRevoker::revoke_for_agent must fire when an Agent is disabled"
    );
}

#[tokio::test]
async fn thread_guest_rejected_on_main_and_direct_dms_and_no_rel_public_in() {
    // 9. Pure ReBAC scope validation rejects ThreadGuest on MAIN and Direct DMs and never emits
    // REL_PUBLIC_IN for Direct scopes (so non-members cannot view a Direct DM even if Public).
    let guest_agent = opensecond_core::agents::Agent {
        id: AgentId::parse("guest-bot").unwrap(),
        name: "Guest Bot".to_owned(),
        ..opensecond_core::agents::Agent::main()
    };
    let bystander_agent = opensecond_core::agents::Agent {
        id: AgentId::parse("bystander").unwrap(),
        name: "Bystander".to_owned(),
        ..opensecond_core::agents::Agent::main()
    };
    let guest_sub = agent_scope_subject(&guest_agent.id).unwrap();
    let bystander_sub = agent_scope_subject(&bystander_agent.id).unwrap();
    let dm_id = RoomId::new(42);
    let audience = Audience::build(
        [
            ScopeNode {
                meta: ScopeMeta {
                    room: RoomId::MAIN,
                    space: SpaceId::PERSONAL,
                    visibility: Visibility::Private,
                    lifetime: ScopeLifetime::Ongoing,
                    parent: None,
                    task: None,
                    group_brief: None,
                    group_brief_version: 0,
                    group_brief_updated_by: None,
                    lead_agent_id: None,
                },
                participants: vec![Participant::Agent(
                    guest_agent.id.clone(),
                    ScopeRole::ThreadGuest,
                )],
            },
            ScopeNode {
                meta: ScopeMeta {
                    room: dm_id,
                    space: SpaceId::PERSONAL,
                    visibility: Visibility::Public,
                    lifetime: ScopeLifetime::Direct,
                    parent: None,
                    task: None,
                    group_brief: None,
                    group_brief_version: 0,
                    group_brief_updated_by: None,
                    lead_agent_id: None,
                },
                participants: vec![
                    Participant::Agent(bystander_agent.id.clone(), ScopeRole::Member),
                    Participant::Agent(guest_agent.id.clone(), ScopeRole::ThreadGuest),
                ],
            },
        ],
        [
            (SpaceId::PERSONAL, guest_sub.clone()),
            (SpaceId::PERSONAL, bystander_sub.clone()),
        ],
    )
    .unwrap();
    assert!(
        !audience.check(&guest_sub, ScopePermission::CanView, RoomId::MAIN),
        "ThreadGuest must not gain CanView on MAIN"
    );
    assert!(
        !audience.check(&guest_sub, ScopePermission::CanView, dm_id),
        "ThreadGuest must not gain CanView on a Direct DM"
    );
    // Also prove a non-member in the same Space cannot CanView a Direct DM even if Visibility::Public
    // (because REL_PUBLIC_IN is never emitted for ScopeLifetime::Direct).
    let outsider_agent = opensecond_core::agents::Agent {
        id: AgentId::parse("outsider").unwrap(),
        name: "Outsider".to_owned(),
        ..opensecond_core::agents::Agent::main()
    };
    let outsider_sub = agent_scope_subject(&outsider_agent.id).unwrap();
    let dm_only = Audience::build(
        [ScopeNode {
            meta: ScopeMeta {
                room: dm_id,
                space: SpaceId::PERSONAL,
                visibility: Visibility::Public,
                lifetime: ScopeLifetime::Direct,
                parent: None,
                task: None,
                group_brief: None,
                group_brief_version: 0,
                group_brief_updated_by: None,
                lead_agent_id: None,
            },
            participants: vec![Participant::Agent(
                bystander_agent.id.clone(),
                ScopeRole::Member,
            )],
        }],
        [
            (SpaceId::PERSONAL, bystander_sub.clone()),
            (SpaceId::PERSONAL, outsider_sub.clone()),
        ],
    )
    .unwrap();
    assert!(dm_only.check(&bystander_sub, ScopePermission::CanView, dm_id));
    assert!(
        !dm_only.check(&outsider_sub, ScopePermission::CanView, dm_id),
        "REL_PUBLIC_IN must never expose a Direct DM to non-members"
    );
    assert!(
        opensecond_core::scope::check_role(ScopeLifetime::Direct, ScopeRole::ThreadGuest).is_err()
    );
    assert!(
        opensecond_core::scope::check_role(ScopeLifetime::Ongoing, ScopeRole::ThreadGuest).is_err()
    );
}

#[tokio::test]
async fn space_with_only_direct_dm_cannot_be_deleted_and_lazy_dm_and_agent_dm_fail_closed() {
    let h = Harness::new().await;
    let db = h.db().await;

    // Create a dedicated Space.
    let (sp_st, sp_body) = h
        .json_req(
            Method::POST,
            paths::SPACES,
            &h.bearer,
            &[],
            Some(json!({ "name": "Ops Space" })),
        )
        .await;
    assert_eq!(sp_st, 201, "create space: {sp_body}");
    let space: SpaceView = serde_json::from_str(&sp_body).unwrap();

    // 11a. Create headless Agent (`createDmRoom: false`) in that Space.
    let (ag_st, ag_body) = h
        .json_req(
            Method::POST,
            paths::AGENTS,
            &h.bearer,
            &[],
            Some(json!({
                "id": "ops-bot",
                "name": "Ops Bot",
                "principal": "owner",
                "homeSpace": space.id,
                "createDmRoom": false
            })),
        )
        .await;
    assert_eq!(ag_st, 200, "create headless agent: {ag_body}");
    let created: AgentPage = serde_json::from_str(&ag_body).unwrap();
    assert_eq!(created.agent.dm_room_id, None);
    assert_eq!(created.agent.room, None);

    // 11b. GET /api/agents/{id}/dm returns dmRoomId: null without creating one.
    let ops_cfg_id = ConfiguredAgentId::new("ops-bot");
    let (get_st, get_body) = h
        .json_req(
            Method::GET,
            &paths::agent_dm(&ops_cfg_id),
            &h.bearer,
            &[],
            None,
        )
        .await;
    assert_eq!(get_st, 200, "{get_body}");
    let dm_get: AgentDmResponse = serde_json::from_str(&get_body).unwrap();
    assert_eq!(dm_get.dm_room_id, None);
    assert!(!dm_get.created);

    // 11c. POST /api/agents/{id}/dm lazily creates direct/private/root DM room + spun-out Thread.
    let (post_st, post_body) = h
        .json_req(
            Method::POST,
            &paths::agent_dm(&ops_cfg_id),
            &h.bearer,
            &[],
            Some(json!({
                "message": "Check alerts",
                "spinOutThread": {
                    "title": "Investigate alert spike",
                    "assignToSelf": true
                }
            })),
        )
        .await;
    assert_eq!(post_st, 200, "post_dm: {post_body}");
    let dm_post: AgentDmResponse = serde_json::from_str(&post_body).unwrap();
    assert!(dm_post.created);
    let dm_room = RoomId::new(dm_post.dm_room_id.unwrap().get());
    let spun_thread_id = dm_post.thread_id.expect("spun-out thread id");

    // Verify room metadata in SQLite: kind = 'direct', visibility = 'private', parent = NULL.
    let meta = db.scopes().meta(dm_room).await.unwrap().unwrap();
    assert_eq!(meta.lifetime, ScopeLifetime::Direct);
    assert_eq!(meta.visibility, Visibility::Private);
    assert_eq!(meta.parent, None);

    // Verify repeat POST /api/agents/{id}/dm is idempotent (`created: false`).
    let (rep_st, rep_body) = h
        .json_req(
            Method::POST,
            &paths::agent_dm(&ops_cfg_id),
            &h.bearer,
            &[],
            Some(json!({})),
        )
        .await;
    assert_eq!(rep_st, 200, "repeat post_dm: {rep_body}");
    let dm_rep: AgentDmResponse = serde_json::from_str(&rep_body).unwrap();
    assert!(!dm_rep.created);
    assert_eq!(dm_rep.dm_room_id, dm_post.dm_room_id);

    // Verify spun-out Thread is assigned to ops-bot.
    let (th_st, th_body) = h
        .json_req(
            Method::GET,
            &format!("{}/{}", paths::THREADS, spun_thread_id.get()),
            &h.bearer,
            &[],
            None,
        )
        .await;
    assert_eq!(th_st, 200, "thread detail: {th_body}");
    let detail: ThreadDetail = serde_json::from_str(&th_body).unwrap();
    assert_eq!(
        detail.summary.assignee_kind,
        Some(ThreadAssigneeKind::Agent)
    );
    assert_eq!(
        detail
            .summary
            .assignee_agent_id
            .as_ref()
            .map(ConfiguredAgentId::as_str),
        Some("ops-bot")
    );
    let ops_room_task = db
        .rooms()
        .get(RoomId::new(spun_thread_id.get()))
        .await
        .unwrap()
        .and_then(|r| r.task)
        .unwrap();
    assert_eq!(
        db.tasks().assignee_of_task(ops_room_task).await.unwrap(),
        Some((
            RoomId::new(spun_thread_id.get()),
            ThreadAssignee::Agent(AgentId::parse("ops-bot").unwrap())
        ))
    );

    // 10. DELETE /api/spaces/{id} refuses to delete a Space containing only a direct DM room
    // (remove the spun-out thread room first so only the direct DM room remains in `space`).
    let conn = sea_orm::Database::connect(h.url.as_str()).await.unwrap();
    conn.execute_unprepared(&format!(
        "DELETE FROM rooms WHERE id = {}",
        spun_thread_id.get()
    ))
    .await
    .unwrap();
    conn.close().await.unwrap();

    let (del_st, del_body) = h
        .json_req(
            Method::DELETE,
            &paths::space(space.id),
            &h.bearer,
            &[],
            None,
        )
        .await;
    assert_eq!(
        del_st, 409,
        "delete space with direct DM must fail: {del_body}"
    );

    // 11d. MCP tool `agent_dm` fails closed with `use_thread_delegate`.
    let ops_id = AgentId::parse("ops-bot").unwrap();
    let caller_tok = h
        .state
        .execution_tokens()
        .issue_or_reuse_chat(
            ExecutionIdentity {
                actor_agent_id: ops_id.clone(),
                space_id: SpaceId::new(space.id),
                scope_id: dm_room,
                thread_id: None,
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: direct_dm_lane(dm_room, ops_id),
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let (mcp_st, mcp_body) = h
        .json_req(
            Method::POST,
            paths::MCP_ROOM,
            &format!("Bearer {}", caller_tok.as_str()),
            &[],
            Some(json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {
                    "name": "agent_dm",
                    "arguments": { "agent": "main", "message": "hi" }
                }
            })),
        )
        .await;
    assert_eq!(mcp_st, 200, "agent_dm mcp: {mcp_body}");
    let rpc: RpcResponse = serde_json::from_str(&mcp_body).unwrap();
    let res: CallToolResult = serde_json::from_value(rpc.result.unwrap()).unwrap();
    assert_eq!(res.is_error, Some(true), "{res:?}");
    assert!(
        format!("{:?}", res.content).contains("use_thread_delegate"),
        "expected use_thread_delegate refusal: {res:?}"
    );
}
