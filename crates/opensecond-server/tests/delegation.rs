//! End-to-end integration tests proving all 11 review-hardened invariants of the formal 8-state
//! delegation engine, USD `BudgetLedger`, and `kernel.*` `PluginEvent` topics.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests verify multi-step concurrency, crash recovery, and accounting invariants"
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
use opensecond_api::delegation::{
    CancelDelegationResponse, DelegateThreadRequest, DelegateThreadResponse,
    DelegationGroupListResponse, DelegationState as ApiState, DependencyFailurePolicy,
    RollupPolicy,
};
use opensecond_api::error::ErrorBody;
use opensecond_api::paths;
use opensecond_core::agents::AgentId;
use opensecond_core::approvals::{ActionKind, Approver, NewApproval, RequestState};
use opensecond_core::compute::PrincipalKind;
use opensecond_core::delegation::{
    DelegationState, MAX_ACTIVE_SUBTREE_THREADS, deterministic_worktree_branch,
    deterministic_worktree_path,
};
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
};
use opensecond_core::supervise::{
    AgentBudgetInput, build_supervision_tree, compute_budget_summaries,
};
use opensecond_core::task::ThreadAssignee;
use opensecond_core::{Clock as _, DeviceDetails, ManualClock, OsRandom, RoomId, SpaceId};
use opensecond_db::{Database, DatabaseUrl, NewBoundedThread};
use opensecond_plugin_sdk::{
    TOPIC_BUDGET_BRAKE, TOPIC_DELEGATION_ROLLED_UP, TOPIC_THREAD_ASSIGNED, TOPIC_THREAD_DELEGATED,
};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::{KernelEvent, builtin_plugins};
use opensecond_server::services::delegation::DelegateCaller;
use opensecond_server::services::execution_gate::LeaseRevoker;
use opensecond_server::services::personal::PersonalDependencies;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use sea_orm::{ConnectionTrait, Statement};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Barrier;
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
    dir: TempDir,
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
                Some("delegation-test"),
                Some("Test"),
                Some("delegation-device-1"),
            ))
            .await
            .unwrap();
        let router =
            opensecond_server::app::router(state.clone(), std::time::Duration::from_secs(10));
        Self {
            dir,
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

    async fn create_agent(
        &self,
        id: &str,
        cap: u8,
        principal_kind: PrincipalKind,
        reports_to: Option<&str>,
        budget_limit_cents: Option<u64>,
    ) -> opensecond_core::agents::Agent {
        let (status, body) = self
            .json_req(
                Method::POST,
                paths::AGENTS,
                &self.bearer,
                Some(json!({
                    "id": id,
                    "name": id,
                    "principal": "owner",
                    "createDmRoom": false,
                    "principalKind": match principal_kind {
                        PrincipalKind::InternalSpecialist => "internal_specialist",
                        PrincipalKind::ExternalPrincipal => "external_principal",
                    },
                    "reportsTo": reports_to,
                    "budgetLimitCents": budget_limit_cents,
                    "maxConcurrentThreads": cap
                })),
            )
            .await;
        assert_eq!(status, 200, "create_agent({id}) failed: {body}");
        let agent_id = AgentId::parse(id).unwrap();
        self.db()
            .await
            .agents()
            .get(&agent_id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn create_bounded_thread(
        &self,
        title: &str,
        assignee: &str,
        budget_allocated_cents: Option<u64>,
    ) -> (RoomId, Option<opensecond_core::task::TaskId>) {
        let db = self.db().await;
        let now = self.clock.now();
        let agent_id = AgentId::parse(assignee).unwrap();
        let room_id = db
            .rooms()
            .create_bounded_thread(
                NewBoundedThread {
                    parent: RoomId::MAIN,
                    anchor: None,
                    name: title.to_owned(),
                    assignee: ThreadAssignee::Agent(agent_id),
                    root_thread_id: None,
                },
                now,
            )
            .await
            .unwrap()
            .id;
        if let Some(alloc) = budget_allocated_cents {
            db.delegation()
                .configure_thread_delegation(room_id, Some(alloc), None, now)
                .await
                .unwrap();
        }
        (room_id, None)
    }

    async fn json_req(
        &self,
        method: Method,
        path: &str,
        bearer: &str,
        body: Option<Value>,
    ) -> (u16, String) {
        let req_body = body.map_or_else(Body::empty, |v| Body::from(v.to_string()));
        let auth = if bearer.starts_with("Bearer ") {
            bearer.to_owned()
        } else {
            format!("Bearer {bearer}")
        };
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", auth)
            .header("content-type", "application/json")
            .body(req_body)
            .unwrap();
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status().as_u16();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }
}

fn collect_kernel_topics(rx: &mut tokio::sync::broadcast::Receiver<KernelEvent>) -> Vec<String> {
    let mut topics = Vec::new();
    while let Ok(evt) = rx.try_recv() {
        if let KernelEvent::Plugin(pe) = evt
            && pe.plugin_id == opensecond_plugin_sdk::KERNEL_PLUGIN_ID
        {
            topics.push(pe.topic);
        }
    }
    topics
}

// 1. Cross-tree cap = 1 completes with ZERO deadlock (WaitingChildren releases slot).
#[tokio::test]
async fn cross_tree_cap_one_delegation_completes_without_deadlock() {
    let h = Harness::new().await;
    let alpha = h
        .create_agent("alpha", 1, PrincipalKind::InternalSpecialist, None, None)
        .await;
    let beta = h
        .create_agent("beta", 1, PrincipalKind::InternalSpecialist, None, None)
        .await;

    let (p1, _) = h.create_bounded_thread("Tree 1", "alpha", None).await;
    let (p2, _) = h.create_bounded_thread("Tree 2", "beta", None).await;

    // Both parents start Running (holding 1/1 slot on alpha and beta respectively).
    h.state.delegation().claim_thread_slot(p1).await.unwrap();
    h.state.delegation().claim_thread_slot(p2).await.unwrap();
    assert_eq!(
        h.db()
            .await
            .delegation()
            .running_count_for_agent(&alpha.id)
            .await
            .unwrap(),
        1
    );

    // Cross-tree delegation: p1 (alpha) -> c1 (beta), p2 (beta) -> c2 (alpha).
    let (st1, b1) = h
        .json_req(
            Method::POST,
            &paths::thread_delegate(&format!("thread-{}", p1.get())),
            &h.bearer,
            Some(json!({
                "children": [{ "title": "c1", "assigneeAgentId": "beta" }],
                "suspendParent": true
            })),
        )
        .await;
    assert_eq!(st1, 200, "{b1}");
    let r1: DelegateThreadResponse = serde_json::from_str(&b1).unwrap();
    assert_eq!(r1.parent_state, ApiState::WaitingChildren);
    let c1 = RoomId::new(r1.children[0].thread_id.get());

    // WaitingChildren released alpha's slot!
    assert_eq!(
        h.db()
            .await
            .delegation()
            .running_count_for_agent(&alpha.id)
            .await
            .unwrap(),
        0
    );

    let (st2, b2) = h
        .json_req(
            Method::POST,
            &paths::thread_delegate(&format!("thread-{}", p2.get())),
            &h.bearer,
            Some(json!({
                "children": [{ "title": "c2", "assigneeAgentId": "alpha" }],
                "suspendParent": true
            })),
        )
        .await;
    assert_eq!(st2, 200, "{b2}");
    let r2: DelegateThreadResponse = serde_json::from_str(&b2).unwrap();
    let c2 = RoomId::new(r2.children[0].thread_id.get());

    // Both c1 (on beta) and c2 (on alpha) claimed the released slots immediately!
    assert_eq!(
        h.db()
            .await
            .delegation()
            .get_thread_delegation_meta(c1)
            .await
            .unwrap()
            .unwrap()
            .delegation_state,
        Some(DelegationState::Running)
    );
    assert_eq!(
        h.db()
            .await
            .delegation()
            .get_thread_delegation_meta(c2)
            .await
            .unwrap()
            .unwrap()
            .delegation_state,
        Some(DelegationState::Running)
    );
    h.state
        .delegation()
        .complete_child(c2, Some("c2 done"))
        .await
        .unwrap();
    h.state
        .delegation()
        .complete_child(c1, Some("c1 done"))
        .await
        .unwrap();
    let _ = beta;

    let p1_meta = h
        .db()
        .await
        .delegation()
        .get_thread_delegation_meta(p1)
        .await
        .unwrap()
        .unwrap();
    let p2_meta = h
        .db()
        .await
        .delegation()
        .get_thread_delegation_meta(p2)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p1_meta.delegation_state, Some(DelegationState::Running));
    assert_eq!(p2_meta.delegation_state, Some(DelegationState::Running));
    h.state
        .delegation()
        .complete_child(p1, Some("p1 done"))
        .await
        .unwrap();
    h.state
        .delegation()
        .complete_child(p2, Some("p2 done"))
        .await
        .unwrap();
    for id in [p1, p2, c1, c2] {
        assert_eq!(
            h.db()
                .await
                .delegation()
                .get_thread_delegation_meta(id)
                .await
                .unwrap()
                .unwrap()
                .delegation_state,
            Some(DelegationState::Completed)
        );
    }
}

// 2. Same-agent cap = 1 with human HTTP allowReentry: true completes with ZERO deadlock.
#[tokio::test]
async fn same_agent_cap_one_human_allow_reentry_completes_without_deadlock() {
    let h = Harness::new().await;
    h.create_agent("coder", 1, PrincipalKind::InternalSpecialist, None, None)
        .await;
    let (parent, _) = h.create_bounded_thread("Outer", "coder", None).await;
    h.state
        .delegation()
        .claim_thread_slot(parent)
        .await
        .unwrap();

    let (st, body) = h
        .json_req(
            Method::POST,
            &paths::thread_delegate(&format!("thread-{}", parent.get())),
            &h.bearer,
            Some(json!({
                "children": [{ "title": "Inner", "assigneeAgentId": "coder" }],
                "suspendParent": true,
                "allowReentry": true
            })),
        )
        .await;
    assert_eq!(st, 200, "{body}");
    let resp: DelegateThreadResponse = serde_json::from_str(&body).unwrap();
    let child = RoomId::new(resp.children[0].thread_id.get());
    assert_eq!(resp.children[0].state, ApiState::Running);

    h.state
        .delegation()
        .complete_child(child, Some("inner done"))
        .await
        .unwrap();
    let parent_meta = h
        .db()
        .await
        .delegation()
        .get_thread_delegation_meta(parent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent_meta.delegation_state, Some(DelegationState::Running));
}

// 3. Mini-DAG dependency failure propagation (cancel_dependents & block_dependents).
#[tokio::test]
async fn mini_dag_dependency_failure_propagates_cancel_and_block_policies() {
    let h = Harness::new().await;
    h.create_agent("coder", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    h.create_agent("tester", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    h.create_agent("ops", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;

    // 3a. cancel_dependents: Child 0 fails -> Child 2 auto-cancels + refunds + bumps fence;
    //     Child 1 completes -> parent wakes once.
    let (p_cancel, _) = h
        .create_bounded_thread("DAG Cancel", "main", Some(1_000))
        .await;
    let r_cancel = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", p_cancel.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({
                        "title": "Build", "assigneeAgentId": "coder", "budgetAllocatedCents": 300
                    }))
                    .unwrap(),
                    serde_json::from_value(json!({
                        "title": "Docs", "assigneeAgentId": "tester", "budgetAllocatedCents": 100
                    }))
                    .unwrap(),
                    serde_json::from_value(json!({
                        "title": "Deploy", "assigneeAgentId": "ops", "dependsOnIndices": [0], "budgetAllocatedCents": 200
                    }))
                    .unwrap(),
                ],
                summary_title: Some("Release DAG".to_owned()),
                rollup_policy: RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: true,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let c0 = RoomId::new(r_cancel.children[0].thread_id.get());
    let c1 = RoomId::new(r_cancel.children[1].thread_id.get());
    let c2 = RoomId::new(r_cancel.children[2].thread_id.get());
    let c2_old_fence = r_cancel.children[2].fence_token;

    h.state
        .delegation()
        .fail_child(c0, Some("compile error"))
        .await
        .unwrap();
    let c2_meta = h
        .db()
        .await
        .delegation()
        .get_thread_delegation_meta(c2)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(c2_meta.delegation_state, Some(DelegationState::Canceled));
    assert!(c2_meta.fence_token > c2_old_fence);
    // Child 2's 200c delegation_hold was refunded (state = 'released').
    let c2_res = h
        .db()
        .await
        .budget_ledger()
        .list_for_thread(c2)
        .await
        .unwrap();
    assert_eq!(
        c2_res[0].state,
        opensecond_core::delegation::ReservationState::Released
    );

    h.state
        .delegation()
        .complete_child(c1, Some("docs ok"))
        .await
        .unwrap();
    let groups = h
        .state
        .delegation()
        .list_groups(&format!("thread-{}", p_cancel.get()))
        .await
        .unwrap();
    assert!(groups.groups[0].rollup_message_id.is_some());
    assert!(groups.groups[0].wake_acked);

    // 3b. block_dependents: Child 0 fails -> Child 2 moves to Blocked and posts escalation note.
    let (p_block, _) = h.create_bounded_thread("DAG Block", "main", None).await;
    let r_block = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", p_block.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({ "title": "Build", "assigneeAgentId": "coder" }))
                        .unwrap(),
                    serde_json::from_value(json!({
                        "title": "Deploy", "assigneeAgentId": "ops", "dependsOnIndices": [0]
                    }))
                    .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy: DependencyFailurePolicy::BlockDependents,
                fail_fast: false,
                suspend_parent: true,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let b0 = RoomId::new(r_block.children[0].thread_id.get());
    let b1 = RoomId::new(r_block.children[1].thread_id.get());
    h.state
        .delegation()
        .fail_child(b0, Some("upstream failed"))
        .await
        .unwrap();
    let b1_meta = h
        .db()
        .await
        .delegation()
        .get_thread_delegation_meta(b1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(b1_meta.delegation_state, Some(DelegationState::Blocked));
    let block_groups = h
        .state
        .delegation()
        .list_groups(&format!("thread-{}", p_block.get()))
        .await
        .unwrap();
    assert!(block_groups.groups[0].rollup_message_id.is_none());
}

// 4. 6 concurrent sibling completions race -> EXACTLY 1 rollup message and 1 rolled_up event.
#[tokio::test]
async fn six_concurrent_sibling_completions_emit_exactly_one_rollup() {
    let h = Harness::new().await;
    for i in 0..6 {
        h.create_agent(
            &format!("w{i}"),
            4,
            PrincipalKind::InternalSpecialist,
            None,
            None,
        )
        .await;
    }
    let (parent, _) = h.create_bounded_thread("Fanout 6", "main", None).await;
    let mut rx = h.state.plugins().events().subscribe();

    let children: Vec<_> = (0..6)
        .map(|i| {
            serde_json::from_value(json!({
                "title": format!("S{i}"),
                "assigneeAgentId": format!("w{i}")
            }))
            .unwrap()
        })
        .collect();
    let resp = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", parent.get()),
            DelegateThreadRequest {
                children,
                summary_title: Some("Six-way".to_owned()),
                rollup_policy: RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: true,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();

    let barrier = Arc::new(Barrier::new(6));
    let mut handles = Vec::new();
    for c in resp.children {
        let svc = h.state.delegation().clone();
        let bar = barrier.clone();
        let cid = RoomId::new(c.thread_id.get());
        handles.push(tokio::spawn(async move {
            bar.wait().await;
            svc.complete_child(cid, Some("ok")).await
        }));
    }
    for handle in handles {
        handle.await.unwrap().unwrap();
    }

    let topics = collect_kernel_topics(&mut rx);
    assert_eq!(
        topics
            .iter()
            .filter(|t| *t == TOPIC_THREAD_DELEGATED)
            .count(),
        1
    );
    assert_eq!(
        topics
            .iter()
            .filter(|t| *t == TOPIC_DELEGATION_ROLLED_UP)
            .count(),
        1
    );

    let db = h.db().await;
    let messages = db
        .messages()
        .latest_page(parent, 50)
        .await
        .unwrap()
        .messages;
    let handoffs: Vec<_> = messages
        .iter()
        .filter(|m| m.text.contains('\u{2192}'))
        .collect();
    let rollups: Vec<_> = messages
        .iter()
        .filter(|m| !m.text.contains('\u{2192}'))
        .collect();
    assert_eq!(handoffs.len(), 6, "one quiet handoff line per child");
    assert_eq!(rollups.len(), 1);
    let blocks = db
        .message_blocks()
        .of_messages(&[rollups[0].id])
        .await
        .unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[&rollups[0].id][0].kind, "delegation_group");
}

// 5. Crash between rollup_claimed_at commit and parent wake heals cleanly on sweep_recovery.
#[tokio::test]
async fn crash_recovery_sweep_heals_unclaimed_and_unacked_groups() {
    let h = Harness::new().await;
    h.create_agent("worker", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    let (parent, _) = h.create_bounded_thread("Crash Parent", "main", None).await;
    let resp = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", parent.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(
                        json!({ "title": "Child", "assigneeAgentId": "worker" }),
                    )
                    .unwrap(),
                ],
                summary_title: Some("Crash batch".to_owned()),
                rollup_policy: RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: true,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let child = RoomId::new(resp.children[0].thread_id.get());

    // Create and delegate BOTH groups first so the second delegate() call doesn't wake `main`'s
    // slot scheduler and auto-ack the first group before sweep_recovery() runs.
    let (parent_unclaimed, _) = h
        .create_bounded_thread("Crash Unclaimed", "main", None)
        .await;
    let resp_unclaimed = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", parent_unclaimed.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(
                        json!({ "title": "Orphan Child", "assigneeAgentId": "worker" }),
                    )
                    .unwrap(),
                ],
                summary_title: Some("Unclaimed batch".to_owned()),
                rollup_policy: RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: true,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let orphan_child = RoomId::new(resp_unclaimed.children[0].thread_id.get());

    // Simulate crash right after Phase-1 DB commit (rollup_claimed_at & rollup_message_id set,
    // rollup_wake_acked_at still NULL).
    h.state
        .delegation()
        .transition_state_phase1_only(child, DelegationState::Completed, Some("done"))
        .await
        .unwrap();
    let before = h
        .state
        .delegation()
        .list_groups(&format!("thread-{}", parent.get()))
        .await
        .unwrap();
    assert!(before.groups[0].rollup_message_id.is_some());
    assert!(!before.groups[0].wake_acked);

    // Simulate an unclaimed terminal group (crash before Phase-1 rollup claim).
    {
        use sea_orm::Database;
        let sql_conn = Database::connect(format!(
            "sqlite://{}?mode=rw",
            h.dir.path().join("opensecond.db").display()
        ))
        .await
        .unwrap();
        let ts = h.clock.now().as_millisecond();
        sql_conn
            .execute_raw(Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Sqlite,
                "UPDATE room_threads SET delegation_state = 'completed', settled_at = ?, updated_at = ? WHERE room_id = ?",
                [ts.into(), ts.into(), orphan_child.get().into()],
            ))
            .await
            .unwrap();
    }
    let before_unclaimed = h
        .state
        .delegation()
        .list_groups(&format!("thread-{}", parent_unclaimed.get()))
        .await
        .unwrap();
    assert!(before_unclaimed.groups[0].rollup_message_id.is_none());

    // Recovery sweep heals BOTH the unclaimed group (Phase A) and the unacked wake (Phase C).
    let report = h.state.delegation().sweep_recovery().await.unwrap();
    assert_eq!(report.claimed_rollups, 1);
    assert_eq!(report.woken_groups, 2);
    assert_eq!(report.acked_groups, 2);
    let after = h
        .state
        .delegation()
        .list_groups(&format!("thread-{}", parent.get()))
        .await
        .unwrap();
    assert!(after.groups[0].wake_acked);
    let after_unclaimed = h
        .state
        .delegation()
        .list_groups(&format!("thread-{}", parent_unclaimed.get()))
        .await
        .unwrap();
    assert!(after_unclaimed.groups[0].rollup_message_id.is_some());
    assert!(after_unclaimed.groups[0].wake_acked);

    // Repeating sweep is completely idempotent.
    let second = h.state.delegation().sweep_recovery().await.unwrap();
    assert_eq!(second.claimed_rollups, 0);
    assert_eq!(second.woken_groups, 0);
}

