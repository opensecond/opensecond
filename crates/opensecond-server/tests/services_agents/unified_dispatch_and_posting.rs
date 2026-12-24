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
