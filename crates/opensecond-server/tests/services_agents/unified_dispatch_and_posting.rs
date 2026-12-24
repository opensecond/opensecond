//! End-to-end tests for unified runner dispatch, member-scoped room posting, `@mention` Space
//! resolution, delegation handoffs, Space/target inheritance, 2-minute start-deadline sweeping,
//! and specialist `thread_ask` Needs You cards.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests assert explicit end-to-end state and wire payloads"
)]

use std::collections::BTreeMap;

use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_api::room_target::{PinnedTarget, RoomTarget};
use opensecond_api::state::State;
use opensecond_api::task_live::IdleCode;
use opensecond_core::agents::AgentId;
use opensecond_core::compute::{AgentBrain, ComputeTarget, CostClass, DriverKind};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::room_target::ResolvedTarget;
use opensecond_core::scope::{AgentMode, LanePolicy, RosterEntry, ScopeRole};
use opensecond_core::task::{Owner, TaskId, ThreadAssignee, Who};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewSpace, NewTask, RoomStoreError};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};

async fn create_agent(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    id: &str,
    name: &str,
    principal: &str,
    space_id: SpaceId,
) -> (AgentId, RoomId) {
    let res = app
        .call(Call::post(paths::AGENTS).token(session).json(&json!({
            "id": id,
            "name": name,
            "principal": principal,
            "principalKind": if principal == "owner" {
                "internal_specialist"
            } else {
                "external_principal"
            },
            "homeSpace": space_id.get(),
            "createDmRoom": true,
        })))
        .await;
    assert_eq!(res.status, 200, "create_agent({id}): {}", res.text);
    let dm = RoomId::new(res.json()["agent"]["room"].as_i64().unwrap());
    (AgentId::parse(id).unwrap(), dm)
}

async fn call_room_mcp_as(
    app: &TestApp,
    agent_id: &AgentId,
    room: RoomId,
    tool: &str,
    arguments: Value,
) -> CallToolResult {
    let db = Database::connect(&app.url).await.unwrap();
    let space_id = db
        .rooms()
        .space_of(room)
        .await
        .unwrap()
        .unwrap_or(SpaceId::PERSONAL);
    let fence_token = match db.rooms().get(room).await.unwrap().and_then(|r| r.task) {
        Some(tid) => db
            .tasks()
            .fence_token_of_task(tid)
            .await
            .unwrap()
            .unwrap_or(1),
        None => 1,
    };
    let token = app
        .state
        .execution_tokens()
        .issue_in_memory(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: agent_id.clone(),
                space_id,
                scope_id: room,
                thread_id: Some(room),
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_core::execution::ExecutionLaneKey::DirectDm {
                    room_id: room,
                    agent_id: agent_id.clone(),
                },
                fence_token,
                delegation: None,
                is_guest: false,
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let answer = app
        .call(
            Call::post(paths::MCP_ROOM)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": tool, "arguments": arguments }
                })),
        )
        .await;
    assert_eq!(answer.status, 200, "{tool}: {}", answer.text);
    let reply: RpcResponse = answer.read_as();
    serde_json::from_value(reply.result.unwrap()).unwrap()
}