// 6. OnEachTerminal emits exactly once per child (child_rollup_notified_at idempotency).
#[tokio::test]
async fn on_each_terminal_emits_exactly_once_per_child() {
    let h = Harness::new().await;
    h.create_agent("a1", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    h.create_agent("a2", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    let (parent, _) = h.create_bounded_thread("Each Parent", "main", None).await;
    let resp = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", parent.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({ "title": "One", "assigneeAgentId": "a1" }))
                        .unwrap(),
                    serde_json::from_value(json!({ "title": "Two", "assigneeAgentId": "a2" }))
                        .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::OnEachTerminal,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: true,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let c0 = RoomId::new(resp.children[0].thread_id.get());
    let c1 = RoomId::new(resp.children[1].thread_id.get());

    h.state.delegation().complete_child(c0, None).await.unwrap();
    let _ = h.state.delegation().sweep_recovery().await.unwrap();
    h.state.delegation().complete_child(c1, None).await.unwrap();
    let _ = h.state.delegation().sweep_recovery().await.unwrap();

    let messages = h
        .db()
        .await
        .messages()
        .latest_page(parent, 50)
        .await
        .unwrap()
        .messages;
    let handoffs = messages
        .iter()
        .filter(|m| m.text.contains('\u{2192}'))
        .count();
    let terminals = messages
        .iter()
        .filter(|m| !m.text.contains('\u{2192}'))
        .count();
    assert_eq!(handoffs, 2, "one quiet handoff line per child");
    assert_eq!(terminals, 2);
    assert_eq!(messages.len(), 4);
}

// 7. Agent MCP allow_reentry returns 403 human_owner_required, External->Internal returns 403,
//    and CodingRunner children receive deterministic worktree path/branch.
#[tokio::test]
async fn mcp_allow_reentry_forbidden_external_denied_and_deterministic_worktree() {
    let h = Harness::new().await;
    let coder = h
        .create_agent("coder", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    let (space_st, space_body) = h
        .json_req(
            Method::POST,
            paths::SPACES,
            &h.bearer,
            Some(json!({ "name": "External Client" })),
        )
        .await;
    assert_eq!(space_st, 201, "create external space: {space_body}");
    let ext_space_id = serde_json::from_str::<Value>(&space_body).unwrap()["id"]
        .as_i64()
        .unwrap();
    let (ext_st, ext_body) = h
        .json_req(
            Method::POST,
            paths::AGENTS,
            &h.bearer,
            Some(json!({
                "id": "ext",
                "name": "ext",
                "principal": "External Client",
                "createDmRoom": false,
                "principalKind": "external_principal",
                "homeSpace": ext_space_id,
                "maxConcurrentThreads": 4
            })),
        )
        .await;
    assert_eq!(ext_st, 200, "create ext agent: {ext_body}");
    let (parent, task_id) = h.create_bounded_thread("MCP Parent", "coder", None).await;

    let parent_fence = h
        .db()
        .await
        .rooms()
        .fence_token_of(parent)
        .await
        .unwrap()
        .unwrap();
    let token = h
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: coder.id.clone(),
                space_id: SpaceId::PERSONAL,
                scope_id: parent,
                thread_id: Some(parent),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::ChatTurn,
                policy: ExecutionPolicy::Interactive,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: parent,
                    agent_id: coder.id.clone(),
                },
                fence_token: parent_fence,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Room,
            task_id,
            None,
        )
        .unwrap();

    let (st, body) = h
        .json_req(
            Method::POST,
            paths::MCP_ROOM,
            token.as_str(),
            Some(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "thread_delegate",
                    "arguments": {
                        "parent": format!("thread-{}", parent.get()),
                        "allow_reentry": true,
                        "children": [{ "title": "Loop", "assignee_agent_id": "coder" }]
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, 403, "expected 403 human_owner_required, got {body}");
    assert_eq!(
        serde_json::from_str::<ErrorBody>(&body)
            .unwrap()
            .code
            .as_deref(),
        Some("human_owner_required")
    );

    // ExternalPrincipal -> InternalSpecialist denied with 403.
    let ext_err = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", parent.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({
                        "title": "Escalate", "assigneeAgentId": "coder"
                    }))
                    .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: false,
                allow_reentry: false,
            },
            DelegateCaller::AgentMcp {
                actor_agent_id: AgentId::parse("ext").unwrap(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(ext_err.http_status(), 403);
    assert_eq!(ext_err.code(), "external_delegation_forbidden");

    // CodingRunner child receives deterministic worktree path and branch.
    let (runner_parent, _) = h.create_bounded_thread("Runner Root", "main", None).await;
    let runner_resp = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", runner_parent.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({
                        "title": "Patch",
                        "assigneeAgentId": "coder",
                        "runtimeKind": "coding_runner"
                    }))
                    .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: true,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let child_id = RoomId::new(runner_resp.children[0].thread_id.get());
    assert_eq!(
        runner_resp.children[0].worktree_path.as_deref(),
        Some(deterministic_worktree_path(child_id).as_str())
    );
    assert_eq!(
        runner_resp.children[0].worktree_branch.as_deref(),
        Some(deterministic_worktree_branch(child_id).as_str())
    );
}

