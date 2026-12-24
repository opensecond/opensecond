//! Integration tests for member-scoped `agent_send(room, text, thread?)` and unified specialist
//! `room_send` enforcement: positive same-Space member/thread/runner/DM flows, attribution, SSE
//! delivery, `@mention` wakes, and negative non-member, cross-Space, external-principal,
//! external-bridge, guest, rate-cap, and hop-cap checks.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests assert explicit end-to-end state and wire payloads"
)]

use std::time::Duration;

use http_body_util::BodyExt as _;
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_core::agents::{AgentId, Channel, ChannelKind};
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, RuntimeKind,
};
use opensecond_core::message::Author;
use opensecond_core::scope::{AgentMode, LanePolicy, RosterEntry, ScopeRole};
use opensecond_core::secret_link::SecretName;
use opensecond_core::task::{Owner, Who};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewSpace, NewTask, NewTaskThread};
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

async fn add_roster(
    db: &Database,
    room: RoomId,
    agent: &AgentId,
    role: ScopeRole,
    mode: AgentMode,
    now: jiff::Timestamp,
) {
    db.scopes()
        .put_agent(
            room,
            &RosterEntry {
                agent: agent.clone(),
                mode,
                lane_policy: LanePolicy::PerChannel,
                role,
                share_past_messages: !role.is_guest(),
                history_cutoff_message_id: None,
                added_by: Some("owner".to_owned()),
                added_at: now,
            },
        )
        .await
        .unwrap();
}

async fn make_bounded_thread(app: &TestApp, db: &Database, parent: RoomId, title: &str) -> RoomId {
    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: title.to_owned(),
                owner: Some(Owner::Assistant),
                room: Some(parent),
                thread: Some(NewTaskThread {
                    parent,
                    anchor: None,
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    db.rooms().of_task(task.id).await.unwrap().unwrap().id
}

#[expect(
    clippy::too_many_arguments,
    reason = "test helper issuing scoped execution tokens across endpoints"
)]
async fn issue_token(
    app: &TestApp,
    agent_id: &AgentId,
    scope_id: RoomId,
    endpoint: EndpointKind,
    runtime_kind: RuntimeKind,
    policy: ExecutionPolicy,
    is_guest: bool,
    task_id: Option<opensecond_core::task::TaskId>,
) -> opensecond_core::Token {
    let db = Database::connect(&app.url).await.unwrap();
    let space_id = db
        .rooms()
        .space_of(scope_id)
        .await
        .unwrap()
        .unwrap_or(SpaceId::PERSONAL);
    let fence_token = match db.rooms().get(scope_id).await.unwrap().and_then(|r| r.task) {
        Some(tid) => db
            .tasks()
            .fence_token_of_task(tid)
            .await
            .unwrap()
            .unwrap_or(1),
        None => 1,
    };
    let lane = if task_id.is_some() {
        ExecutionLaneKey::ThreadWork {
            thread_id: scope_id,
            agent_id: agent_id.clone(),
        }
    } else {
        ExecutionLaneKey::Channel {
            scope_id,
            agent_id: agent_id.clone(),
        }
    };
    let identity = ExecutionIdentity {
        actor_agent_id: agent_id.clone(),
        space_id,
        scope_id,
        thread_id: task_id.map(|_| scope_id),
        run_id: None,
        session_id: None,
        runtime_kind,
        policy,
        lane,
        fence_token,
        delegation: None,
        is_guest,
    };
    let machine =
        matches!(endpoint, EndpointKind::Hut | EndpointKind::Runner).then(|| "test-box".to_owned());
    app.state
        .execution_tokens()
        .issue_in_memory(identity, endpoint, task_id, machine)
        .unwrap()
}

async fn call_mcp_with_token(
    app: &TestApp,
    path: &str,
    token: &opensecond_core::Token,
    thread_header: Option<RoomId>,
    tool: &str,
    arguments: Value,
) -> CallToolResult {
    let mut call = Call::post(path).header("authorization", &format!("Bearer {}", token.as_str()));
    let thread_val = thread_header.map(|r| format!("thread-{}", r.get()));
    if let Some(ref val) = thread_val {
        call = call.header(opensecond_api::wire::mcp::THREAD_HEADER, val);
    }
    let answer = app
        .call(call.json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments }
        })))
        .await;
    assert_eq!(answer.status, 200, "{path} {tool}: {}", answer.text);
    let reply: RpcResponse = answer.read_as();
    serde_json::from_value(reply.result.unwrap()).unwrap()
}