#[tokio::test]
async fn strict_acp_configured_agent_dispatches_on_acp_runner_and_fails_fast_without_one() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let (agent_id, dm_room) = create_agent(
        &app,
        &session,
        "gemini-spec",
        "Gemini Specialist",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;

    let db = Database::connect(&app.url).await.unwrap();
    let acp_target = ComputeTarget {
        device: "acp-box".to_owned(),
        instance_id: "acp-box-acp".to_owned(),
        driver: DriverKind::Acp,
        continuation_family: "acp:acp-box-acp".to_owned(),
        model: "gemini-pro".to_owned(),
        options: BTreeMap::new(),
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: false,
        supports_guarded_gate: true,
    };
    db.compute()
        .set_brain(
            &AgentBrain {
                agent_id: agent_id.as_str().to_owned(),
                primary: None,
                policy_id: None,
                options: BTreeMap::new(),
                work: Some(acp_target),
                work_options: BTreeMap::new(),
                low_effort_events: false,
                strict_provider: true,
                mode: None,
                updated_at: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();

    // First verify fail-fast when ONLY a non-ACP runner is online.
    app.runners
        .on(&[("claude-box", "Claude Box", "tok-claude")]);
    app.runners.answer(
        "claude-box",
        "/providers",
        json!({ "instances": [{ "id": "c1", "driver": "claude", "enabled": true, "health": { "installed": true, "auth": "authenticated" } }] }),
    );
    app.state.runners().heard("claude-box");

    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Strict ACP job".to_owned(),
                body: Some("Analyze architecture.".to_owned()),
                owner: Some(Owner::Assistant),
                room: Some(dm_room),
                thread: Some(opensecond_db::NewTaskThread {
                    parent: dm_room,
                    anchor: None,
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let thread_room = db.rooms().of_task(task.id).await.unwrap().unwrap().id;
    db.tasks()
        .assign_thread(
            thread_room,
            &ThreadAssignee::Agent(agent_id.clone()),
            app.clock_now(),
        )
        .await
        .unwrap();

    let outcome = app.state.tasks().workers().kickoff(task.id).await;
    assert!(
        matches!(
            outcome,
            opensecond_server::services::tasks::KickoffOutcome::Deferred(ref idle)
                if idle.code == IdleCode::PlacementFailed
        ),
        "expected PlacementFailed, got {outcome:?}"
    );
    assert_eq!(app.runners.requests_to("/sessions").len(), 0);

    let state_failed: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let issue = state_failed
        .issues
        .iter()
        .find(|i| i.id.get() == task.id.get())
        .unwrap();
    assert_eq!(
        issue
            .live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::PlacementFailed)
    );
    assert!(
        state_failed.needs.as_ref().is_some_and(|n| n.tasks >= 1),
        "owner-actionable placement failure must surface in needs: {:?}",
        state_failed.needs
    );

    // Now bring online an ACP-capable runner advertising `gemini-pro`: dispatches cleanly with no ACP ban.
    app.runners.on(&[
        ("claude-box", "Claude Box", "tok-claude"),
        ("acp-box", "ACP Box", "tok-acp"),
    ]);
    app.runners.answer(
        "acp-box",
        "/info",
        json!({
            "engines": [{ "kind": "acp", "available": true, "models": ["gemini-pro"] }]
        }),
    );
    app.runners.answer(
        "acp-box",
        "/accounts",
        json!({
            "accounts": [],
            "engines": [{ "kind": "acp", "available": true, "models": ["gemini-pro"] }]
        }),
    );
    app.runners.answer(
        "acp-box",
        "/providers",
        json!({
            "instances": [{
                "id": "acp-box-acp",
                "driver": "acp",
                "device": "acp-box",
                "label": "ACP",
                "initials": "AC",
                "enabled": true,
                "order": 1,
                "continuationFamily": "acp:acp-box-acp",
                "health": { "installed": true, "auth": "authenticated" },
                "source": "runner",
                "config": { "models": ["gemini-pro"] }
            }]
        }),
    );
    app.runners.answer(
        "acp-box",
        "/sessions",
        json!({ "id": "r-acp1", "turn": "r-acp1:1", "cwd": "~", "model": "gemini-pro" }),
    );
    app.state
        .runners()
        .refresh_accounts("acp-box")
        .await
        .unwrap();
    app.state.runners().heard("acp-box");

    app.state.tasks().start_worker(task.id).await.unwrap();
    let reqs = app.runners.requests_to("/sessions");
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    assert_eq!(reqs[0].machine, "acp-box");
    assert_eq!(
        reqs[0].body.as_ref().unwrap()["model"].as_str(),
        Some("gemini-pro")
    );
}

#[tokio::test]
async fn member_scoped_room_send_enforces_membership_external_block_guest_and_rate_limit() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (member_id, member_dm) = create_agent(
        &app,
        &session,
        "helper-a",
        "Helper A",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let (outsider_id, outsider_dm) = create_agent(
        &app,
        &session,
        "helper-b",
        "Helper B",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let other_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Client Space".to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            now,
        )
        .await
        .unwrap();
    let (external_id, external_dm) = create_agent(
        &app,
        &session,
        "ext-bot",
        "External Bot",
        "External Ltd",
        other_space.id,
    )
    .await;

    let channel = db.rooms().create("eng", now).await.unwrap();
    db.scopes()
        .put_agent(
            channel.id,
            &RosterEntry {
                agent: member_id.clone(),
                mode: AgentMode::Mention,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                share_past_messages: true,
                history_cutoff_message_id: None,
                added_by: Some("owner".to_owned()),
                added_at: now,
            },
        )
        .await
        .unwrap();

    // Non-member denied.
    let denied_non_member = call_room_mcp_as(
        &app,
        &outsider_id,
        outsider_dm,
        "room_send",
        json!({ "room": channel.id.get().to_string(), "text": "sneaking in" }),
    )
    .await;
    assert_eq!(denied_non_member.is_error, Some(true));
    assert!(text(&denied_non_member).contains("not_room_member"));

    // External-principal agent denied on owner room.
    let denied_external = call_room_mcp_as(
        &app,
        &external_id,
        external_dm,
        "room_send",
        json!({ "room": channel.id.get().to_string(), "text": "external note" }),
    )
    .await;
    assert_eq!(denied_external.is_error, Some(true));
    assert!(text(&denied_external).contains("external_principal_forbidden"));

    // Bounded ThreadGuest allowed on a bounded thread.
    let bounded = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Guest thread".to_owned(),
                owner: Some(Owner::Assistant),
                room: Some(channel.id),
                thread: Some(opensecond_db::NewTaskThread {
                    parent: channel.id,
                    anchor: None,
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let bounded_room = db.rooms().of_task(bounded.id).await.unwrap().unwrap().id;
    db.scopes()
        .put_agent(
            bounded_room,
            &RosterEntry {
                agent: external_id.clone(),
                mode: AgentMode::Mention,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::ThreadGuest,
                share_past_messages: false,
                history_cutoff_message_id: None,
                added_by: Some("owner".to_owned()),
                added_at: now,
            },
        )
        .await
        .unwrap();
    let guest_ok = call_room_mcp_as(
        &app,
        &external_id,
        external_dm,
        "room_send",
        json!({ "room": bounded_room.get().to_string(), "text": "Guest update ready." }),
    )
    .await;
    assert_ne!(guest_ok.is_error, Some(true), "{}", text(&guest_ok));

    // Same-Space member allowed up to 6 posts/hour, 7th rate-limited.
    for i in 1..=6 {
        let ok = call_room_mcp_as(
            &app,
            &member_id,
            member_dm,
            "room_send",
            json!({ "room": channel.id.get().to_string(), "text": format!("Update #{i}") }),
        )
        .await;
        assert_ne!(ok.is_error, Some(true), "post {i}: {}", text(&ok));
    }
    let seventh = call_room_mcp_as(
        &app,
        &member_id,
        member_dm,
        "room_send",
        json!({ "room": channel.id.get().to_string(), "text": "Update #7" }),
    )
    .await;
    assert_eq!(seventh.is_error, Some(true), "{}", text(&seventh));
}

#[tokio::test]
async fn mention_in_personal_dm_wakes_main_without_cross_space_bounce_and_cross_space_asks_guest() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (_agent_id, dm_room) = create_agent(
        &app,
        &session,
        "writer",
        "Writer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let other_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Other Space".to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            now,
        )
        .await
        .unwrap();
    let (_other_id, _) = create_agent(
        &app,
        &session,
        "other-bot",
        "Other Bot",
        "owner",
        other_space.id,
    )
    .await;

    // Mentioning @main in Personal Space DM room adds and wakes main with ZERO cross-Space bounce.
    let msg_main = db
        .messages()
        .append(
            NewMessage {
                room: dm_room,
                author: Author::User,
                text: "@main please review this draft".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    let routed_main = app
        .state
        .agent_turns()
        .route(dm_room, &msg_main)
        .await
        .unwrap();
    assert!(
        routed_main
            .asks
            .iter()
            .all(|a| !a.contains("belongs to another Space")),
        "false cross-Space bounce: {:?}",
        routed_main.asks
    );
    let roster_after = db.scopes().roster(dm_room).await.unwrap();
    assert!(
        roster_after.iter().any(|e| e.agent == AgentId::MAIN),
        "main must be added to same-Space DM roster: {roster_after:?}"
    );

    // Genuinely cross-Space mention in a bounded thread asks for explicit guest invite.
    let bounded = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Bounded review".to_owned(),
                owner: Some(Owner::Assistant),
                room: Some(RoomId::MAIN),
                thread: Some(opensecond_db::NewTaskThread {
                    parent: RoomId::MAIN,
                    anchor: None,
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let bounded_room = db.rooms().of_task(bounded.id).await.unwrap().unwrap().id;
    let msg_cross = db
        .messages()
        .append(
            NewMessage {
                room: bounded_room,
                author: Author::User,
                text: "@other-bot take a look".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    let routed_cross = app
        .state
        .agent_turns()
        .route(bounded_room, &msg_cross)
        .await
        .unwrap();
    assert!(
        routed_cross
            .asks
            .iter()
            .any(|a| a.contains("belongs to another Space")),
        "expected cross-Space guest invite prompt: {:?}",
        routed_cross.asks
    );
}

#[tokio::test]
async fn delegation_posts_one_quiet_handoff_line_and_origin_room_plus_space_default_target_work() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-del1", "turn": "r-del1:1", "cwd": "/work/proj", "model": "claude-sonnet-5-5" }),
    );
    app.state.runners().heard("box");

    // Creating a room in an invalid Space fails closed.
    let bad_space = db
        .rooms()
        .create_owner_in_space("Ghost", None, SpaceId::new(99_999), now)
        .await;
    assert!(matches!(bad_space, Err(RoomStoreError::InvalidSpace(_))));

    // Space default target fallback works when neither room nor parent is pinned.
    app.state
        .room_targets()
        .set_space_target(
            SpaceId::PERSONAL,
            Some(RoomTarget::Pinned(PinnedTarget {
                machine: "box".into(),
                cwd: "/work/space-default".to_owned(),
                worktree: false,
            })),
        )
        .await
        .unwrap();
    let unpinned = db.rooms().create("unpinned", now).await.unwrap();
    assert!(matches!(
        app.state.room_targets().resolve_for(unpinned.id).await.unwrap(),
        ResolvedTarget::Hut { ref pinned, .. } if pinned.machine == "box" && pinned.cwd == "/work/space-default"
    ));

    // Create specialist agent + pinned channel `#general`.
    let (spec_id, dm_room) = create_agent(
        &app,
        &session,
        "specialist",
        "Specialist",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let res = app
        .call(
            Call::put(&format!("/api/agents/{}/tools", spec_id.as_str()))
                .token(&session)
                .json(&json!({ "tools": [{ "kind": "server", "name": "task_create" }] })),
        )
        .await;
    assert_eq!(res.status, 200, "{}", res.text);
    let general = db.rooms().create("general", now).await.unwrap();
    db.scopes()
        .put_agent(
            general.id,
            &RosterEntry {
                agent: spec_id.clone(),
                mode: AgentMode::Active,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::Member,
                share_past_messages: true,
                history_cutoff_message_id: None,
                added_by: None,
                added_at: now,
            },
        )
        .await
        .unwrap();
    db.settings()
        .set(
            &opensecond_db::room_target_key(general.id),
            &RoomTarget::Pinned(PinnedTarget {
                machine: "box".into(),
                cwd: "/work/general".to_owned(),
                worktree: false,
            }),
        )
        .await
        .unwrap();

    // AgentTaskCreate from `#general` preserves origin room `#general` (NOT dm_room_id).
    let created = call_room_mcp_as(
        &app,
        &spec_id,
        general.id,
        "task_create",
        json!({
            "title": "Pinned channel task",
            "requested_by": "owner",
            "brief": "Check build pipeline from the general channel."
        }),
    )
    .await;
    assert_ne!(created.is_error, Some(true), "{}", text(&created));
    let key = text(&created).split_whitespace().next().unwrap();
    let tid = TaskId::new(
        key.trim_start_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .unwrap(),
    );
    let thread_room = db.rooms().of_task(tid).await.unwrap().unwrap();
    assert_eq!(thread_room.parent, Some(general.id));
    assert_ne!(thread_room.parent, Some(dm_room));
    assert!(matches!(
        app.state.room_targets().resolve_for(thread_room.id).await.unwrap(),
        ResolvedTarget::Hut { ref pinned, .. } if pinned.cwd == "/work/general"
    ));

    // Delegation posts ONE quiet handoff line in parent room.
    let (reviewer_id, _) = create_agent(
        &app,
        &session,
        "reviewer",
        "Reviewer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let del_res = app
        .state
        .delegation()
        .delegate(
            &format!("thread-{}", thread_room.id.get()),
            opensecond_api::delegation::DelegateThreadRequest {
                children: vec![opensecond_api::delegation::DelegateChildSpec {
                    title: "Verify migration".to_owned(),
                    brief: "Run smoke checks on schema.".to_owned(),
                    assignee_agent_id: opensecond_api::ids::ConfiguredAgentId::new(
                        reviewer_id.as_str(),
                    ),
                    depends_on_indices: Vec::new(),
                    budget_allocated_cents: None,
                    guest: false,
                    runtime_kind: None,
                }],
                summary_title: None,
                rollup_policy: opensecond_api::delegation::RollupPolicy::OnAllSiblingsTerminal,
                dependency_failure_policy:
                    opensecond_api::delegation::DependencyFailurePolicy::CancelDependents,
                fail_fast: false,
                suspend_parent: false,
                allow_reentry: false,
            },
            opensecond_server::services::delegation::DelegateCaller::HumanHttp,
        )
        .await
        .unwrap();
    assert_eq!(del_res.children.len(), 1);
    let child = &del_res.children[0];
    let parent_page = db.messages().latest_page(thread_room.id, 20).await.unwrap();
    let handoff_msgs: Vec<_> = parent_page
        .messages
        .iter()
        .filter(|m| {
            m.text
                .contains(&format!("thread-{}", child.thread_id.get()))
        })
        .collect();
    assert_eq!(
        handoff_msgs.len(),
        1,
        "expected exactly one quiet handoff line: {parent_page:?}"
    );
    assert!(handoff_msgs[0].text.contains('\u{2192}'));
}

#[tokio::test]
async fn start_deadline_sweeper_and_specialist_thread_ask_surface_in_needs_you() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();

    // 1. 2-minute start-deadline sweeper: escalate to Main only, never create owner Needs You ask.
    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Stuck scheduled job".to_owned(),
                body: Some("Needs a runner soon.".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 0);
    app.advance_minutes(3);
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 1);
    assert!(
        db.events()
            .exists(&format!("start_deadline_main:{}", task.id.get()))
            .await
            .unwrap()
    );
    assert_eq!(
        app.state.tasks().sweep_start_deadlines().await.unwrap(),
        0,
        "second sweep must not escalate start failure into owner Needs You"
    );
    assert!(
        !db.events()
            .exists(&format!("start_deadline_needs_you:{}", task.id.get()))
            .await
            .unwrap()
    );
    let state_after: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let swept = state_after
        .issues
        .iter()
        .find(|i| i.id.get() == task.id.get())
        .unwrap();
    assert_ne!(swept.status, opensecond_api::tasks::TaskStatus::Waiting);
    assert!(swept.action.is_none());
    assert!(swept.decision.is_none());
    assert_eq!(
        state_after.needs.as_ref().map(|n| (n.tasks, n.total)),
        Some((0, 0)),
        "{:?}",
        state_after.needs
    );

    // 2. Specialist `thread_ask` works on own task (Needs You) and refuses unrelated task.
    let (spec_id, dm_room) =
        create_agent(&app, &session, "asker", "Asker", "owner", SpaceId::PERSONAL).await;
    let own = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Specialist decision".to_owned(),
                body: Some("Need owner sign-off.".to_owned()),
                owner: Some(Owner::Assistant),
                room: Some(dm_room),
                thread: Some(opensecond_db::NewTaskThread {
                    parent: dm_room,
                    anchor: None,
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let own_room = db.rooms().of_task(own.id).await.unwrap().unwrap().id;
    db.tasks()
        .assign_thread(
            own_room,
            &ThreadAssignee::Agent(spec_id.clone()),
            app.clock_now(),
        )
        .await
        .unwrap();

    let refused = call_room_mcp_as(
        &app,
        &spec_id,
        dm_room,
        "thread_ask",
        json!({
            "thread": task.id.key(),
            "action": "Touch other task",
            "question": "Should I?",
            "options": ["Yes", "No"]
        }),
    )
    .await;
    assert_eq!(refused.is_error, Some(true), "{}", text(&refused));

    let asked = call_room_mcp_as(
        &app,
        &spec_id,
        own_room,
        "thread_ask",
        json!({
            "action": "Approve launch copy",
            "question": "Ship this copy?",
            "options": ["Approve", "Not now"]
        }),
    )
    .await;
    assert_ne!(asked.is_error, Some(true), "{}", text(&asked));
    let state_asked: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let own_issue = state_asked
        .issues
        .iter()
        .find(|i| i.id.get() == own.id.get())
        .unwrap();
    assert_eq!(
        own_issue.section,
        Some(opensecond_api::task_filter::TaskState::NeedsYou)
    );
}

fn parse_created_task_id(reply: &str) -> TaskId {
    let first = reply.split_whitespace().next().unwrap();
    let digits = first
        .strip_prefix(opensecond_core::task::wire::KEY_PREFIX)
        .unwrap_or(first);
    TaskId::new(digits.parse::<i64>().unwrap())
}

fn extract_runner_mcp_token(req_body: &Value) -> String {
    let auth =
        req_body["meta"]["mcp"][opensecond_api::wire::mcp::SERVER_NAME]["headers"]["Authorization"]
            .as_str()
            .unwrap();
    auth.strip_prefix("Bearer ").unwrap().to_owned()
}

fn turn_finished_event(
    machine: &str,
    session_id: &str,
    task_id: TaskId,
    title: &str,
    at: jiff::Timestamp,
    last: &str,
) -> Value {
    json!({
        "machine": machine,
        "kind": "turn_finished",
        "at": at.to_string(),
        "session": {
            "id": session_id,
            "title": title,
            "status": "completed",
            "meta": {
                opensecond_api::wire::session_meta::TASK: task_id.get(),
            }
        },
        "turn": {
            "id": format!("{session_id}:1"),
            "outcome": "completed",
            "last": last,
        }
    })
}

async fn setup_designer_agent(
    app: &TestApp,
    session: &opensecond_core::session::Session,
) -> (AgentId, RoomId) {
    let db = Database::connect(&app.url).await.unwrap();
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Design Space".to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let (agent_id, dm_room) = create_agent(
        app,
        session,
        "designer",
        "Product Designer",
        "owner",
        space.id,
    )
    .await;
    let grant_tools = app
        .call(
            Call::put("/api/agents/designer/tools")
                .token(session)
                .json(&json!({
                    "tools": [
                        { "kind": "server", "name": "tasks" },
                        { "kind": "server", "name": "task_create" },
                        { "kind": "server", "name": "task_send" }
                    ]
                })),
        )
        .await;
    assert_eq!(grant_tools.status, 200, "{}", grant_tools.text);
    (agent_id, dm_room)
}

#[tokio::test]
async fn dispatched_configured_agent_task_gets_mcp_lease_and_completed_run_never_fails_deadline() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (agent_id, dm_room) = setup_designer_agent(&app, &session).await;

    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-des1", "turn": "r-des1:1", "cwd": "~" }),
    );
    app.state.runners().heard("box");

    let created = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_create",
        json!({
            "title": "Design exploration",
            "brief": "Create three light and dark mobile layout options for review.",
            "requested_by": "owner"
        }),
    )
    .await;
    assert_ne!(created.is_error, Some(true), "{}", text(&created));
    let task_id = parse_created_task_id(text(&created));

    let reqs = app.runners.requests_to("/sessions");
    assert_eq!(reqs.len(), 1);
    let body = reqs[0].body.as_ref().expect("POST /sessions body");
    let mcp_url = body["meta"]["mcp"][opensecond_api::wire::mcp::SERVER_NAME]["url"]
        .as_str()
        .expect("meta.mcp.opensecond.url");
    assert!(mcp_url.ends_with(paths::MCP_RUNNER), "url={mcp_url}");
    let tok = extract_runner_mcp_token(body);
    let grant = app
        .state
        .execution_tokens()
        .resolve(&tok, opensecond_core::execution::EndpointKind::Runner)
        .expect("runner execution lease must be active");
    assert_eq!(grant.grant.identity.actor_agent_id, agent_id);
    assert_eq!(grant.grant.identity.session_id.as_deref(), Some("r-des1"));
    assert_eq!(grant.task_id, Some(task_id));

    // Advance 5 minutes while running, then finish the turn without closing the task to done.
    app.advance_minutes(5);
    app.state
        .runners()
        .event(
            "box",
            &turn_finished_event(
                "box",
                "r-des1",
                task_id,
                "Design exploration",
                app.clock_now(),
                "Completed three layout options.",
            ),
        )
        .await
        .unwrap();

    // Wait past the 2-minute start deadline and sweep: a completed run must never be stamped as
    // a start failure.
    app.advance_minutes(3);
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 0);
    assert!(
        !db.events()
            .exists(&format!("start_deadline_main:{}", task_id.get()))
            .await
            .unwrap()
    );
    let history = app.state.tasks().history_of(task_id).await.unwrap();
    assert!(
        history
            .iter()
            .all(|line| !line.text.starts_with("Start failure:")),
        "unexpected Start failure note: {history:?}"
    );
}

#[tokio::test]
async fn slot_queued_tasks_skip_start_deadline_while_busy_and_auto_start_when_slot_opens() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        max_working: Some(1),
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (agent_id, dm_room) = setup_designer_agent(&app, &session).await;

    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-slot1", "turn": "r-slot1:1", "cwd": "~" }),
    );
    app.state.runners().heard("box");

    let first = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_create",
        json!({
            "title": "First design exploration",
            "brief": "Produce the first set of layout explorations.",
            "requested_by": "owner"
        }),
    )
    .await;
    assert_ne!(first.is_error, Some(true), "{}", text(&first));
    let task_a = parse_created_task_id(text(&first));

    let second = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_create",
        json!({
            "title": "Second design exploration",
            "brief": "Produce the second set of layout explorations.",
            "requested_by": "owner"
        }),
    )
    .await;
    assert_ne!(second.is_error, Some(true), "{}", text(&second));
    let task_b = parse_created_task_id(text(&second));

    assert_eq!(app.runners.requests_to("/sessions").len(), 1);
    let state_before: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let issue_a = state_before
        .issues
        .iter()
        .find(|i| i.id.get() == task_a.get())
        .unwrap();
    let issue_b = state_before
        .issues
        .iter()
        .find(|i| i.id.get() == task_b.get())
        .unwrap();
    assert_eq!(issue_a.status, opensecond_api::tasks::TaskStatus::Working);
    assert_eq!(issue_b.status, opensecond_api::tasks::TaskStatus::Todo);
    assert_eq!(
        issue_b
            .live
            .as_ref()
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::SlotsBusy)
    );

    // Waiting 5 minutes behind a full runner slot is NOT a start failure.
    app.advance_minutes(5);
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 0);
    assert!(
        !db.events()
            .exists(&format!("start_deadline_main:{}", task_b.get()))
            .await
            .unwrap()
    );
    let hist_b = app.state.tasks().history_of(task_b).await.unwrap();
    assert!(
        hist_b
            .iter()
            .all(|line| !line.text.starts_with("Start failure:")),
        "unexpected Start failure on queued task: {hist_b:?}"
    );
    let state_still_queued: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    assert_eq!(
        state_still_queued
            .issues
            .iter()
            .find(|i| i.id.get() == task_b.get())
            .and_then(|i| i.live.as_ref())
            .and_then(|l| l.idle.as_ref())
            .map(|i| &i.code),
        Some(&IdleCode::SlotsBusy)
    );

    // Finishing Task A frees the slot and must automatically drain Task B with its MCP lease.
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-slot2", "turn": "r-slot2:1", "cwd": "~" }),
    );
    app.state
        .runners()
        .event(
            "box",
            &turn_finished_event(
                "box",
                "r-slot1",
                task_a,
                "First design exploration",
                app.clock_now(),
                "First set finished.",
            ),
        )
        .await
        .unwrap();

    let reqs: Vec<_> = app
        .runners
        .requests_to("/sessions")
        .into_iter()
        .filter(|r| r.verb == "POST" && r.path == "/sessions")
        .collect();
    assert_eq!(
        reqs.len(),
        2,
        "expected queued task to auto-start: {reqs:?}"
    );
    let body_b = reqs[1].body.as_ref().expect("second POST /sessions body");
    let tok_b = extract_runner_mcp_token(body_b);
    let grant_b = app
        .state
        .execution_tokens()
        .resolve(&tok_b, opensecond_core::execution::EndpointKind::Runner)
        .expect("drained task must receive active runner lease");
    assert_eq!(grant_b.grant.identity.actor_agent_id, agent_id);
    assert_eq!(grant_b.task_id, Some(task_b));

    let state_after: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    let issue_b_after = state_after
        .issues
        .iter()
        .find(|i| i.id.get() == task_b.get())
        .unwrap();
    assert_eq!(
        issue_b_after.status,
        opensecond_api::tasks::TaskStatus::Working
    );
    assert_eq!(
        issue_b_after.live.as_ref().map(|l| &l.state),
        Some(&opensecond_api::task_live::LiveState::Running)
    );

    // Task A already completed its run and must not be falsely flagged after 3 more minutes.
    app.advance_minutes(3);
    assert_eq!(app.state.tasks().sweep_start_deadlines().await.unwrap(), 0);
    assert!(
        !db.events()
            .exists(&format!("start_deadline_main:{}", task_a.get()))
            .await
            .unwrap()
    );
    let hist_a = app.state.tasks().history_of(task_a).await.unwrap();
    assert!(
        hist_a
            .iter()
            .all(|line| !line.text.starts_with("Start failure:")),
        "unexpected Start failure on completed task A: {hist_a:?}"
    );
}

