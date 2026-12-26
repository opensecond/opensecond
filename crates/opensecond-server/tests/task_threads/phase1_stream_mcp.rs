//! Phase 1 Tasks-to-Threads integration tests: live runner-to-Thread streaming, prompt
//! attribution, inline question/ask decision cards, checkpoint mirroring, Channel anchoring, and
//! the 7 `thread_*` MCP primitives alongside `plan_*` and legacy `task_*` aliases.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests assert loudly when setup or responses diverge"
)]

use opensecond_api::chat::MessageBlock;
use opensecond_api::live::RoomStreamEvent;
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_api::trace::MessageTrace;
use opensecond_api::wire::mcp::{SESSION_HEADER, THREAD_HEADER};
use opensecond_core::RoomId;
use opensecond_core::message::Author;
use opensecond_core::task::TaskId;
use opensecond_server::services::runner_api::by;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};
use crate::support::{create_room, seed_direct_session, setup_box, thread_app};

const RUNNER_EVENTS: &str = "/api/runner/events";

async fn room_rpc(
    app: &TestApp,
    room: RoomId,
    session: Option<&str>,
    thread: Option<&str>,
    name: &str,
    arguments: Value,
) -> CallToolResult {
    let token = app.issue_room_token(room).await;
    let mut call = Call::post(paths::MCP_ROOM)
        .header("authorization", &format!("Bearer {}", token.as_str()))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        }));
    if let Some(session) = session {
        call = call.header(SESSION_HEADER, session);
    }
    if let Some(thread) = thread {
        call = call.header(THREAD_HEADER, thread);
    }
    let answer = app.call(call).await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    serde_json::from_value(answer.read_as::<RpcResponse>().result.unwrap()).unwrap()
}