async fn list_mcp_tools(
    app: &TestApp,
    path: &str,
    token: &opensecond_core::Token,
    thread_header: Option<RoomId>,
) -> Vec<String> {
    let mut call = Call::post(path).header("authorization", &format!("Bearer {}", token.as_str()));
    let thread_val = thread_header.map(|r| format!("thread-{}", r.get()));
    if let Some(ref val) = thread_val {
        call = call.header(opensecond_api::wire::mcp::THREAD_HEADER, val);
    }
    let answer = app
        .call(call.json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {}
        })))
        .await;
    assert_eq!(answer.status, 200, "{path} tools/list: {}", answer.text);
    answer.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect()
}

async fn call_room_agent_send(
    app: &TestApp,
    agent_id: &AgentId,
    origin_room: RoomId,
    arguments: Value,
) -> CallToolResult {
    let tok = issue_token(
        app,
        agent_id,
        origin_room,
        EndpointKind::Room,
        RuntimeKind::ChatTurn,
        ExecutionPolicy::Interactive,
        false,
        None,
    )
    .await;
    call_mcp_with_token(app, paths::MCP_ROOM, &tok, None, "agent_send", arguments).await
}

struct LiveReader {
    body: axum::body::Body,
    buf: String,
}

impl LiveReader {
    async fn open(
        app: &TestApp,
        session: &opensecond_core::session::Session,
        room: RoomId,
    ) -> Self {
        let resp = app
            .send(
                Call::get(&format!("/api/live?room={}&v=5", room.get()))
                    .token(session)
                    .request(),
            )
            .await;
        assert_eq!(resp.status(), 200);
        Self {
            body: resp.into_body(),
            buf: String::new(),
        }
    }