#[tokio::test]
async fn stopped_task_does_not_auto_restart_on_drain_and_task_send_wakes_it() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        max_working: Some(1),
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let (agent_id, dm_room) = setup_designer_agent(&app, &session).await;

    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-stop1", "turn": "r-stop1:1", "cwd": "~" }),
    );
    app.runners
        .answer("box", "/sessions/r-stop1/stop", json!({ "running": false }));
    app.state.runners().heard("box");

    let created = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_create",
        json!({
            "title": "Design draft",
            "brief": "Draft the initial screen hierarchy and component spacing.",
            "requested_by": "owner"
        }),
    )
    .await;
    assert_ne!(created.is_error, Some(true), "{}", text(&created));
    let task_id = parse_created_task_id(text(&created));
    assert_eq!(
        app.runners
            .requests_to("/sessions")
            .into_iter()
            .filter(|r| r.verb == "POST" && r.path == "/sessions")
            .count(),
        1
    );

    app.state.tasks().stop_worker(task_id).await.unwrap();
    assert_eq!(
        app.state.runner_dispatch().drain_queued().await.unwrap(),
        0,
        "manually stopped task must not auto-restart on drain"
    );
    assert_eq!(
        app.runners
            .requests_to("/sessions")
            .into_iter()
            .filter(|r| r.verb == "POST" && r.path == "/sessions")
            .count(),
        1
    );

    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-stop2", "turn": "r-stop2:1", "cwd": "~" }),
    );
    let sent = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_send",
        json!({
            "id": task_id.get(),
            "text": "Please update the light mode spacing."
        }),
    )
    .await;
    assert_ne!(sent.is_error, Some(true), "{}", text(&sent));

    let reqs: Vec<_> = app
        .runners
        .requests_to("/sessions")
        .into_iter()
        .filter(|r| r.verb == "POST" && r.path == "/sessions")
        .collect();
    assert_eq!(
        reqs.len(),
        2,
        "task_send must wake the stopped task: {reqs:?}"
    );
    let body = reqs[1].body.as_ref().expect("second POST /sessions body");
    assert!(
        body["prompt"]
            .as_str()
            .is_some_and(|p| p.contains("Please update the light mode spacing.")),
        "follow-up missing from prompt: {body}"
    );
    let tok = extract_runner_mcp_token(body);
    assert!(
        app.state
            .execution_tokens()
            .resolve(&tok, opensecond_core::execution::EndpointKind::Runner)
            .is_some()
    );
}