fn runner_event(machine: &str, id: &str, kind: &str, extra: Value) -> Value {
    let mut base = json!({
        "machine": machine,
        "kind": kind,
        "at": "2026-12-22T12:00:00Z",
        "session": {
            "id": id,
            "title": "Stream audit",
            "project": "opensecond",
            "status": "running",
            "cwd": "/work/opensecond",
            "meta": { "direct": true }
        }
    });
    if let (Value::Object(map), Value::Object(extra_map)) = (&mut base, extra) {
        for (k, v) in extra_map {
            map.insert(k, v);
        }
    }
    base
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end test covering live SSE relay, prompt attribution, question card, and finish trace"
)]
async fn runner_streams_live_steps_questions_and_attributes_assistant_prompts() {
    let app = thread_app(None, false).await;
    setup_box(&app, true).await;
    let owner = app.sign_in().await;
    let channel = create_room(&app, "Eng").await;
    seed_direct_session(&app, "box", "r-a101", "Stream audit", "/work/opensecond").await;

    let sess_id = opensecond_api::ids::SessionId::from("r-a101");
    let tracked: opensecond_api::task_thread::TrackSessionReply = app
        .call(
            Call::post(&paths::session(&sess_id, paths::SessionRoute::Track))
                .token(&owner)
                .json(&json!({ "room": channel.id.get() })),
        )
        .await
        .read_as();
    let thread_room = RoomId::new(tracked.room.get());
    let (_, mut rx) = app.state.live().subscribe_v2(thread_room);

    // Script live SSE stream delivered when `turn_started` triggers the live relay.
    let f1 = format!(
        "data: {}\n\n",
        json!({ "type": "step", "step": { "turn": "r-a101:1", "kind": "tool", "id": "t1", "name": "Bash", "input": { "command": "cargo check" } } })
    );
    let f2 = format!(
        "data: {}\n\n",
        json!({ "type": "step", "step": { "turn": "r-a101:1", "kind": "result", "id": "t1", "error": false, "text": "ok" } })
    );
    let f3 = format!(
        "data: {}\n\n",
        json!({ "type": "delta", "turn": "r-a101:1", "start": true, "text": "Checking now." })
    );
    app.runners.live(&[&f1, &f2, &f3]);

    // Assistant kickoff prompt must be attributed to Author::Assistant (NOT Author::User).
    let start = runner_event(
        "box",
        "r-a101",
        "turn_started",
        json!({ "turn": {
            "id": "r-a101:1",
            "by": by::ASSISTANT,
            "prompt": "Audit the stream path.\n\nThis work is in thread thread-99. Keep its plan."
        } }),
    );
    assert_eq!(
        app.call(
            Call::post(RUNNER_EVENTS)
                .header("authorization", "Bearer tok-box")
                .json(&start),
        )
        .await
        .status,
        200
    );

    // Wait briefly for the spawned relay task to drain scripted SSE frames into LiveHub.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut saw_step = false;
    let mut saw_delta = false;
    while tokio::time::Instant::now() < deadline && !(saw_step && saw_delta) {
        if let Ok(Ok(streamed)) =
            tokio::time::timeout(std::time::Duration::from_millis(100), rx.recv()).await
        {
            match streamed.event {
                RoomStreamEvent::Step(ev) if ev.steps.iter().any(|s| s.id == "t1") => {
                    saw_step = true;
                }
                RoomStreamEvent::Delta(ev) if ev.text.contains("Checking") => saw_delta = true,
                _ => {}
            }
        }
    }
    assert!(saw_step, "runner live tool step relayed into LiveHub");
    assert!(saw_delta, "runner live text delta relayed into LiveHub");

    // Runner question event must be mirrored as an inline DecisionCardBlock (never dropped).
    let question = runner_event(
        "box",
        "r-a101",
        "question",
        json!({
            "id": "q-live-1",
            "turn": { "id": "r-a101:1" },
            "questions": [{
                "header": "Pick strategy",
                "question": "Use option A or B?",
                "options": [{ "label": "Option A" }, { "label": "Option B" }]
            }]
        }),
    );
    assert_eq!(
        app.call(
            Call::post(RUNNER_EVENTS)
                .header("authorization", "Bearer tok-box")
                .json(&question),
        )
        .await
        .status,
        200
    );

    // Person prompt must stay Author::User.
    let person_prompt = runner_event(
        "box",
        "r-a101",
        "turn_queued",
        json!({ "turn": { "id": "r-a101:2", "by": by::PERSON, "prompt": "Go with Option A." } }),
    );
    assert_eq!(
        app.call(
            Call::post(RUNNER_EVENTS)
                .header("authorization", "Bearer tok-box")
                .json(&person_prompt),
        )
        .await
        .status,
        200
    );

    let finished = runner_event(
        "box",
        "r-a101",
        "turn_finished",
        json!({ "turn": { "id": "r-a101:1", "outcome": "completed", "last": "Done auditing." } }),
    );
    assert_eq!(
        app.call(
            Call::post(RUNNER_EVENTS)
                .header("authorization", "Bearer tok-box")
                .json(&finished),
        )
        .await
        .status,
        200
    );

    let stored = app
        .state
        .messages()
        .page(
            thread_room,
            opensecond_core::message::HistoryQuery::default(),
        )
        .await
        .unwrap();
    let kickoff = stored
        .iter()
        .find(|m| m.text.contains("Audit the stream path."))
        .expect("assistant kickoff mirrored");
    assert_eq!(kickoff.author, Author::Assistant);
    assert!(!kickoff.text.contains("This work is in thread"));

    let owner_msg = stored
        .iter()
        .find(|m| m.text == "Go with Option A.")
        .expect("owner prompt mirrored");
    assert_eq!(owner_msg.author, Author::User);

    let state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", thread_room.get()))
                .token(&owner),
        )
        .await
        .read_as();
    let q_msg = state
        .chat
        .iter()
        .find(|m| m.text.contains("Use option A or B?"))
        .expect("runner question mirrored inline");
    assert!(
        !q_msg.text.contains("- Option A") && !q_msg.text.contains("- Option B"),
        "runner question text must not copy options into markdown: {}",
        q_msg.text
    );
    assert!(
        q_msg.blocks.iter().any(|b| matches!(
            b,
            MessageBlock::Decision(card)
                if card.session_id.as_deref() == Some("r-a101")
                    && card.ask_id == Some(q_msg.id)
                    && card.options == vec!["Option A", "Option B"]
        )),
        "{:?}",
        q_msg.blocks
    );

    let answer = state
        .chat
        .iter()
        .find(|m| m.text.contains("Done auditing."))
        .expect("turn_finished answer mirrored");
    let trace: MessageTrace = app
        .call(Call::get(&paths::message_trace(answer.id)).token(&owner))
        .await
        .read_as();
    assert!(trace.summary.steps >= 1, "relayed trace attached on finish");
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies thread_* lifecycle, mirroring, Channel anchoring, and legacy compat end-to-end"
)]
async fn thread_mcp_contract_mirrors_checkpoints_asks_and_anchors_to_channel() {
    let app = thread_app(None, false).await;
    setup_box(&app, true).await;
    let owner = app.sign_in().await;
    let channel = create_room(&app, "Product").await;

    // Legacy task_create inside a Channel must anchor to ctx.room, NOT RoomId::MAIN.
    let legacy_made = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "task_create",
        json!({ "title": "Legacy channel task", "body": "Do work.", "owner": "assistant" }),
    )
    .await;
    assert_ne!(legacy_made.is_error, Some(true), "{legacy_made:?}");
    let legacy_id = TaskId::new(
        text(&legacy_made)
            .split_whitespace()
            .next()
            .unwrap()
            .strip_prefix("T-")
            .unwrap()
            .parse()
            .unwrap(),
    );
    let legacy_room = app
        .state
        .rooms()
        .store()
        .of_task(legacy_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(legacy_room.parent, Some(channel.id));

    // Legacy task_note checkpoint mirrors to thread room; trace does not.
    let _ = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "task_note",
        json!({ "id": legacy_id.get(), "text": "Internal trace line", "kind": "trace" }),
    )
    .await;
    let _ = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "task_note",
        json!({ "id": legacy_id.get(), "text": "Checkpoint visible in thread", "kind": "checkpoint" }),
    )
    .await;
    let legacy_msgs = app
        .state
        .messages()
        .page(
            legacy_room.id,
            opensecond_core::message::HistoryQuery::default(),
        )
        .await
        .unwrap();
    assert!(
        legacy_msgs
            .iter()
            .any(|m| m.text == "Checkpoint visible in thread")
    );
    assert!(!legacy_msgs.iter().any(|m| m.text == "Internal trace line"));

    // thread_open inside a Channel anchors there and launches a runner session when cwd is set.
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "r-b202", "turn": "r-b202:1", "cwd": "/work/app" }),
    );
    let opened = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_open",
        json!({
            "title": "Build thread view",
            "brief": "Wire the streaming relay.",
            "cwd": "/work/app"
        }),
    )
    .await;
    assert_ne!(opened.is_error, Some(true), "{opened:?}");
    let opened_json: Value = serde_json::from_str(text(&opened)).unwrap();
    let thread_id = opened_json["thread_id"].as_i64().unwrap();
    let handle = opened_json["handle"].as_str().unwrap().to_owned();
    let task_id = TaskId::new(opened_json["task_id"].as_i64().unwrap());
    assert_eq!(opened_json["parent_room"], channel.id.get());
    assert_eq!(opened_json["session_id"], "r-b202");
    assert_eq!(handle, format!("thread-{thread_id}"));

    // Sub-thread via parent_thread_id.
    let child = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_open",
        json!({
            "title": "Write relay tests",
            "parent_thread_id": handle,
        }),
    )
    .await;
    assert_ne!(child.is_error, Some(true), "{child:?}");
    let child_json: Value = serde_json::from_str(text(&child)).unwrap();
    let child_handle = child_json["handle"].as_str().unwrap().to_owned();

    // thread_ask mirrors inline DecisionCardBlock AND sets Needs You decision state.
    let asked = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_ask",
        json!({
            "thread": handle,
            "action": "Ship Phase 1",
            "question": "Ready to open PR?",
            "options": ["Yes, open PR", "Hold"],
            "recommend": 0
        }),
    )
    .await;
    assert_ne!(asked.is_error, Some(true), "{asked:?}");
    let detail = app.state.tasks().detail(task_id).await.unwrap().unwrap();
    assert!(detail.task.decision.is_some());
    let thread_state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={thread_id}"))
                .token(&owner),
        )
        .await
        .read_as();
    assert!(thread_state.chat.iter().any(|m| {
        m.blocks.iter().any(|b| {
            matches!(
                b,
                MessageBlock::Decision(card) if card.question == "Ready to open PR?"
            )
        })
    }));

    // plan_set / plan_read scoped by x-opensecond-thread header.
    let plan_set = room_rpc(
        &app,
        channel.id,
        None,
        Some(&handle),
        "plan_set",
        json!({ "steps": [{ "title": "Relay live SSE", "state": "doing" }] }),
    )
    .await;
    assert_ne!(plan_set.is_error, Some(true), "{plan_set:?}");
    let plan_read = room_rpc(
        &app,
        channel.id,
        None,
        Some(&handle),
        "plan_read",
        json!({}),
    )
    .await;
    assert!(text(&plan_read).contains("Relay live SSE"));

    // Legacy x-emberhut-thread alias still scopes plan_read.
    let token = app.issue_room_token(channel.id).await;
    let legacy_hdr_res = app
        .call(
            Call::post(paths::MCP_ROOM)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .header("x-emberhut-thread", &handle)
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": { "name": "plan_read", "arguments": {} }
                })),
        )
        .await;
    let legacy_hdr_out: CallToolResult =
        serde_json::from_value(legacy_hdr_res.read_as::<RpcResponse>().result.unwrap()).unwrap();
    assert!(text(&legacy_hdr_out).contains("Relay live SSE"));

    // thread_list (outline + full + capacity).
    let list_text = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_list",
        json!({ "channel_id": channel.id.get() }),
    )
    .await;
    assert!(text(&list_text).contains(&handle), "{}", text(&list_text));
    assert!(text(&list_text).contains(&child_handle));

    let list_full = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_list",
        json!({ "channel_id": channel.id.get(), "full": true, "include_capacity": true }),
    )
    .await;
    let full_val: Value = serde_json::from_str(text(&list_full)).unwrap();
    assert!(full_val["threads"].is_array());
    assert!(full_val["machines"].is_array());

    // thread_reply steers active runner when called outside the thread.
    app.runners.answer(
        "box",
        "/sessions/r-b202/send",
        json!({ "turnId": "r-b202:2" }),
    );
    let steered = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_reply",
        json!({ "thread": handle, "text": "Focus on tests next." }),
    )
    .await;
    assert!(
        text(&steered).contains("runner session r-b202"),
        "{}",
        text(&steered)
    );

    // thread_read returns transcript, decision, plan, sessions, and subThreads.
    let read = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_read",
        json!({ "thread": handle }),
    )
    .await;
    let read_val: Value = serde_json::from_str(text(&read)).unwrap();
    assert_eq!(read_val["thread_id"], thread_id);
    assert_eq!(read_val["subThreads"].as_array().unwrap().len(), 1);
    assert!(read_val["plan"].is_object());
    assert!(read_val["messages"].is_array());

    // thread_update with detached_unit, stop, then done + summary rollup.
    let upd_unit = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_update",
        json!({ "thread": handle, "detached_unit": "build-job.service" }),
    )
    .await;
    assert_ne!(upd_unit.is_error, Some(true), "{upd_unit:?}");
    let done = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_update",
        json!({
            "thread": handle,
            "stop": true,
            "status": "done",
            "detached_unit": "",
            "summary": "All Phase 1 relays live."
        }),
    )
    .await;
    assert_ne!(done.is_error, Some(true), "{done:?}");
    let done_val: Value = serde_json::from_str(text(&done)).unwrap();
    assert_eq!(done_val["status"], "in_review", "{done_val}");
    assert_eq!(
        done_val["openChildIds"].as_array().map(Vec::len),
        Some(1),
        "{done_val}"
    );

    // thread_propose queues a proposal card on the room turn.
    let proposed = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_propose",
        json!({
            "title": "Follow-up cleanup",
            "summary": "Remove unused legacy helpers after clients upgrade."
        }),
    )
    .await;
    assert_ne!(proposed.is_error, Some(true), "{proposed:?}");
    assert!(text(&proposed).contains("Proposed thread"));

    // Verify LiveHub idle after stop + done.
    assert!(app.state.live().now(RoomId::new(thread_id)).is_none());
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies re-check in-place update, live ask hydration, and no-copy option rules end-to-end"
)]
async fn thread_ask_recheck_updates_in_place_and_answering_hydrates_decision_card() {
    use opensecond_api::chat::{ChatPage, DecisionCardState};

    let app = thread_app(None, false).await;
    let owner = app.sign_in().await;
    let channel = create_room(&app, "Docs").await;

    let opened = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_open",
        json!({
            "title": "Search vendor decision",
            "brief": "Compare two search vendors."
        }),
    )
    .await;
    assert_ne!(opened.is_error, Some(true), "{opened:?}");
    let open_json: Value = serde_json::from_str(text(&opened)).unwrap();
    let handle = open_json["handle"].as_str().unwrap().to_owned();
    let thread_id = open_json["thread_id"].as_i64().unwrap();
    let task_id = TaskId::new(open_json["task_id"].as_i64().unwrap());

    let asked = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_ask",
        json!({
            "thread": handle,
            "action": "Pick search vendor",
            "question": "Benchmarked both on 120k docs — here is the tradeoff:",
            "context": "Before next week beta",
            "kind": "choose",
            "options": [
                {
                    "label": "Pick A",
                    "title": "Option A · Managed Search",
                    "summary": "$180/mo · zero ops · 34ms p95",
                    "pick": true,
                    "why": "Ready today"
                },
                {
                    "label": "Pick B",
                    "title": "Option B · Self-hosted index",
                    "summary": "$45/mo · ~1 day setup"
                }
            ]
        }),
    )
    .await;
    assert_ne!(asked.is_error, Some(true), "{asked:?}");

    let before_state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={thread_id}"))
                .token(&owner),
        )
        .await
        .read_as();
    let before_count = before_state.chat.len();
    let ask_msg = before_state
        .chat
        .iter()
        .find(|m| {
            m.blocks
                .iter()
                .any(|b| matches!(b, MessageBlock::Decision(_)))
        })
        .expect("ask message carries decision block");
    assert!(
        !ask_msg.text.contains("Option A · Managed Search") && !ask_msg.text.contains("- Pick A"),
        "options must not be serialized into plain message text: {}",
        ask_msg.text
    );
    let first_card = ask_msg
        .blocks
        .iter()
        .find_map(|b| match b {
            MessageBlock::Decision(card) => Some(card.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(first_card.ask_id, Some(ask_msg.id));
    assert_eq!(first_card.state, Some(DecisionCardState::Open));
    assert_eq!(first_card.choices.as_ref().map(Vec::len), Some(2));
    assert_eq!(first_card.context.as_deref(), Some("Before next week beta"));
    let first_asked = first_card.asked.clone().expect("asked timestamp set");
    let first_checked = first_card.checked.clone().expect("checked timestamp set");

    // Re-checking with same=true must update checked timestamp in place without adding a message.
    app.advance_minutes(5);
    let rechecked = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_ask",
        json!({
            "thread": handle,
            "action": "Pick search vendor",
            "question": "Benchmarked both on 120k docs — here is the tradeoff:",
            "options": ["Pick A", "Pick B"],
            "same": true
        }),
    )
    .await;
    assert_ne!(rechecked.is_error, Some(true), "{rechecked:?}");

    let after_recheck: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={thread_id}"))
                .token(&owner),
        )
        .await
        .read_as();
    assert_eq!(
        after_recheck.chat.len(),
        before_count,
        "re-check must not insert a Re-checked bubble"
    );
    assert!(
        after_recheck
            .chat
            .iter()
            .all(|m| !m.text.starts_with("Re-checked")),
        "no Re-checked text should be stored: {:?}",
        after_recheck.chat
    );
    let rechecked_card = after_recheck
        .chat
        .iter()
        .find(|m| m.id == ask_msg.id)
        .unwrap()
        .blocks
        .iter()
        .find_map(|b| match b {
            MessageBlock::Decision(card) => Some(card.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(rechecked_card.ask_id, Some(ask_msg.id));
    assert_eq!(rechecked_card.asked.as_ref(), Some(&first_asked));
    assert_ne!(rechecked_card.checked.as_ref(), Some(&first_checked));
    assert_eq!(rechecked_card.choices.as_ref().map(Vec::len), Some(2));
    assert_eq!(rechecked_card.state, Some(DecisionCardState::Open));

    // Modifying question/brief with same=true must allocate a new ask_id and resolve the old card.
    app.advance_minutes(5);
    let replaced = room_rpc(
        &app,
        channel.id,
        None,
        None,
        "thread_ask",
        json!({
            "thread": handle,
            "action": "Pick search vendor",
            "question": "Updated scope: pick search vendor for 500k docs?",
            "options": ["Pick A", "Pick B"],
            "same": true
        }),
    )
    .await;
    assert_ne!(replaced.is_error, Some(true), "{replaced:?}");
    let after_replace: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={thread_id}"))
                .token(&owner),
        )
        .await
        .read_as();
    let old_card = after_replace
        .chat
        .iter()
        .find(|m| m.id == ask_msg.id)
        .unwrap()
        .blocks
        .iter()
        .find_map(|b| match b {
            MessageBlock::Decision(card) => Some(card.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(old_card.state, Some(DecisionCardState::Resolved));
    let new_ask_msg = after_replace
        .chat
        .iter()
        .find(|m| {
            m.id != ask_msg.id
                && m.blocks
                    .iter()
                    .any(|b| matches!(b, MessageBlock::Decision(_)))
        })
        .expect("modified ask with same=true allocates a new decision message");
    let new_card = new_ask_msg
        .blocks
        .iter()
        .find_map(|b| match b {
            MessageBlock::Decision(card) => Some(card.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(new_card.ask_id, Some(new_ask_msg.id));
    assert_ne!(new_card.ask_id, Some(ask_msg.id));
    assert_eq!(new_card.state, Some(DecisionCardState::Open));
    let ask_msg = new_ask_msg;

    // Answering via PATCH /api/threads/{id}/work clears the open ask and hydrates state=answered.
    app.advance_minutes(5);
    let answered = app
        .call(
            Call::patch(&format!("/api/threads/{thread_id}/work"))
                .token(&owner)
                .json(&json!({ "decideChoice": "Pick A" })),
        )
        .await;
    assert_eq!(answered.status, 200, "{}", answered.text);
    let detail_json: Value = serde_json::from_str(&answered.text).unwrap();
    assert!(
        detail_json["work"]["decision"].is_null(),
        "open decision must be cleared on answer: {detail_json}"
    );
    let thread_card = detail_json["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"].as_i64() == Some(ask_msg.id.get()))
        .unwrap()["blocks"][0]["payload"]
        .clone();
    assert_eq!(thread_card["state"], "answered");
    assert_eq!(thread_card["answeredChoice"], "Pick A");
    assert!(thread_card["answeredAt"].is_string());

    let after_state: State = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={thread_id}"))
                .token(&owner),
        )
        .await
        .read_as();
    let state_card = after_state
        .chat
        .iter()
        .find(|m| m.id == ask_msg.id)
        .unwrap()
        .blocks
        .iter()
        .find_map(|b| match b {
            MessageBlock::Decision(card) => Some(card.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(state_card.state, Some(DecisionCardState::Answered));
    assert_eq!(state_card.answered_choice.as_deref(), Some("Pick A"));
    assert!(state_card.answered_at.is_some());

    let history_page: ChatPage = app
        .call(
            Call::get("/api/history")
                .query(&format!("room={thread_id}"))
                .token(&owner),
        )
        .await
        .read_as();
    let history_card = history_page
        .chat
        .iter()
        .find(|m| m.id == ask_msg.id)
        .unwrap()
        .blocks
        .iter()
        .find_map(|b| match b {
            MessageBlock::Decision(card) => Some(card.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(history_card.state, Some(DecisionCardState::Answered));
    assert_eq!(history_card.answered_choice.as_deref(), Some("Pick A"));
    assert_eq!(
        app.state
            .tasks()
            .detail(task_id)
            .await
            .unwrap()
            .unwrap()
            .task
            .decision,
        None
    );
}