    async fn next_event(&mut self) -> Option<(String, Value)> {
        loop {
            if let Some(end) = self.buf.find("\n\n") {
                let block: String = self.buf.drain(..end + 2).collect();
                let mut name = None;
                let mut data = Vec::new();
                for line in block.lines() {
                    if let Some(val) = line.strip_prefix("event: ") {
                        name = Some(val.to_owned());
                    } else if let Some(val) = line.strip_prefix("data: ") {
                        data.push(val);
                    }
                }
                if let Some(event) = name {
                    let payload = serde_json::from_str(&data.join("\n")).unwrap_or(Value::Null);
                    return Some((event, payload));
                }
                continue;
            }
            let frame = tokio::time::timeout(Duration::from_secs(3), self.body.frame())
                .await
                .ok()??
                .ok()?;
            if let Ok(bytes) = frame.into_data() {
                self.buf.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
    }
}

async fn wait_for_turn_count(
    app: &TestApp,
    pred: impl Fn(&[opensecond_server::services::talk::Turn]) -> bool,
) {
    for _ in 0..80 {
        let turns = app.assistant.turns();
        if pred(&turns) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let turns = app.assistant.turns();
    assert!(
        pred(&turns),
        "timed out waiting for expected turns; got {}",
        turns.len()
    );
}

#[tokio::test]
async fn member_posts_in_general_with_attribution_sse_thread_and_mention_wakes() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (designer, designer_dm) = create_agent(
        &app,
        &session,
        "designer",
        "Product Designer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let (reviewer, _) = create_agent(
        &app,
        &session,
        "reviewer",
        "Reviewer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let general = db.rooms().create("general", now).await.unwrap();
    let other = db.rooms().create("other", now).await.unwrap();
    add_roster(
        &db,
        general.id,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;
    add_roster(
        &db,
        general.id,
        &reviewer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;
    add_roster(
        &db,
        general.id,
        &AgentId::MAIN,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;

    let mut sse = LiveReader::open(&app, &session, general.id).await;
    app.assistant.answers(&[], Some("NO_REPLY"));

    let posted = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({
            "room": "#general",
            "text": "Design handoff ready for @reviewer and @main"
        }),
    )
    .await;
    assert_ne!(posted.is_error, Some(true), "{}", text(&posted));

    // Verify SSE emits normal message event with author attribution.
    let mut saw_message = false;
    for _ in 0..10 {
        let Some((event, payload)) = sse.next_event().await else {
            break;
        };
        if event == opensecond_api::live::MESSAGE_EVENT
            && payload["message"]["text"]
                .as_str()
                .is_some_and(|t| t.contains("Design handoff ready"))
        {
            assert_eq!(payload["message"]["authorAgentId"], "designer");
            saw_message = true;
            break;
        }
    }
    assert!(
        saw_message,
        "expected SSE message event for agent_send post"
    );

    // Verify DB attribution.
    let page = db.messages().latest_page(general.id, 10).await.unwrap();
    let stored = page
        .messages
        .iter()
        .find(|m| m.text.contains("Design handoff ready"))
        .unwrap();
    assert_eq!(stored.author, Author::Assistant);
    assert_eq!(stored.author_agent_id.as_ref(), Some(&designer));

    // Both @reviewer and @main woke inside #general.
    wait_for_turn_count(&app, |turns| {
        let woke_reviewer = turns
            .iter()
            .any(|t| t.room == general.id && t.lane.agent() == &reviewer);
        let woke_main = turns
            .iter()
            .any(|t| t.room == general.id && t.lane.agent() == &AgentId::MAIN);
        woke_reviewer && woke_main
    })
    .await;
    app.settle().await;

    // Optional thread parameter posts into a child thread under #general and rejects foreign threads.
    let general_thread = make_bounded_thread(&app, &db, general.id, "Mockup review").await;
    let other_thread = make_bounded_thread(&app, &db, other.id, "Other topic").await;

    let threaded = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({
            "room": "#general",
            "text": "Updated layout attached in thread.",
            "thread": format!("thread-{}", general_thread.get())
        }),
    )
    .await;
    assert_ne!(threaded.is_error, Some(true), "{}", text(&threaded));
    let thread_page = db.messages().latest_page(general_thread, 10).await.unwrap();
    assert!(
        thread_page
            .messages
            .iter()
            .any(|m| m.text == "Updated layout attached in thread."
                && m.author_agent_id.as_ref() == Some(&designer))
    );

    let mismatch = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({
            "room": "#general",
            "text": "Should be rejected",
            "thread": format!("thread-{}", other_thread.get())
        }),
    )
    .await;
    assert_eq!(mismatch.is_error, Some(true));
    assert!(
        text(&mismatch).contains("thread_room_mismatch"),
        "{}",
        text(&mismatch)
    );
}

#[tokio::test]
async fn dm_room_and_main_room_require_membership_and_wake_owner_agent() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (designer, designer_dm) = create_agent(
        &app,
        &session,
        "designer",
        "Product Designer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let (reviewer, reviewer_dm) = create_agent(
        &app,
        &session,
        "reviewer",
        "Reviewer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;

    // Without membership, posting into Main or reviewer's DM room is refused.
    let denied_main = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": "Main", "text": "Need review" }),
    )
    .await;
    assert_eq!(denied_main.is_error, Some(true));
    assert!(
        text(&denied_main).contains("not_room_member"),
        "{}",
        text(&denied_main)
    );
    let denied_dm = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": reviewer_dm.get().to_string(), "text": "Direct ping" }),
    )
    .await;
    assert_eq!(denied_dm.is_error, Some(true));
    assert!(
        text(&denied_dm).contains("not_room_member"),
        "{}",
        text(&denied_dm)
    );
    assert_eq!(
        db.messages()
            .latest_page(reviewer_dm, 10)
            .await
            .unwrap()
            .messages,
        []
    );

    // Grant membership on both rooms; now agent_send succeeds and wakes each room's owner agent.
    add_roster(
        &db,
        RoomId::MAIN,
        &AgentId::MAIN,
        ScopeRole::Member,
        AgentMode::Active,
        now,
    )
    .await;
    add_roster(
        &db,
        RoomId::MAIN,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;
    add_roster(
        &db,
        reviewer_dm,
        &reviewer,
        ScopeRole::Member,
        AgentMode::Active,
        now,
    )
    .await;
    add_roster(
        &db,
        reviewer_dm,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;

    app.assistant.answers(&[], Some("NO_REPLY"));
    let ok_main = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": "Main", "text": "@main escalation from designer" }),
    )
    .await;
    assert_ne!(ok_main.is_error, Some(true), "{}", text(&ok_main));
    let ok_dm = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": reviewer_dm.get().to_string(), "text": "@reviewer please check this" }),
    )
    .await;
    assert_ne!(ok_dm.is_error, Some(true), "{}", text(&ok_dm));

    wait_for_turn_count(&app, |turns| {
        let woke_main = turns
            .iter()
            .any(|t| t.room == RoomId::MAIN && t.lane.agent() == &AgentId::MAIN);
        let woke_reviewer = turns
            .iter()
            .any(|t| t.room == reviewer_dm && t.lane.agent() == &reviewer);
        woke_main && woke_reviewer
    })
    .await;
    app.settle().await;
}

#[tokio::test]
async fn runner_and_hut_task_sessions_expose_agent_send_with_member_scoping() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (designer, _) = create_agent(
        &app,
        &session,
        "designer",
        "Product Designer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let general = db.rooms().create("general", now).await.unwrap();
    let secret = db.rooms().create("private-ops", now).await.unwrap();
    add_roster(
        &db,
        general.id,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;
    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Runner task".to_owned(),
                owner: Some(Owner::Assistant),
                room: Some(general.id),
                thread: Some(NewTaskThread {
                    parent: general.id,
                    anchor: None,
                    name: None,
                }),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let task_room = db.rooms().of_task(task.id).await.unwrap().unwrap().id;
    add_roster(
        &db,
        task_room,
        &designer,
        ScopeRole::Member,
        AgentMode::Active,
        now,
    )
    .await;

    let runner_tok = issue_token(
        &app,
        &designer,
        task_room,
        EndpointKind::Runner,
        RuntimeKind::CodingRunner,
        ExecutionPolicy::Coding,
        false,
        Some(task.id),
    )
    .await;
    let hut_tok = issue_token(
        &app,
        &designer,
        task_room,
        EndpointKind::Hut,
        RuntimeKind::GuardedWorker,
        ExecutionPolicy::Guarded,
        false,
        Some(task.id),
    )
    .await;

    for (label, path, tok) in [
        ("runner", paths::MCP_RUNNER, &runner_tok),
        ("hut", paths::MCP_HUT, &hut_tok),
    ] {
        let names = list_mcp_tools(&app, path, tok, Some(task_room)).await;
        assert!(
            names.iter().any(|n| n == "agent_send"),
            "{label} tools/list missing agent_send: {names:?}"
        );

        let ok = call_mcp_with_token(
            &app,
            path,
            tok,
            Some(task_room),
            "agent_send",
            json!({ "room": "#general", "text": format!("Update from {label}") }),
        )
        .await;
        assert_ne!(ok.is_error, Some(true), "{label}: {}", text(&ok));

        let denied = call_mcp_with_token(
            &app,
            path,
            tok,
            Some(task_room),
            "agent_send",
            json!({ "room": secret.id.get().to_string(), "text": "Nope" }),
        )
        .await;
        assert_eq!(denied.is_error, Some(true), "{label}");
        assert!(
            text(&denied).contains("not_room_member"),
            "{label}: {}",
            text(&denied)
        );
    }
    let page = db.messages().latest_page(general.id, 10).await.unwrap();
    assert!(
        page.messages.iter().any(
            |m| m.text == "Update from runner" && m.author_agent_id.as_ref() == Some(&designer)
        )
    );
    assert!(
        page.messages
            .iter()
            .any(|m| m.text == "Update from hut" && m.author_agent_id.as_ref() == Some(&designer))
    );
}

#[tokio::test]
async fn rejects_cross_space_external_agents_and_external_bridges() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (designer, designer_dm) = create_agent(
        &app,
        &session,
        "designer",
        "Product Designer",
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
    let (ext_bot, ext_dm) = create_agent(
        &app,
        &session,
        "external-bot",
        "External Bot",
        "External Ltd",
        other_space.id,
    )
    .await;
    let general = db.rooms().create("general", now).await.unwrap();
    let client_chan = db
        .rooms()
        .create_owner_in_space("client-chan", None, other_space.id, now)
        .await
        .unwrap();

    // Non-member in another Space is refused.
    let other_non_member = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": client_chan.id.get().to_string(), "text": "hello" }),
    )
    .await;
    assert_eq!(other_non_member.is_error, Some(true));
    assert!(
        text(&other_non_member).contains("not_room_member"),
        "{}",
        text(&other_non_member)
    );

    // Even if listed on the other Space's roster, cross-Space posting is refused here.
    add_roster(
        &db,
        client_chan.id,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;
    let cross_space = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": client_chan.id.get().to_string(), "text": "hello" }),
    )
    .await;
    assert_eq!(cross_space.is_error, Some(true));
    assert!(
        text(&cross_space).contains("cross_space_forbidden"),
        "{}",
        text(&cross_space)
    );

    // External-principal agent remains sandboxed simply because it is not a member.
    for target in [general.id, client_chan.id] {
        let denied = call_room_agent_send(
            &app,
            &ext_bot,
            ext_dm,
            json!({ "room": target.get().to_string(), "text": "sandbox probe" }),
        )
        .await;
        assert_eq!(denied.is_error, Some(true));
        assert!(
            text(&denied).contains("external_principal_forbidden"),
            "{}",
            text(&denied)
        );
    }

    // External bridges (prefixes and configured agent channel addresses) are refused.
    db.agents()
        .replace_channels(
            &designer,
            &[Channel {
                kind: ChannelKind::Slack,
                workspace: Some("T0EXAMPLE".to_owned()),
                address: "C0BRIDGE".to_owned(),
                token_secret: Some(SecretName::parse("slack-bot").unwrap()),
            }],
        )
        .await
        .unwrap();
    for target in ["slack:C01234", "whatsapp:+15550001111", "C0BRIDGE"] {
        let refused = call_room_agent_send(
            &app,
            &designer,
            designer_dm,
            json!({ "room": target, "text": "outbound probe" }),
        )
        .await;
        assert_eq!(refused.is_error, Some(true), "{target}");
        assert!(
            text(&refused).contains("external_bridge_refused"),
            "{target}: {}",
            text(&refused)
        );
    }
}

#[tokio::test]
async fn guest_grants_and_guest_sessions_never_allow_cross_room_posting() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (designer, designer_dm) = create_agent(
        &app,
        &session,
        "designer",
        "Product Designer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let general = db.rooms().create("general", now).await.unwrap();
    let bounded_a = make_bounded_thread(&app, &db, general.id, "Guest thread A").await;
    let bounded_b = make_bounded_thread(&app, &db, general.id, "Guest thread B").await;
    add_roster(
        &db,
        bounded_a,
        &designer,
        ScopeRole::ThreadGuest,
        AgentMode::Mention,
        now,
    )
    .await;

    // From its own DM room, a ThreadGuest grant permits posting only on that exact bounded thread.
    let ok = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": bounded_a.get().to_string(), "text": "Guest reply on A" }),
    )
    .await;
    assert_ne!(ok.is_error, Some(true), "{}", text(&ok));
    for forbidden in [general.id, bounded_b] {
        let denied = call_room_agent_send(
            &app,
            &designer,
            designer_dm,
            json!({ "room": forbidden.get().to_string(), "text": "Should fail" }),
        )
        .await;
        assert_eq!(denied.is_error, Some(true));
        assert!(
            text(&denied).contains("not_room_member"),
            "{}",
            text(&denied)
        );
    }