#[tokio::test]
async fn runner_reconnect_does_not_restart_completed_or_stopped_pinned_tasks_but_wakes_queued_ones()
{
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        workers: None,
        max_working: Some(2),
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let (agent_id, dm_room) = setup_designer_agent(&app, &session).await;
    let space_id = db.rooms().space_of(dm_room).await.unwrap().unwrap();

    app.runners.on(&[("box", "Workstation", "tok-box")]);
    // Agent DM rooms inherit the Space default target (matching production Space pinning).
    app.state
        .room_targets()
        .set_space_target(
            space_id,
            Some(RoomTarget::Pinned(PinnedTarget {
                machine: "box".into(),
                cwd: "/work/design".to_owned(),
                worktree: false,
            })),
        )
        .await
        .unwrap();
    app.state.runners().heard("box");

    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-pin1", "turn": "r-pin1:1", "cwd": "/work/design" }),
    );
    let created_a = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_create",
        json!({
            "title": "Completed design task",
            "brief": "Produce initial options and stop without closing task.",
            "requested_by": "owner"
        }),
    )
    .await;
    assert_ne!(created_a.is_error, Some(true), "{}", text(&created_a));
    let task_a = parse_created_task_id(text(&created_a));
    assert_eq!(
        app.runners
            .requests_to("/sessions")
            .into_iter()
            .filter(|r| r.verb == "POST" && r.path == "/sessions")
            .count(),
        1
    );

    // Finish Task A without closing it to done (stays Status::Working with completed run).
    app.state
        .runners()
        .event(
            "box",
            &turn_finished_event(
                "box",
                "r-pin1",
                task_a,
                "Completed design task",
                app.clock_now(),
                "Finished design options.",
            ),
        )
        .await
        .unwrap();

    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-pin2", "turn": "r-pin2:1", "cwd": "/work/design" }),
    );
    app.runners
        .answer("box", "/sessions/r-pin2/stop", json!({ "running": false }));
    let created_b = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_create",
        json!({
            "title": "Stopped design task",
            "brief": "Start and then stop manually.",
            "requested_by": "owner"
        }),
    )
    .await;
    assert_ne!(created_b.is_error, Some(true), "{}", text(&created_b));
    let task_b = parse_created_task_id(text(&created_b));
    assert_eq!(
        app.runners
            .requests_to("/sessions")
            .into_iter()
            .filter(|r| r.verb == "POST" && r.path == "/sessions")
            .count(),
        2
    );

    app.state.tasks().stop_worker(task_b).await.unwrap();

    // Runner reconnect must NOT restart completed Task A or manually stopped Task B.
    assert_eq!(
        app.state
            .runner_dispatch()
            .wake_tasks_for_runner("box")
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        app.runners
            .requests_to("/sessions")
            .into_iter()
            .filter(|r| r.verb == "POST" && r.path == "/sessions")
            .count(),
        2
    );

    // Take "box" offline (FakeRunner::address returns Some whenever listed), then create Task C.
    app.runners.on(&[]);
    let created_c = call_room_mcp_as(
        &app,
        &agent_id,
        dm_room,
        "task_create",
        json!({
            "title": "Queued offline design task",
            "brief": "Wait until runner box reconnects, then start.",
            "requested_by": "owner"
        }),
    )
    .await;
    assert_ne!(created_c.is_error, Some(true), "{}", text(&created_c));
    let task_c = parse_created_task_id(text(&created_c));
    assert_eq!(
        app.runners
            .requests_to("/sessions")
            .into_iter()
            .filter(|r| r.verb == "POST" && r.path == "/sessions")
            .count(),
        2
    );

    // Bring "box" back online and wake: only Task C must start.
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-pin3", "turn": "r-pin3:1", "cwd": "/work/design" }),
    );
    app.state.runners().heard("box");
    assert_eq!(
        app.state
            .runner_dispatch()
            .wake_tasks_for_runner("box")
            .await
            .unwrap(),
        1
    );
    let reqs: Vec<_> = app
        .runners
        .requests_to("/sessions")
        .into_iter()
        .filter(|r| r.verb == "POST" && r.path == "/sessions")
        .collect();
    assert_eq!(reqs.len(), 3, "expected only Task C to launch: {reqs:?}");
    let body_c = reqs[2].body.as_ref().expect("third POST /sessions body");
    assert_eq!(
        body_c["meta"][opensecond_api::wire::session_meta::TASK].as_i64(),
        Some(task_c.get())
    );
}