// 8. 25th active Thread in subtree (MAX_ACTIVE_SUBTREE_THREADS = 24) returns 422.
#[tokio::test]
async fn twenty_fifth_active_thread_in_subtree_returns_422() {
    let h = Harness::new().await;
    for name in ["l1", "l2"] {
        h.create_agent(name, 32, PrincipalKind::InternalSpecialist, None, None)
            .await;
    }
    let (root, _) = h.create_bounded_thread("Root 24", "main", None).await;
    // Root = 1 active. Add 4 depth-1 children (total active = 5).
    let d1 = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", root.get()),
            DelegateThreadRequest {
                children: (0..4)
                    .map(|i| {
                        serde_json::from_value(json!({
                            "title": format!("D1-{i}"), "assigneeAgentId": "l1"
                        }))
                        .unwrap()
                    })
                    .collect(),
                summary_title: None,
                rollup_policy: RollupPolicy::Manual,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: false,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();

    // Add 5 grandchildren under each of the 4 depth-1 nodes -> 20? Add 19 so total = 24.
    let counts = [6, 6, 6, 1];
    for (idx, count) in counts.into_iter().enumerate() {
        let p = d1.children[idx].thread_id.get();
        let (st, body) = h
            .json_req(
                Method::POST,
                &paths::thread_delegate(&format!("thread-{p}")),
                &h.bearer,
                Some(json!({
                    "children": (0..count).map(|i| json!({
                        "title": format!("D2-{idx}-{i}"), "assigneeAgentId": "l2"
                    })).collect::<Vec<_>>(),
                    "suspendParent": false,
                    "rollupPolicy": "manual"
                })),
            )
            .await;
        assert_eq!(st, 200, "batch {idx}: {body}");
    }
    // Subtree now holds 1 + 4 + 19 = 24 active Threads (exact cap).
    assert_eq!(1 + 4 + 19, MAX_ACTIVE_SUBTREE_THREADS);

    // 25th active Thread MUST return 422 subtree_limit_exceeded!
    let p_last = d1.children[3].thread_id.get();
    let (st, body) = h
        .json_req(
            Method::POST,
            &paths::thread_delegate(&format!("thread-{p_last}")),
            &h.bearer,
            Some(json!({
                "children": [{ "title": "Overflow", "assigneeAgentId": "l2" }],
                "suspendParent": false,
                "rollupPolicy": "manual"
            })),
        )
        .await;
    assert_eq!(st, 422, "expected 422, got {body}");
    assert_eq!(
        serde_json::from_str::<ErrorBody>(&body)
            .unwrap()
            .code
            .as_deref(),
        Some("subtree_limit_exceeded")
    );
}

// 9. thread_assign introducing a cycle over BOTH parent_thread_id and depends_on is rejected.
#[tokio::test]
async fn thread_assign_rejects_depends_on_cycle_and_emits_assigned_event() {
    let h = Harness::new().await;
    h.create_agent("a", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    h.create_agent("b", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    h.create_agent("c", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;

    let (parent, _) = h.create_bounded_thread("Assign Root", "main", None).await;
    let resp = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", parent.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({ "title": "First", "assigneeAgentId": "a" }))
                        .unwrap(),
                    serde_json::from_value(json!({
                        "title": "Second", "assigneeAgentId": "b", "dependsOnIndices": [0]
                    }))
                    .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::Manual,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: false,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let second_id = resp.children[1].thread_id.get();
    let mut rx = h.state.plugins().events().subscribe();

    // Assigning Second (which depends_on First owned by "a") to "a" -> 409 delegation_cycle.
    let (st, body) = h
        .json_req(
            Method::POST,
            &paths::thread_assign(&format!("thread-{second_id}")),
            &h.bearer,
            Some(json!({ "assigneeKind": "agent", "assigneeAgentId": "a" })),
        )
        .await;
    assert_eq!(st, 409, "{body}");
    assert_eq!(
        serde_json::from_str::<ErrorBody>(&body)
            .unwrap()
            .code
            .as_deref(),
        Some("delegation_cycle")
    );

    // Valid reassignment to "c" succeeds and emits kernel.thread.assigned.
    let (ok_st, ok_body) = h
        .json_req(
            Method::POST,
            &paths::thread_assign(&format!("thread-{second_id}")),
            &h.bearer,
            Some(json!({ "assigneeKind": "agent", "assigneeAgentId": "c" })),
        )
        .await;
    assert_eq!(ok_st, 200, "{ok_body}");
    let topics = collect_kernel_topics(&mut rx);
    assert!(topics.iter().any(|t| t == TOPIC_THREAD_ASSIGNED));
}

// 10. Leaf-only Agent spend prevents 2x double-counting under supervise::compute_budget_summaries,
//     thread_work.budget_spent_cents rolls up to parent, and kernel.budget.brake fires.
#[tokio::test]
async fn leaf_only_agent_spend_avoids_double_counting_and_rolls_up_threads() {
    let h = Harness::new().await;
    h.create_agent(
        "mgr",
        4,
        PrincipalKind::InternalSpecialist,
        None,
        Some(1_000),
    )
    .await;
    h.create_agent(
        "leaf",
        4,
        PrincipalKind::InternalSpecialist,
        Some("mgr"),
        Some(300),
    )
    .await;
    let mut rx = h.state.plugins().events().subscribe();

    let (parent, _) = h
        .create_bounded_thread("Budget Parent", "mgr", Some(1_000))
        .await;
    let resp = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", parent.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({
                        "title": "Budget Child",
                        "assigneeAgentId": "leaf",
                        "budgetAllocatedCents": 300
                    }))
                    .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::Manual,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: false,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let child = RoomId::new(resp.children[0].thread_id.get());

    let res = h
        .state
        .budget_ledger()
        .reserve_turn(AgentId::parse("leaf").unwrap(), Some(child), None, 280, 1)
        .await
        .unwrap();
    let settled = h
        .state
        .budget_ledger()
        .settle_turn(&res.id, 260)
        .await
        .unwrap();
    assert_eq!(settled.refunded_cents, 20);
    assert_eq!(settled.rolled_up_threads, vec![child, parent]);

    let db = h.db().await;
    let agents = db.agents().list().await.unwrap();
    let mgr = agents.iter().find(|a| a.id.as_str() == "mgr").unwrap();
    let leaf = agents.iter().find(|a| a.id.as_str() == "leaf").unwrap();
    // Leaf-only: mgr own spend stays 0, leaf own spend is 260!
    assert_eq!(mgr.budget_spent_cents, 0);
    assert_eq!(leaf.budget_spent_cents, 260);

    let tree = build_supervision_tree(
        agents
            .iter()
            .map(opensecond_core::supervise::agent_to_supervise_input),
    )
    .unwrap();
    let summaries = compute_budget_summaries(
        &tree,
        agents.iter().map(|a| AgentBudgetInput {
            id: a.id.as_str(),
            limit_cents: a.budget_limit_cents,
            own_spent_cents: a.budget_spent_cents,
        }),
    );
    // ZERO 2x double-counting!
    assert_eq!(summaries["mgr"].subtree_spent_cents, 260);
    assert_eq!(summaries["leaf"].own_spent_cents, 260);

    // Parent Thread budget_spent_cents rolled up to 260 too.
    let parent_meta = db
        .delegation()
        .get_thread_delegation_meta(parent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent_meta.budget_spent_cents, 260);

    // kernel.budget.brake fired because 260 / 300 >= soft warn threshold.
    let topics = collect_kernel_topics(&mut rx);
    assert!(topics.iter().any(|t| t == TOPIC_BUDGET_BRAKE));

    // agent_spend remains completely empty (separate multi-currency payment ledger).
    let sql_conn = sea_orm::Database::connect(format!(
        "sqlite://{}?mode=rw",
        h.dir.path().join("opensecond.db").display()
    ))
    .await
    .unwrap();
    let spend_rows = sql_conn
        .query_one_raw(Statement::from_string(
            sea_orm::DatabaseBackend::Sqlite,
            "SELECT COUNT(*) FROM agent_spend",
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(spend_rows.try_get_by_index::<i64>(0).unwrap(), 0);
}

// 11. CancelMode::Cascade atomically cancels descendants, bumps fences, withdraws approvals,
//     revokes tokens, refunds holds, and triggers LeaseRevoker.
#[tokio::test]
async fn cascade_cancel_revokes_tokens_approvals_holds_and_notifies_revoker() {
    let h = Harness::new().await;
    h.create_agent("c1", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    h.create_agent("c2", 4, PrincipalKind::InternalSpecialist, None, None)
        .await;
    let (root, _) = h
        .create_bounded_thread("Cascade Root", "main", Some(1_000))
        .await;
    let r1 = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", root.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({
                        "title": "Mid", "assigneeAgentId": "c1", "budgetAllocatedCents": 400
                    }))
                    .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::Manual,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: false,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let mid = RoomId::new(r1.children[0].thread_id.get());
    let r2 = h
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", mid.get()),
            DelegateThreadRequest {
                children: vec![
                    serde_json::from_value(json!({
                        "title": "Leaf", "assigneeAgentId": "c2", "budgetAllocatedCents": 150
                    }))
                    .unwrap(),
                ],
                summary_title: None,
                rollup_policy: RollupPolicy::Manual,
                dependency_failure_policy: DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: false,
                allow_reentry: false,
            },
            DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    let leaf = RoomId::new(r2.children[0].thread_id.get());
    let leaf_task_id = opensecond_core::task::TaskId::new(leaf.get());

    // Attach open approval and bearer token on leaf's fence 1.
    let db = h.db().await;
    let (approval, _) = db
        .approvals()
        .create_or_find_pending(
            &NewApproval {
                agent: AgentId::parse("c2").unwrap(),
                kind: ActionKind::Send,
                target: "dest@example.com".to_owned(),
                summary: "Send output".to_owned(),
                text: Some("body".to_owned()),
                files: Vec::new(),
                approver: Approver::Owner,
                amount_cents: None,
                task: Some(leaf_task_id),
                guest_routed: false,
            },
            h.clock.now(),
        )
        .await
        .unwrap();
    db.approvals()
        .bind_execution(approval.id, None, Some(RuntimeKind::GuardedWorker), Some(1))
        .await
        .unwrap();
    let leaf_tok = h
        .state
        .execution_tokens()
        .issue_in_memory(
            ExecutionIdentity {
                actor_agent_id: AgentId::parse("c2").unwrap(),
                space_id: SpaceId::PERSONAL,
                scope_id: leaf,
                thread_id: Some(leaf),
                run_id: None,
                session_id: None,
                runtime_kind: RuntimeKind::GuardedWorker,
                policy: ExecutionPolicy::Guarded,
                lane: ExecutionLaneKey::ThreadWork {
                    thread_id: leaf,
                    agent_id: AgentId::parse("c2").unwrap(),
                },
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            EndpointKind::Worker,
            Some(leaf_task_id),
            None,
        )
        .unwrap();

    let before_revoker = h.revoker.thread_calls.load(Ordering::SeqCst);
    let (st, body) = h
        .json_req(
            Method::POST,
            &paths::thread_cancel_delegation(&format!("thread-{}", root.get())),
            &h.bearer,
            Some(json!({ "mode": "cascade" })),
        )
        .await;
    assert_eq!(st, 200, "{body}");
    let canceled: CancelDelegationResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(canceled.canceled_thread_ids.len(), 3);
    assert_eq!(canceled.canceled_thread_ids[0].get(), leaf.get());
    assert_eq!(canceled.canceled_thread_ids[1].get(), mid.get());
    assert_eq!(canceled.canceled_thread_ids[2].get(), root.get());
    assert_eq!(canceled.withdrawn_approvals, 1);
    assert_eq!(canceled.refunded_cents, 550);
    assert_eq!(
        h.state
            .execution_tokens()
            .resolve(leaf_tok.as_str(), EndpointKind::Worker),
        None
    );
    assert!(h.revoker.thread_calls.load(Ordering::SeqCst) >= before_revoker + 3);
    assert_eq!(
        db.approvals()
            .get(approval.id)
            .await
            .unwrap()
            .unwrap()
            .state,
        RequestState::Withdrawn
    );
    let _ = DelegationGroupListResponse {
        thread_id: opensecond_api::ids::RoomId::new(root.get()),
        groups: Vec::new(),
    };
}