    // Guest execution sessions strip `agent_send` and `room_send` across all three MCP endpoints.
    for (endpoint, path, runtime, policy) in [
        (
            EndpointKind::Room,
            paths::MCP_ROOM,
            RuntimeKind::ChatTurn,
            ExecutionPolicy::Interactive,
        ),
        (
            EndpointKind::Runner,
            paths::MCP_RUNNER,
            RuntimeKind::CodingRunner,
            ExecutionPolicy::Coding,
        ),
        (
            EndpointKind::Hut,
            paths::MCP_HUT,
            RuntimeKind::GuardedWorker,
            ExecutionPolicy::Guarded,
        ),
    ] {
        let tok = issue_token(
            &app, &designer, bounded_a, endpoint, runtime, policy, true, None,
        )
        .await;
        let names = list_mcp_tools(&app, path, &tok, None).await;
        assert!(
            !names.iter().any(|n| n == "agent_send" || n == "room_send"),
            "{path} guest exposed posting tool: {names:?}"
        );
        let tried = call_mcp_with_token(
            &app,
            path,
            &tok,
            None,
            "agent_send",
            json!({ "room": bounded_b.get().to_string(), "text": "Escape attempt" }),
        )
        .await;
        assert_eq!(tried.is_error, Some(true), "{path}: {}", text(&tried));
    }
}

#[tokio::test]
async fn configurable_rate_cap_ignores_denied_posts_and_resets_after_window() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        agent_max_posts_per_hour: 2,
        ..deps
    })
    .await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (designer, designer_dm) = create_agent(
        &app,
        &session,
        "designer",
        "Product Designer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let general = db.rooms().create("general", now).await.unwrap();
    let locked = db.rooms().create("locked", now).await.unwrap();
    add_roster(
        &db,
        general.id,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;

    // Denied attempt must not consume rate quota.
    let denied = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": locked.id.get().to_string(), "text": "Denied" }),
    )
    .await;
    assert_eq!(denied.is_error, Some(true));

    for i in 1..=2 {
        let ok = call_room_agent_send(
            &app,
            &designer,
            designer_dm,
            json!({ "room": "#general", "text": format!("Note {i}") }),
        )
        .await;
        assert_ne!(ok.is_error, Some(true), "post {i}: {}", text(&ok));
    }
    let third = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": "#general", "text": "Note 3" }),
    )
    .await;
    assert_eq!(third.is_error, Some(true));
    assert!(text(&third).contains("rate_limited"), "{}", text(&third));
    let count = db
        .messages()
        .latest_page(general.id, 10)
        .await
        .unwrap()
        .messages
        .len();
    assert_eq!(count, 2, "rate-limited post must not be persisted");

    app.advance_minutes(61);
    let after_window = call_room_agent_send(
        &app,
        &designer,
        designer_dm,
        json!({ "room": "#general", "text": "Note after reset" }),
    )
    .await;
    assert_ne!(after_window.is_error, Some(true), "{}", text(&after_window));
}

#[tokio::test]
async fn hop_cap_stops_same_room_and_cross_room_ping_pong() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (alpha, alpha_dm) =
        create_agent(&app, &session, "alpha", "Alpha", "owner", SpaceId::PERSONAL).await;
    let (beta, beta_dm) =
        create_agent(&app, &session, "beta", "Beta", "owner", SpaceId::PERSONAL).await;

    // 1. Same-room ping-pong in #general stops at MAX_AGENT_HOPS.
    let general = db.rooms().create("general", now).await.unwrap();
    for agent in [&alpha, &beta] {
        add_roster(
            &db,
            general.id,
            agent,
            ScopeRole::Member,
            AgentMode::Mention,
            now,
        )
        .await;
    }
    app.assistant.answers(&[], Some("NO_REPLY"));

    let p1 = call_room_agent_send(
        &app,
        &alpha,
        alpha_dm,
        json!({ "room": "#general", "text": "@beta ping 1" }),
    )
    .await;
    assert_ne!(p1.is_error, Some(true), "{}", text(&p1));
    wait_for_turn_count(&app, |turns| {
        turns
            .iter()
            .filter(|t| t.room == general.id && t.lane.agent() == &beta)
            .count()
            == 1
    })
    .await;
    app.settle().await;

    let p2 = call_room_agent_send(
        &app,
        &beta,
        beta_dm,
        json!({ "room": "#general", "text": "@alpha ping 2" }),
    )
    .await;
    assert_ne!(p2.is_error, Some(true), "{}", text(&p2));
    wait_for_turn_count(&app, |turns| {
        turns
            .iter()
            .filter(|t| t.room == general.id && t.lane.agent() == &alpha)
            .count()
            == 1
    })
    .await;
    app.settle().await;

    let p3 = call_room_agent_send(
        &app,
        &alpha,
        alpha_dm,
        json!({ "room": "#general", "text": "@beta ping 3" }),
    )
    .await;
    assert_ne!(p3.is_error, Some(true), "{}", text(&p3));
    app.settle().await;

    let mut page = db.messages().latest_page(general.id, 20).await.unwrap();
    for _ in 0..80 {
        if page
            .messages
            .iter()
            .any(|m| m.text == opensecond_agent_turn::AGENTS_PAUSED_LINE)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        page = db.messages().latest_page(general.id, 20).await.unwrap();
    }
    assert!(
        page.messages
            .iter()
            .any(|m| m.text == opensecond_agent_turn::AGENTS_PAUSED_LINE),
        "expected AGENTS_PAUSED_LINE in #general: {page:?}"
    );
    let beta_wakes = app
        .assistant
        .turns()
        .iter()
        .filter(|t| t.room == general.id && t.lane.agent() == &beta)
        .count();
    assert_eq!(beta_wakes, 1, "beta must not wake at hop == MAX_AGENT_HOPS");

    // 2. Cross-room ping-pong across room-a and room-b also stops at MAX_AGENT_HOPS.
    let room_a = db.rooms().create("room-a", now).await.unwrap();
    let room_b = db.rooms().create("room-b", now).await.unwrap();
    for room in [room_a.id, room_b.id] {
        for agent in [&alpha, &beta] {
            add_roster(&db, room, agent, ScopeRole::Member, AgentMode::Mention, now).await;
        }
    }
    let c1 = call_room_agent_send(
        &app,
        &alpha,
        alpha_dm,
        json!({ "room": room_a.id.get().to_string(), "text": "@beta cross 1" }),
    )
    .await;
    assert_ne!(c1.is_error, Some(true));
    wait_for_turn_count(&app, |turns| {
        turns
            .iter()
            .filter(|t| t.room == room_a.id && t.lane.agent() == &beta)
            .count()
            == 1
    })
    .await;
    app.settle().await;

    let c2 = call_room_agent_send(
        &app,
        &beta,
        room_a.id,
        json!({ "room": room_b.id.get().to_string(), "text": "@alpha cross 2" }),
    )
    .await;
    assert_ne!(c2.is_error, Some(true));
    wait_for_turn_count(&app, |turns| {
        turns
            .iter()
            .filter(|t| t.room == room_b.id && t.lane.agent() == &alpha)
            .count()
            == 1
    })
    .await;
    app.settle().await;

    let c3 = call_room_agent_send(
        &app,
        &alpha,
        room_b.id,
        json!({ "room": room_a.id.get().to_string(), "text": "@beta cross 3" }),
    )
    .await;
    assert_ne!(c3.is_error, Some(true));
    app.settle().await;

    let cross_beta_wakes = app
        .assistant
        .turns()
        .iter()
        .filter(|t| t.room == room_a.id && t.lane.agent() == &beta)
        .count();
    assert_eq!(
        cross_beta_wakes, 1,
        "cross-room hop cap must prevent waking beta at hop == MAX_AGENT_HOPS"
    );
}

#[tokio::test]
async fn specialist_room_send_shares_member_scoped_policy() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let (designer, designer_dm) = create_agent(
        &app,
        &session,
        "designer",
        "Product Designer",
        "owner",
        SpaceId::PERSONAL,
    )
    .await;
    let general = db.rooms().create("general", now).await.unwrap();
    let other = db.rooms().create("other", now).await.unwrap();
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
    let client_chan = db
        .rooms()
        .create_owner_in_space("client-chan", None, other_space.id, now)
        .await
        .unwrap();
    add_roster(
        &db,
        general.id,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;
    add_roster(
        &db,
        client_chan.id,
        &designer,
        ScopeRole::Member,
        AgentMode::Mention,
        now,
    )
    .await;

    let tok = issue_token(
        &app,
        &designer,
        designer_dm,
        EndpointKind::Room,
        RuntimeKind::ChatTurn,
        ExecutionPolicy::Interactive,
        false,
        None,
    )
    .await;
    let ok = call_mcp_with_token(
        &app,
        paths::MCP_ROOM,
        &tok,
        None,
        "room_send",
        json!({ "room": "#general", "text": "Shared policy post" }),
    )
    .await;
    assert_ne!(ok.is_error, Some(true), "{}", text(&ok));

    let page = db.messages().latest_page(general.id, 10).await.unwrap();
    assert!(
        page.messages.iter().any(
            |m| m.text == "Shared policy post" && m.author_agent_id.as_ref() == Some(&designer)
        )
    );

    let non_member = call_mcp_with_token(
        &app,
        paths::MCP_ROOM,
        &tok,
        None,
        "room_send",
        json!({ "room": other.id.get().to_string(), "text": "Denied" }),
    )
    .await;
    assert_eq!(non_member.is_error, Some(true));
    assert!(text(&non_member).contains("not_room_member"));

    let bridge = call_mcp_with_token(
        &app,
        paths::MCP_ROOM,
        &tok,
        None,
        "room_send",
        json!({ "room": "slack:C01234", "text": "Denied bridge" }),
    )
    .await;
    assert_eq!(bridge.is_error, Some(true));
    assert!(text(&bridge).contains("external_bridge_refused"));

    let cross = call_mcp_with_token(
        &app,
        paths::MCP_ROOM,
        &tok,
        None,
        "room_send",
        json!({ "room": client_chan.id.get().to_string(), "text": "Denied cross" }),
    )
    .await;
    assert_eq!(cross.is_error, Some(true));
    assert!(text(&cross).contains("cross_space_forbidden"));
}
