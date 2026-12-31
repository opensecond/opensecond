//! `GET /api/live`: the room as it is, then each change, as server-sent events of `LiveEvent`.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a test helper reads the stream: a failure there fails the test"
)]

use std::time::Duration;

use axum::body::Body;
use http_body_util::BodyExt as _;
use opensecond_api::error::ErrorBody;
use opensecond_api::live::LiveEvent;
use opensecond_core::RoomId;

use crate::common::{Call, TestApp};

/// Reads a live stream's events as they come.
struct Events {
    body: Body,
    buffer: String,
}

impl Events {
    /// The next unnamed event's data, read as a `LiveEvent` (every unnamed event the server sends
    /// must be one; named side-channel events such as `approvals`, `room_context`, `task_live`,
    /// and `plugin_event` are skipped, matching `Client::follow_live`).
    async fn next(&mut self) -> LiveEvent {
        loop {
            let (name, json) = self.next_named().await;
            if let Some(event_name) = name {
                if event_name == opensecond_api::plugins::PLUGIN_EVENT {
                    let _: opensecond_api::plugins::PluginLiveEvent = serde_json::from_str(&json)
                        .unwrap_or_else(|error| panic!("not a PluginLiveEvent ({error}): {json}"));
                }
                continue;
            }
            return serde_json::from_str(&json)
                .unwrap_or_else(|error| panic!("not a LiveEvent ({error}): {json}"));
        }
    }
}

async fn open(app: &TestApp, call: Call) -> Events {
    let response = app.send(call.request()).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert_eq!(response.headers()["cache-control"], "no-cache");
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    Events {
        body: response.into_body(),
        buffer: String::new(),
    }
}

#[tokio::test]
pub(crate) async fn the_stream_starts_with_the_room_now_then_follows_a_turn_to_its_end() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let mut events = open(&app, Call::get("/api/live").token(&session)).await;
    assert_eq!(events.next().await, LiveEvent::Idle, "nothing runs yet");

    app.assistant
        .answers(&["Looking at the example", "Writing"], Some("Done."));
    app.assistant.hold();
    app.state
        .talk()
        .talk(
            RoomId::MAIN,
            "Can you look at the example?".to_owned(),
            None,
        )
        .await
        .unwrap();
    // Reading, or already its first step: a watcher sees the latest value.
    assert!(matches!(events.next().await, LiveEvent::Working(_)));
    let mut seen = Vec::new();
    app.assistant.release();
    loop {
        let event = events.next().await;
        if event == LiveEvent::Idle {
            break;
        }
        seen.push(event.doing().unwrap_or_default().to_owned());
    }
    assert!(
        seen.iter().all(|step| [
            "Reading your new messages",
            "Looking at the example",
            "Writing"
        ]
        .contains(&step.as_str())),
        "{seen:?}"
    );
    let reply = app
        .state
        .state()
        .state(RoomId::MAIN)
        .await
        .unwrap()
        .chat
        .pop()
        .unwrap();
    assert_eq!(reply.text, "Done.");
    assert!(!reply.mine);
}

#[tokio::test]
async fn a_stream_opened_during_a_turn_starts_with_what_is_being_done() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant.answers(&["Thinking"], None);
    app.assistant.hold();
    app.state
        .talk()
        .talk(RoomId::MAIN, "hello".to_owned(), None)
        .await
        .unwrap();
    let mut events = open(&app, Call::get("/api/live").token(&session)).await;
    assert!(matches!(events.next().await, LiveEvent::Working(_)));
    app.assistant.release();
    while events.next().await != LiveEvent::Idle {}
}

#[tokio::test]
async fn the_stream_ends_when_the_server_stops() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let mut events = open(&app, Call::get("/api/live").token(&session)).await;
    assert_eq!(events.next().await, LiveEvent::Idle);
    app.state.stopping().cancel();
    let end = tokio::time::timeout(Duration::from_secs(5), events.body.frame())
        .await
        .expect("the stream ends at once");
    assert!(end.is_none(), "no more frames");
}

#[tokio::test]
pub(crate) async fn without_a_session_the_stream_is_refused() {
    let app = TestApp::new().await;
    let refused = app.call(Call::get("/api/live")).await;
    assert_eq!(refused.status, 401);
    assert_eq!(
        refused.read_as::<ErrorBody>(),
        ErrorBody::sign_in_required()
    );
}

#[tokio::test]
async fn the_document_lists_the_stream_as_live_events() {
    let document = crate::common::document();
    let ok = &document["paths"]["/api/live"]["get"]["responses"]["200"];
    let description = ok["description"].as_str().unwrap();
    assert!(description.contains("LiveEvent"), "{description}");
    assert!(ok["content"]["text/event-stream"].is_object());
}

/// The next raw block of the stream (an event or a comment), waiting as long as it takes: under
/// a paused clock, that is until the next timer.
async fn next_block(body: &mut Body, buffer: &mut String) -> String {
    loop {
        if let Some(end) = buffer.find("\n\n") {
            return buffer.drain(..end + 2).collect();
        }
        let frame = body.frame().await.unwrap().unwrap();
        if let Ok(chunk) = frame.into_data() {
            buffer.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    }
}

/// A report-mode app, so the stream needs no session (and the request no database), with the
/// clock paused from here on.
async fn paused_app() -> TestApp {
    let app = TestApp::with_mode(opensecond_server::config::AuthMode::Report).await;
    tokio::time::pause();
    app
}

#[tokio::test]
async fn a_quiet_stream_gets_a_ping_every_15_seconds() {
    let app = paused_app().await;
    let response = app.send(Call::get("/api/live").request()).await;
    let mut body = response.into_body();
    let mut buffer = String::new();
    assert_eq!(next_block(&mut body, &mut buffer).await, "data: null\n\n");
    for _ in 0..2 {
        let before = tokio::time::Instant::now();
        assert_eq!(next_block(&mut body, &mut buffer).await, ": ping\n\n");
        // The paused clock moves in whole timer ticks: 15 s, to the millisecond.
        let waited = before.elapsed();
        assert!(
            (Duration::from_secs(15)..=Duration::from_millis(15_010)).contains(&waited),
            "{waited:?}"
        );
    }
}

#[tokio::test]
async fn the_request_timeout_does_not_cut_a_stream() {
    let app = paused_app().await;
    let router = opensecond_server::app::router(app.state.clone(), Duration::from_millis(100));
    let response = tower::ServiceExt::oneshot(router, Call::get("/api/live").request())
        .await
        .unwrap();
    let mut body = response.into_body();
    let mut buffer = String::new();
    assert_eq!(next_block(&mut body, &mut buffer).await, "data: null\n\n");
    tokio::time::advance(Duration::from_secs(1)).await;
    app.state.live().set(
        RoomId::MAIN,
        Some(opensecond_api::live::Live {
            text: String::new(),
            doing: Some("Still here".to_owned()),
            steps: Vec::new(),
            ..opensecond_api::live::Live::default()
        }),
    );
    assert_eq!(
        next_block(&mut body, &mut buffer).await,
        "data: {\"text\":\"\",\"doing\":\"Still here\"}\n\n",
        "ten timeouts later, the stream still carries events"
    );
}

#[tokio::test]
async fn the_stream_is_never_gzipped() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let response = app
        .send(
            Call::get("/api/live")
                .token(&session)
                .header("accept-encoding", "gzip")
                .request(),
        )
        .await;
    assert_eq!(response.status(), 200);
    assert!(response.headers().get("content-encoding").is_none());
}

#[tokio::test]
async fn a_live_sink_can_show_the_answer_as_it_is_written() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let mut events = open(&app, Call::get("/api/live").token(&session)).await;
    assert_eq!(events.next().await, LiveEvent::Idle);
    app.state
        .live()
        .update(RoomId::MAIN, |live| live.text = "Half an".to_owned());
    let event = events.next().await;
    assert_eq!(event.live().unwrap().text, "Half an");
}

impl Events {
    async fn next_named(&mut self) -> (Option<String>, String) {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let mut event_name = None;
                let mut data = Vec::new();
                for line in block.lines() {
                    if let Some(name) = line.strip_prefix("event: ") {
                        event_name = Some(name.to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data.push(d);
                    }
                }
                if data.is_empty() {
                    continue;
                }
                return (event_name, data.join("\n"));
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), self.body.frame())
                .await
                .expect("an event within 5 s")
                .expect("the stream is open")
                .expect("a frame");
            if let Ok(chunk) = frame.into_data() {
                self.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    }
}

#[tokio::test]
pub(crate) async fn v2_stream_emits_snapshot_deltas_and_committed_messages() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let mut events = open(&app, Call::get("/api/live?v=2").token(&session)).await;
    let (name, data) = events.next_named().await;
    assert_eq!(name.as_deref(), Some("snapshot"));
    let snap: opensecond_api::live::LiveSnapshot = serde_json::from_str(&data).unwrap();
    assert_eq!(snap.live, None);

    app.assistant.answers(&["Checking files"], Some("Done!"));
    app.state
        .talk()
        .talk(RoomId::MAIN, "Hello".to_owned(), None)
        .await
        .unwrap();

    let mut saw_user = false;
    let mut saw_assistant = false;
    let mut saw_end = false;
    while !saw_end {
        let (name, data) = events.next_named().await;
        match name.as_deref() {
            Some("chat_message") => {
                let msg: opensecond_api::live::LiveMessageEvent =
                    serde_json::from_str(&data).unwrap();
                if msg.message.mine {
                    saw_user = msg.message.text == "Hello";
                } else {
                    saw_assistant = msg.message.text == "Done!";
                }
            }
            Some("turn_end") => {
                let end: opensecond_api::live::LiveTurnEnd = serde_json::from_str(&data).unwrap();
                assert_eq!(end.reason, opensecond_api::live::TurnEndReason::Replied);
                saw_end = true;
            }
            _ => {}
        }
    }
    assert!(saw_user && saw_assistant);
}

fn emit_sample_v3_turn(hub: &opensecond_server::services::live::LiveHub) {
    use opensecond_api::live::{
        LiveActivityGroup, LiveGroupKind, LivePlanItem, LivePlanStatus, LiveStep, LiveStepKind,
        LiveStepStatus, LiveSubagent, LiveSubagentStatus, TurnEndReason,
    };

    let room = RoomId::MAIN;
    let turn = hub.begin_turn(
        room,
        opensecond_api::time::Timestamp::from("2026-11-30T22:00:00Z".to_owned()),
        Some("Thinking…".to_owned()),
    );
    hub.push_plan(
        room,
        Some("acp_steps".to_owned()),
        &[LivePlanItem {
            id: "1".to_owned(),
            title: "Inspect code".to_owned(),
            status: LivePlanStatus::InProgress,
            active_label: None,
        }],
    );
    hub.push_activity(
        room,
        Some("Reading 2 files".to_owned()),
        &[LiveStep {
            id: "r-1".to_owned(),
            kind: LiveStepKind::Tool,
            label: "Reading a.rs".to_owned(),
            status: LiveStepStatus::Done,
            detail: None,
        }],
        &[LiveActivityGroup {
            id: "grp-read-r-1".to_owned(),
            kind: LiveGroupKind::Read,
            summary: "Read 2 files".to_owned(),
            status: LiveStepStatus::Done,
            count: 2,
            step_ids: vec!["r-1".to_owned()],
            files: Vec::new(),
        }],
    );
    hub.push_subagents(
        room,
        &[LiveSubagent {
            id: "sub-1".to_owned(),
            conversation_id: Some("00000000-0000-0000-0000-000000000099".to_owned()),
            role: "Code Researcher".to_owned(),
            model: Some("flash".to_owned()),
            status: LiveSubagentStatus::Running,
            current_step: Some("Reading mod.rs".to_owned()),
            tool_count: 1,
            recent_steps: vec!["Reading mod.rs".to_owned()],
            started_at: None,
            finished_at: None,
        }],
    );
    hub.end_turn(room, Some(turn), TurnEndReason::Idle, None);
}

#[tokio::test]
async fn v3_stream_emits_plan_groups_and_subagents_while_v2_skips_v3_frames() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let mut v3 = open(&app, Call::get("/api/live?v=3").token(&session)).await;
    let mut v2 = open(&app, Call::get("/api/live?v=2").token(&session)).await;

    let (name3, _) = v3.next_named().await;
    let (name2, _) = v2.next_named().await;
    assert_eq!(name3.as_deref(), Some("snapshot"));
    assert_eq!(name2.as_deref(), Some("snapshot"));

    emit_sample_v3_turn(app.state.live());

    let mut v3_events = Vec::new();
    loop {
        let (name, data) = v3.next_named().await;
        let ev = name.unwrap_or_default();
        if ev == "plan" {
            let plan: opensecond_api::live::LivePlanEvent = serde_json::from_str(&data).unwrap();
            assert_eq!(plan.source.as_deref(), Some("acp_steps"));
            assert_eq!(plan.items.len(), 1);
        } else if ev == "subagent" {
            let sub: opensecond_api::live::LiveSubagentEvent = serde_json::from_str(&data).unwrap();
            assert_eq!(sub.subagents.len(), 1);
            assert_eq!(sub.subagents[0].role, "Code Researcher");
        } else if ev == "step" {
            let step: opensecond_api::live::LiveStepEvent = serde_json::from_str(&data).unwrap();
            if !step.groups.is_empty() {
                assert_eq!(step.groups[0].summary, "Read 2 files");
            }
        }
        let ended = ev == "turn_end";
        v3_events.push(ev);
        if ended {
            break;
        }
    }
    assert!(v3_events.iter().any(|e| e == "plan"), "{v3_events:?}");
    assert!(v3_events.iter().any(|e| e == "subagent"), "{v3_events:?}");

    let mut v2_events = Vec::new();
    loop {
        let (name, _) = v2.next_named().await;
        let ev = name.unwrap_or_default();
        let ended = ev == "turn_end";
        v2_events.push(ev);
        if ended {
            break;
        }
    }
    assert!(!v2_events.iter().any(|e| e == "plan"), "{v2_events:?}");
    assert!(!v2_events.iter().any(|e| e == "subagent"), "{v2_events:?}");
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end test verifying concurrent v4, v5, and buffered delivery streams"
)]
async fn v4_stream_remains_backwards_compatible_with_deltas_and_buffered_modes_work_concurrently() {
    use opensecond_api::live::{LiveDelta, LiveTypingEvent, LiveTypingState, TurnEndReason};
    use opensecond_api::time::Timestamp;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let mut v4 = open(&app, Call::get("/api/live?v=4").token(&session)).await;
    let mut v5 = open(&app, Call::get("/api/live?v=5").token(&session)).await;
    let mut v4_buf = open(
        &app,
        Call::get("/api/live?v=4&delivery=buffered").token(&session),
    )
    .await;

    assert_eq!(v4.next_named().await.0.as_deref(), Some("snapshot"));
    assert_eq!(v5.next_named().await.0.as_deref(), Some("snapshot"));
    assert_eq!(v4_buf.next_named().await.0.as_deref(), Some("snapshot"));

    let hub = app.state.live();
    let room = RoomId::MAIN;
    let started = Timestamp::from("2026-12-23T12:00:00Z".to_owned());
    let turn = hub.begin_turn(room, started, Some("Thinking…".to_owned()));
    hub.push_doing(room, "Checking calendar".to_owned());
    hub.push_delta(room, true, "Final ");
    hub.push_delta(room, false, "answer");
    hub.push_think(room, true, "Weighing options", Some("Plan".to_owned()));
    hub.push_message(
        room,
        Some(turn),
        opensecond_api::chat::ChatMessage {
            id: opensecond_api::ids::MessageId::new(1),
            mine: false,
            event: false,
            text: "Final answer".to_owned(),
            time: "now".to_owned(),
            at: Timestamp::from("2026-12-23T12:00:01Z".to_owned()),
            files: Vec::new(),
            reply: None,
            quotes: Vec::new(),
            refs: Vec::new(),
            trace: None,
            threads: Vec::new(),
            rollup: None,
            pinned: false,
            proposals: Vec::new(),
            suggested_replies: Vec::new(),
            author_agent_id: None,
            blocks: Vec::new(),
            recalled_from: Vec::new(),
            queued: false,
        },
    );
    hub.end_turn(room, Some(turn), TurnEndReason::Replied, None);

    let mut v4_saw_delta = false;
    let mut v4_saw_think = false;
    loop {
        let (name, data) = v4.next_named().await;
        match name.as_deref() {
            Some("delta") => {
                let d: LiveDelta = serde_json::from_str(&data).unwrap();
                assert_ne!(d.text, "");
                v4_saw_delta = true;
            }
            Some("think") => v4_saw_think = true,
            Some("turn_end") => break,
            _ => {}
        }
    }
    assert!(v4_saw_delta && v4_saw_think);

    for (label, stream) in [("v5", &mut v5), ("v4_buffered", &mut v4_buf)] {
        let mut saw_typing_states = Vec::new();
        let mut saw_message = false;
        let mut saw_end = false;
        while !saw_end {
            let (name, data) = stream.next_named().await;
            match name.as_deref() {
                Some("delta" | "think") => {
                    panic!("{label} must suppress incremental {name:?} frames: {data}");
                }
                Some("typing") => {
                    let ev: LiveTypingEvent = serde_json::from_str(&data).unwrap();
                    assert_eq!(ev.started_at.as_str(), "2026-12-23T12:00:00Z");
                    saw_typing_states.push(ev.state);
                }
                Some("chat_message") => saw_message = true,
                Some("turn_end") => saw_end = true,
                _ => {}
            }
        }
        assert!(saw_message, "{label} missing chat_message");
        assert!(
            saw_typing_states.contains(&LiveTypingState::Thinking),
            "{label} missing thinking: {saw_typing_states:?}"
        );
        assert!(
            saw_typing_states.contains(&LiveTypingState::Tooling),
            "{label} missing tooling: {saw_typing_states:?}"
        );
        assert!(
            saw_typing_states.contains(&LiveTypingState::Composing),
            "{label} missing composing: {saw_typing_states:?}"
        );
        assert_eq!(
            saw_typing_states.last(),
            Some(&LiveTypingState::Idle),
            "{label} must settle to idle: {saw_typing_states:?}"
        );
    }

    // Stopped & failed turns also settle cleanly to typing idle.
    for reason in [TurnEndReason::Stopped, TurnEndReason::Failed] {
        let t = hub.begin_turn(
            room,
            Timestamp::from("2026-12-23T12:01:00Z".to_owned()),
            None,
        );
        hub.end_turn(room, Some(t), reason.clone(), None);
        let mut saw_idle = false;
        loop {
            let (name, data) = v5.next_named().await;
            match name.as_deref() {
                Some("typing") => {
                    let ev: LiveTypingEvent = serde_json::from_str(&data).unwrap();
                    if ev.turn == t && ev.state == LiveTypingState::Idle {
                        saw_idle = true;
                    }
                }
                Some("turn_end") => break,
                _ => {}
            }
        }
        assert!(saw_idle, "missing idle frame for {reason:?}");
    }
}

fn sample_v5_plan_items() -> Vec<opensecond_api::live::LivePlanItem> {
    use opensecond_api::live::{LivePlanItem, LivePlanStatus};

    vec![
        LivePlanItem {
            id: "1".to_owned(),
            title: "Reviewed launch brief".to_owned(),
            status: LivePlanStatus::Done,
            active_label: None,
        },
        LivePlanItem {
            id: "2".to_owned(),
            title: "Reading fact_set.json".to_owned(),
            status: LivePlanStatus::InProgress,
            active_label: None,
        },
        LivePlanItem {
            id: "3".to_owned(),
            title: "Compare venue holds".to_owned(),
            status: LivePlanStatus::InProgress,
            active_label: Some("Comparing venue hold windows".to_owned()),
        },
        LivePlanItem {
            id: "4".to_owned(),
            title: "Share summary".to_owned(),
            status: LivePlanStatus::Pending,
            active_label: None,
        },
    ]
}

#[tokio::test]
async fn buffered_v5_emits_sanitized_thinking_steps_and_scrubs_raw_tool_events() {
    use opensecond_api::live::{
        LiveSnapshot, LiveStep, LiveStepKind, LiveStepStatus, LiveTypingEvent, LiveTypingState,
        ThinkingStepState, TurnEndReason,
    };
    use opensecond_api::time::Timestamp;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let hub = app.state.live();
    let room = RoomId::MAIN;

    let started = Timestamp::from("2026-12-24T12:00:00Z".to_owned());
    let turn = hub.begin_turn(room, started, Some("Reading fact_set.json".to_owned()));
    hub.push_activity(
        room,
        Some("Reading fact_set.json".to_owned()),
        &[LiveStep {
            id: "tool-1".to_owned(),
            kind: LiveStepKind::Tool,
            label: "Reading fact_set.json".to_owned(),
            status: LiveStepStatus::Running,
            detail: None,
        }],
        &[],
    );

    let mut v5 = open(&app, Call::get("/api/live?v=5").token(&session)).await;
    let (snap_ev, snap_json) = v5.next_named().await;
    assert_eq!(snap_ev.as_deref(), Some("snapshot"));
    assert!(!snap_json.contains("fact_set.json"), "{snap_json}");
    assert!(!snap_json.contains("thinkingSteps"), "{snap_json}");
    let snap: LiveSnapshot = serde_json::from_str(&snap_json).unwrap();
    let snap_live = snap.live.expect("active live turn");
    assert_eq!(snap_live.steps, Vec::new());
    assert_eq!(snap_live.groups, Vec::new());
    assert_eq!(snap_live.thinking_steps, Vec::new());

    let (t_ev, t_json) = v5.next_named().await;
    assert_eq!(t_ev.as_deref(), Some("typing"));
    assert!(!t_json.contains("fact_set.json"), "{t_json}");
    assert!(!t_json.contains("thinkingSteps"), "{t_json}");
    let typing: LiveTypingEvent = serde_json::from_str(&t_json).unwrap();
    assert_eq!(typing.hint.as_deref(), Some("Reading files"));
    assert_eq!(typing.thinking_steps, Vec::new());

    hub.push_plan(room, Some("acp_steps".to_owned()), &sample_v5_plan_items());
    let mut got_steps = None;
    for _ in 0..8 {
        let (ev, data) = v5.next_named().await;
        if ev.as_deref() == Some("typing") {
            let frame: LiveTypingEvent = serde_json::from_str(&data).unwrap();
            if !frame.thinking_steps.is_empty() {
                assert!(!data.contains("fact_set.json"), "{data}");
                got_steps = Some(frame.thinking_steps);
                break;
            }
        }
    }
    let steps = got_steps.expect("typing frame with thinkingSteps");
    assert_eq!(steps.len(), 3);
    assert_eq!(
        (steps[0].label.as_str(), &steps[0].state),
        ("Reviewed launch brief", &ThinkingStepState::Done)
    );
    assert_eq!(
        (steps[1].label.as_str(), &steps[1].state),
        ("Comparing venue hold windows", &ThinkingStepState::Doing)
    );
    assert_eq!(
        (steps[2].label.as_str(), &steps[2].state),
        ("Share summary", &ThinkingStepState::Todo)
    );

    hub.end_turn(room, Some(turn), TurnEndReason::Replied, None);
    let mut saw_idle = false;
    loop {
        let (ev, data) = v5.next_named().await;
        match ev.as_deref() {
            Some("typing") => {
                let frame: LiveTypingEvent = serde_json::from_str(&data).unwrap();
                if frame.state == LiveTypingState::Idle {
                    assert_eq!(frame.thinking_steps, Vec::new());
                    saw_idle = true;
                }
            }
            Some("turn_end") => break,
            _ => {}
        }
    }
    assert!(saw_idle);
}

async fn seed_thread_with_plan(app: &TestApp) -> (opensecond_core::task::TaskId, RoomId) {
    use opensecond_core::task::Who;
    use opensecond_core::task::plan::{NewStep, StepState};

    let created = app
        .state
        .tasks()
        .create(
            opensecond_db::NewTask {
                title: "Venue comparison".to_owned(),
                thread: Some(opensecond_db::NewTaskThread {
                    parent: RoomId::MAIN,
                    anchor: None,
                    name: None,
                }),
                ..opensecond_db::NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap();
    let room = app
        .state
        .rooms()
        .store()
        .of_task(created.id)
        .await
        .unwrap()
        .expect("task thread room")
        .id;
    let plan = vec![
        NewStep {
            title: "Reviewed launch brief".to_owned(),
            state: Some(StepState::Done),
            ..NewStep::default()
        },
        NewStep {
            title: "Check venue budget".to_owned(),
            state: Some(StepState::Doing),
            ..NewStep::default()
        },
        NewStep {
            title: "Reading fact_set.json".to_owned(),
            state: Some(StepState::Todo),
            ..NewStep::default()
        },
    ];
    app.state
        .tasks()
        .set_plan(created.id, plan, None, Who::Assistant)
        .await
        .unwrap();
    (created.id, room)
}

#[tokio::test]
async fn task_plan_updates_sync_plain_thinking_steps_into_active_thread_stream() {
    use opensecond_api::live::{LiveSnapshot, ThinkingStepState, TurnEndReason};
    use opensecond_api::time::Timestamp;
    use opensecond_core::task::Who;
    use opensecond_core::task::plan::{Edit, StepRef, StepState};

    let app = TestApp::with_dependencies(
        opensecond_server::config::AuthMode::Enforce,
        |dependencies, _| opensecond_server::app::Dependencies {
            task_plans: true,
            ..dependencies
        },
    )
    .await;
    let session = app.sign_in().await;
    let (task_id, room) = seed_thread_with_plan(&app).await;
    // Updating a plan must NOT flip an idle room into working.
    assert!(app.state.live().now(room).is_none());

    let turn = app.state.live().begin_turn(
        room,
        Timestamp::from("2026-12-24T12:10:00Z".to_owned()),
        None,
    );
    let mut v5 = open(
        &app,
        Call::get(&format!("/api/live?room={}&v=5", room.get())).token(&session),
    )
    .await;
    let (ev, json) = v5.next_named().await;
    assert_eq!(ev.as_deref(), Some("snapshot"));
    assert!(!json.contains("fact_set.json"), "{json}");
    let snap: LiveSnapshot = serde_json::from_str(&json).unwrap();
    let initial_steps = snap.live.expect("live turn").thinking_steps;
    assert_eq!(initial_steps.len(), 2);
    assert_eq!(
        (initial_steps[0].label.as_str(), &initial_steps[0].state),
        ("Reviewed launch brief", &ThinkingStepState::Done)
    );
    assert_eq!(
        (initial_steps[1].label.as_str(), &initial_steps[1].state),
        ("Check venue budget", &ThinkingStepState::Doing)
    );

    let edit = Edit {
        step: Some(StepRef::Id(2)),
        state: Some(StepState::Done),
        ..Edit::default()
    };
    app.state
        .tasks()
        .edit_plan(task_id, edit, None, Who::Assistant)
        .await
        .unwrap();

    let mut saw_done = false;
    for _ in 0..8 {
        let (name, data) = v5.next_named().await;
        if name.as_deref() == Some("typing") {
            let frame: opensecond_api::live::LiveTypingEvent = serde_json::from_str(&data).unwrap();
            if frame
                .thinking_steps
                .iter()
                .any(|s| s.label == "Check venue budget" && s.state == ThinkingStepState::Done)
            {
                saw_done = true;
                break;
            }
        }
    }
    assert!(saw_done, "expected updated typing thinkingSteps");

    app.state
        .live()
        .end_turn(room, Some(turn), TurnEndReason::Replied, None);
}

#[tokio::test]
pub(crate) async fn multiplexed_home_sse_updates_focus_room_and_rejects_invalid_or_unknown_streams()
{
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // Unauthenticated focus update returns 401.
    let unauth = app
        .call(
            Call::put("/api/live/focus")
                .json(&serde_json::json!({ "streamId": "mobile-stream-1", "room": 1 })),
        )
        .await;
    assert_eq!(unauth.status, 401, "{}", unauth.text);

    let stream = open(
        &app,
        Call::get(&format!(
            "/api/live?v=5&scope=home&streamId=mobile-stream-1&focusRoom={}",
            RoomId::MAIN.get()
        ))
        .token(&session),
    )
    .await;

    // Unknown stream returns 404; invalid streamId returns 400.
    let unknown = app
        .call(
            Call::put("/api/live/focus")
                .token(&session)
                .json(&serde_json::json!({ "streamId": "does-not-exist", "room": 1 })),
        )
        .await;
    assert_eq!(unknown.status, 404, "{}", unknown.text);

    let invalid = app
        .call(
            Call::put("/api/live/focus")
                .token(&session)
                .json(&serde_json::json!({ "streamId": "bad/stream", "room": 1 })),
        )
        .await;
    assert_eq!(invalid.status, 400, "{}", invalid.text);

    // Updating the active stream succeeds with 200 and advertises fullEphemeral.
    let ok = app
        .call(
            Call::put("/api/live/focus")
                .token(&session)
                .json(&serde_json::json!({ "streamId": "mobile-stream-1", "room": null })),
        )
        .await;
    assert_eq!(ok.status, 200, "{}", ok.text);
    assert_eq!(ok.json()["fullEphemeral"], serde_json::json!(true));
    let reply: opensecond_api::live::LiveFocusReply = ok.read_as();
    assert!(reply.ok);
    assert_eq!(reply.room, None);
    assert!(reply.full_ephemeral);

    drop(stream);
}

fn sample_chat_message(id: i64, text: &str, at: &str) -> opensecond_api::chat::ChatMessage {
    opensecond_api::chat::ChatMessage {
        id: opensecond_api::ids::MessageId::new(id),
        mine: false,
        event: false,
        text: text.to_owned(),
        time: "now".to_owned(),
        at: opensecond_api::time::Timestamp::from(at.to_owned()),
        files: Vec::new(),
        reply: None,
        quotes: Vec::new(),
        refs: Vec::new(),
        trace: None,
        threads: Vec::new(),
        rollup: None,
        pinned: false,
        proposals: Vec::new(),
        suggested_replies: Vec::new(),
        author_agent_id: None,
        blocks: Vec::new(),
        recalled_from: Vec::new(),
        queued: false,
    }
}

fn sample_subagent() -> opensecond_api::live::LiveSubagent {
    opensecond_api::live::LiveSubagent {
        id: "sub-home-1".to_owned(),
        conversation_id: None,
        role: "Researcher".to_owned(),
        model: Some("flash".to_owned()),
        status: opensecond_api::live::LiveSubagentStatus::Running,
        current_step: Some("Checking docs".to_owned()),
        tool_count: 1,
        recent_steps: vec!["Checking docs".to_owned()],
        started_at: None,
        finished_at: None,
    }
}

fn sample_queued_message() -> opensecond_api::talk::QueuedMessage {
    opensecond_api::talk::QueuedMessage {
        id: opensecond_api::ids::QueuedId::new(1),
        text: "Follow up".to_owned(),
        full_text: "Follow up".to_owned(),
        at: opensecond_api::time::Timestamp::from("2026-12-25T12:00:02Z".to_owned()),
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies every ephemeral event variant and persisted chat_message deduplication over one Home SSE stream"
)]
async fn multiplexed_home_sse_forwards_full_ephemeral_events_in_streaming_mode_without_message_duplication()
 {
    use opensecond_api::live::{
        LiveDelta, LiveMessageEvent, LivePlanEvent, LiveQueueEvent, LiveSnapshot, LiveStepEvent,
        LiveSubagentEvent, LiveThink, LiveTurnEnd, TurnEndReason,
    };
    use opensecond_api::time::Timestamp;

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let mut stream = open(
        &app,
        Call::get(&format!(
            "/api/live?v=5&scope=home&delivery=streaming&streamId=home-stream-full&focusRoom={}",
            RoomId::MAIN.get()
        ))
        .token(&session),
    )
    .await;

    let focus = app
        .call(Call::put("/api/live/focus").token(&session).json(
            &serde_json::json!({ "streamId": "home-stream-full", "room": RoomId::MAIN.get() }),
        ))
        .await;
    assert_eq!(focus.status, 200, "{}", focus.text);
    assert_eq!(focus.json()["fullEphemeral"], serde_json::json!(true));
    let focus_reply: opensecond_api::live::LiveFocusReply = focus.read_as();
    assert!(focus_reply.full_ephemeral);

    let hub = app.state.live();
    let room = RoomId::MAIN;
    let started = Timestamp::from("2026-12-25T12:00:00Z".to_owned());
    let turn = hub.begin_turn(room, started, Some("Thinking…".to_owned()));
    hub.push_think(room, true, "Weighing options", Some("Plan".to_owned()));
    hub.push_delta(room, true, "Draft ");
    hub.push_delta(room, false, "answer");
    hub.push_doing(room, "Checking files".to_owned());
    hub.push_plan(room, Some("acp_steps".to_owned()), &sample_v5_plan_items());
    hub.push_subagents(room, &[sample_subagent()]);
    hub.push_queue(room, vec![sample_queued_message()]);
    hub.push_message(
        room,
        Some(turn),
        sample_chat_message(1, "Synthetic duplicate", "2026-12-25T12:00:03Z"),
    );
    hub.end_turn(room, Some(turn), TurnEndReason::Replied, None);

    let mut saw_snapshot = false;
    let mut saw_think = false;
    let mut saw_delta = false;
    let mut saw_step = false;
    let mut saw_plan = false;
    let mut saw_subagent = false;
    let mut saw_queue = false;
    let mut saw_end = false;
    while !saw_end {
        let (name, data) = stream.next_named().await;
        match name.as_deref() {
            Some("snapshot") => {
                let _: LiveSnapshot = serde_json::from_str(&data).unwrap();
                saw_snapshot = true;
            }
            Some("think") => {
                let think: LiveThink = serde_json::from_str(&data).unwrap();
                assert!(think.text.contains("Weighing"), "{data}");
                saw_think = true;
            }
            Some("delta") => {
                let delta: LiveDelta = serde_json::from_str(&data).unwrap();
                assert!(!delta.text.is_empty(), "{data}");
                saw_delta = true;
            }
            Some("step") => {
                let _: LiveStepEvent = serde_json::from_str(&data).unwrap();
                saw_step = true;
            }
            Some("plan") => {
                let plan: LivePlanEvent = serde_json::from_str(&data).unwrap();
                assert!(!plan.items.is_empty(), "{data}");
                saw_plan = true;
            }
            Some("subagent") => {
                let sub: LiveSubagentEvent = serde_json::from_str(&data).unwrap();
                assert_eq!(sub.subagents.len(), 1, "{data}");
                saw_subagent = true;
            }
            Some("queue") => {
                let q: LiveQueueEvent = serde_json::from_str(&data).unwrap();
                assert_eq!(q.queued.len(), 1, "{data}");
                saw_queue = true;
            }
            Some("chat_message") => {
                panic!("RoomStreamEvent::Message must not be forwarded on Home SSE: {data}");
            }
            Some("turn_end") => {
                let end: LiveTurnEnd = serde_json::from_str(&data).unwrap();
                assert_eq!(end.turn, turn);
                saw_end = true;
            }
            _ => {}
        }
    }
    assert!(
        saw_snapshot
            && saw_think
            && saw_delta
            && saw_step
            && saw_plan
            && saw_subagent
            && saw_queue
            && saw_end,
        "missing expected events: snap={saw_snapshot} think={saw_think} delta={saw_delta} step={saw_step} plan={saw_plan} sub={saw_subagent} queue={saw_queue} end={saw_end}"
    );

    // Persisted messages arrive exactly once via SyncLiveEvent::ChatMessage (never duplicated).
    app.assistant.answers(&[], Some("ack-once"));
    let talk = app
        .call(
            Call::post(opensecond_api::paths::TALK)
                .token(&session)
                .json(&serde_json::json!({
                    "room": RoomId::MAIN.get(),
                    "text": "no-dup-check",
                    "clientId": "home-nodup-1"
                })),
        )
        .await;
    assert_eq!(talk.status, 200, "{}", talk.text);

    let mut user_hits = 0_usize;
    let mut reply_hits = 0_usize;
    let mut saw_talk_turn_end = false;
    loop {
        let (name, data) = stream.next_named().await;
        match name.as_deref() {
            Some("chat_message") => {
                let msg: LiveMessageEvent = serde_json::from_str(&data).unwrap();
                if msg.message.text == "no-dup-check" {
                    user_hits += 1;
                } else if msg.message.text == "ack-once" {
                    reply_hits += 1;
                }
            }
            Some("turn_end") => {
                saw_talk_turn_end = true;
            }
            _ => {}
        }
        if saw_talk_turn_end && user_hits > 0 && reply_hits > 0 {
            break;
        }
    }
    assert_eq!(user_hits, 1, "user chat_message must not be duplicated");
    assert_eq!(
        reply_hits, 1,
        "assistant chat_message must not be duplicated"
    );
}

#[tokio::test]
async fn multiplexed_home_sse_respects_buffered_delivery_and_emits_typing_cadence() {
    use opensecond_api::live::{
        LivePlanEvent, LiveQueueEvent, LiveSnapshot, LiveSubagentEvent, LiveTurnEnd,
        LiveTypingEvent, LiveTypingState, TurnEndReason,
    };
    use opensecond_api::time::Timestamp;

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let mut stream = open(
        &app,
        Call::get(&format!(
            "/api/live?v=5&scope=home&delivery=buffered&streamId=home-stream-buf&focusRoom={}",
            RoomId::MAIN.get()
        ))
        .token(&session),
    )
    .await;

    let hub = app.state.live();
    let room = RoomId::MAIN;
    let started = Timestamp::from("2026-12-25T12:05:00Z".to_owned());
    let turn = hub.begin_turn(room, started, Some("Thinking…".to_owned()));
    hub.push_doing(room, "Checking calendar".to_owned());
    hub.push_delta(room, true, "Buffered reply ");
    hub.push_think(room, true, "Internal reasoning", Some("Plan".to_owned()));
    hub.push_plan(room, Some("acp_steps".to_owned()), &sample_v5_plan_items());
    hub.push_subagents(room, &[sample_subagent()]);
    hub.push_queue(room, vec![sample_queued_message()]);
    hub.push_message(
        room,
        Some(turn),
        sample_chat_message(2, "Buffered message", "2026-12-25T12:05:02Z"),
    );
    hub.end_turn(room, Some(turn), TurnEndReason::Replied, None);

    let mut saw_snapshot = false;
    let mut typing_states = Vec::new();
    let mut saw_thinking_steps = false;
    let mut saw_plan = false;
    let mut saw_subagent = false;
    let mut saw_queue = false;
    let mut saw_end = false;
    while !saw_end {
        let (name, data) = stream.next_named().await;
        match name.as_deref() {
            Some("delta" | "think" | "chat_message") => {
                panic!("buffered multiplexed Home SSE must not emit {name:?}: {data}");
            }
            Some("snapshot") => {
                let snap: LiveSnapshot = serde_json::from_str(&data).unwrap();
                if let Some(live) = snap.live {
                    assert!(live.text.is_empty(), "{data}");
                    assert!(live.steps.is_empty(), "{data}");
                }
                saw_snapshot = true;
            }
            Some("typing") => {
                let typing: LiveTypingEvent = serde_json::from_str(&data).unwrap();
                if !typing.thinking_steps.is_empty() {
                    saw_thinking_steps = true;
                }
                typing_states.push(typing.state);
            }
            Some("plan") => {
                let _: LivePlanEvent = serde_json::from_str(&data).unwrap();
                saw_plan = true;
            }
            Some("subagent") => {
                let _: LiveSubagentEvent = serde_json::from_str(&data).unwrap();
                saw_subagent = true;
            }
            Some("queue") => {
                let _: LiveQueueEvent = serde_json::from_str(&data).unwrap();
                saw_queue = true;
            }
            Some("turn_end") => {
                let _: LiveTurnEnd = serde_json::from_str(&data).unwrap();
                saw_end = true;
            }
            _ => {}
        }
    }
    assert!(saw_snapshot && saw_plan && saw_subagent && saw_queue && saw_end);
    assert!(
        saw_thinking_steps,
        "expected typing frame with thinkingSteps"
    );
    assert!(
        typing_states.contains(&LiveTypingState::Thinking),
        "{typing_states:?}"
    );
    assert!(
        typing_states.contains(&LiveTypingState::Tooling),
        "{typing_states:?}"
    );
    assert!(
        typing_states.contains(&LiveTypingState::Composing),
        "{typing_states:?}"
    );
    assert_eq!(typing_states.last(), Some(&LiveTypingState::Idle));
}

#[tokio::test]
async fn multiplexed_home_sse_forwards_workspace_broadcasts() {
    use opensecond_api::approvals::{APPROVALS_EVENT, ApprovalState, ApprovalsEvent};
    use opensecond_api::goals::{GOALS_EVENT, GoalsEvent};
    use opensecond_api::ids::ApprovalId;
    use opensecond_api::onboarding::{
        ONBOARDING_CHANGED_EVENT, OnboardingChangedEvent, OnboardingStage,
    };
    use opensecond_api::provisioning::{
        PROVISIONING_EVENT, ProvisionProgressEvent, ProvisionProgressKind, ProvisionStage,
    };
    use opensecond_api::time::Timestamp;

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let mut stream = open(
        &app,
        Call::get(&format!(
            "/api/live?v=5&scope=home&streamId=home-stream-ws&focusRoom={}",
            RoomId::MAIN.get()
        ))
        .token(&session),
    )
    .await;

    app.state.approvals().events().send(ApprovalsEvent {
        id: ApprovalId::new(9),
        state: ApprovalState::Pending,
        pending: 2,
    });
    app.state.plan().announce(Some(7), "set");
    app.state
        .live()
        .publish_onboarding_changed(OnboardingChangedEvent {
            stage: OnboardingStage::Active,
            done_count: 1,
            total_count: 9,
            required_done_count: 1,
            required_total_count: 7,
            next_step_id: None,
            dismissed: false,
            completed: false,
            changed_steps: Vec::new(),
            emitted_at: Timestamp::from("2026-12-25T12:00:00Z".to_owned()),
        });
    app.state
        .live()
        .publish_provisioning_progress(ProvisionProgressEvent {
            run_id: "prov_1".to_owned(),
            sequence: 0,
            stage: ProvisionStage::CreatingServer,
            elapsed_ms: 100,
            server_id: None,
            ipv4: None,
            event: ProvisionProgressKind::Entered,
            timestamp: "2026-12-25T12:00:00Z".to_owned(),
        });

    let mut saw_approvals = false;
    let mut saw_goals = false;
    let mut saw_onboarding = false;
    let mut saw_provisioning = false;
    while !(saw_approvals && saw_goals && saw_onboarding && saw_provisioning) {
        let (name, data) = stream.next_named().await;
        match name.as_deref() {
            Some(APPROVALS_EVENT) => {
                let ev: ApprovalsEvent = serde_json::from_str(&data).unwrap();
                assert_eq!(ev.id, ApprovalId::new(9));
                assert_eq!(ev.pending, 2);
                saw_approvals = true;
            }
            Some(GOALS_EVENT) => {
                let ev: GoalsEvent = serde_json::from_str(&data).unwrap();
                assert_eq!(ev.change, "set");
                saw_goals = true;
            }
            Some(ONBOARDING_CHANGED_EVENT) => {
                let ev: OnboardingChangedEvent = serde_json::from_str(&data).unwrap();
                assert_eq!(ev.stage, OnboardingStage::Active);
                saw_onboarding = true;
            }
            Some(PROVISIONING_EVENT) => {
                let ev: ProvisionProgressEvent = serde_json::from_str(&data).unwrap();
                assert_eq!(ev.run_id, "prov_1");
                assert_eq!(ev.stage, ProvisionStage::CreatingServer);
                saw_provisioning = true;
            }
            _ => {}
        }
    }
}

async fn read_until_two_messages(stream: &mut Events) -> Vec<(Option<String>, String, String)> {
    let mut out = Vec::new();
    while out.len() < 2 {
        let block = loop {
            if let Some(end) = stream.buffer.find("\n\n") {
                break stream.buffer.drain(..end + 2).collect::<String>();
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), stream.body.frame())
                .await
                .expect("an event within 5 s")
                .expect("the stream is open")
                .expect("a frame");
            if let Ok(chunk) = frame.into_data() {
                stream.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        };
        let mut id = None;
        let mut event = None;
        let mut data_lines = Vec::new();
        for line in block.lines() {
            let line = line.trim_end_matches('\r');
            if let Some(v) = line.strip_prefix("id:") {
                id = Some(v.trim().to_owned());
            } else if let Some(v) = line.strip_prefix("event:") {
                event = Some(v.trim().to_owned());
            } else if let Some(v) = line.strip_prefix("data:") {
                data_lines.push(v.trim_start().to_owned());
            }
        }
        if matches!(
            event.as_deref(),
            Some(opensecond_api::live::MESSAGE_EVENT | opensecond_api::live::ZSTD_FRAME_EVENT)
        ) {
            out.push((id, event.unwrap(), data_lines.join("\n")));
        }
    }
    out
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies small and 25 KB chat_message frames across Home, mux Home, plain Home, and room SSE streams"
)]
async fn sse_compress_zstd_compresses_large_chat_messages_preserves_id_and_leaves_small_or_non_opting_unchanged()
 {
    use base64::Engine as _;
    use opensecond_api::live::{
        CompressedSseFrame, LiveMessageEvent, MESSAGE_EVENT, ZSTD_FRAME_EVENT,
    };
    use opensecond_core::message::{Author, NewMessage};
    use opensecond_db::Database;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let mut opted_home = open(
        &app,
        Call::get("/api/live?v=5&scope=home&sseCompress=zstd").token(&session),
    )
    .await;
    let mut plain_home = open(&app, Call::get("/api/live?v=5&scope=home").token(&session)).await;
    let mut mux_home = open(
        &app,
        Call::get("/api/live?v=5&scope=home&streamId=home-zstd-1&sseCompress=zstd").token(&session),
    )
    .await;
    let mut opted_room = open(
        &app,
        Call::get(&format!(
            "/api/live?room={}&v=5&sseCompress=zstd",
            RoomId::MAIN.get()
        ))
        .token(&session),
    )
    .await;

    // 1. Small message (< 2,048 bytes): stays plain chat_message on all streams.
    let small_stored = db
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Short reply under threshold.".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    let small_chat = sample_chat_message(
        small_stored.id.get(),
        &small_stored.text,
        "2026-12-25T12:10:00Z",
    );
    let small_seq = app
        .state
        .sync()
        .publish_message(RoomId::MAIN, None, &small_stored, &small_chat, None, None)
        .await;
    app.state.live().push_message_with_sync(
        RoomId::MAIN,
        None,
        small_chat.clone(),
        Some(small_seq),
        None,
        false,
    );

    // 2. Large ~25 KB markdown reply (> 2,048 bytes): event: zstd on opted-in streams only.
    let section = "## Summary Section\n\n- Action item reviewed and confirmed with no blockers.\n- Next steps scheduled for the upcoming milestone review.\n\n";
    let large_text = section.repeat(180);
    assert!(large_text.len() > 20_000);
    let large_stored = db
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: large_text.clone(),
                reply_to: None,
            },
            now + jiff::SignedDuration::from_secs(1),
        )
        .await
        .unwrap();
    let large_chat = sample_chat_message(
        large_stored.id.get(),
        &large_stored.text,
        "2026-12-25T12:10:01Z",
    );
    let large_seq = app
        .state
        .sync()
        .publish_message(RoomId::MAIN, None, &large_stored, &large_chat, None, None)
        .await;
    assert!(large_seq > 0);
    app.state.live().push_message_with_sync(
        RoomId::MAIN,
        None,
        large_chat.clone(),
        Some(large_seq),
        None,
        false,
    );

    let opted_home_frames = read_until_two_messages(&mut opted_home).await;
    assert_eq!(opted_home_frames[0].1, MESSAGE_EVENT);
    assert_eq!(opted_home_frames[1].1, ZSTD_FRAME_EVENT);
    assert_eq!(
        opted_home_frames[1].0.as_deref(),
        Some(large_seq.to_string()).as_deref()
    );
    let wrapped: CompressedSseFrame = serde_json::from_str(&opted_home_frames[1].2).unwrap();
    assert_eq!(wrapped.event, MESSAGE_EVENT);
    assert_eq!(wrapped.encoding, "zstd");
    let compressed = base64::engine::general_purpose::STANDARD
        .decode(&wrapped.data)
        .unwrap();
    let decoded = zstd::stream::decode_all(&compressed[..]).unwrap();
    let decoded_event: LiveMessageEvent = serde_json::from_slice(&decoded).unwrap();
    assert_eq!(decoded_event.seq, Some(large_seq));
    assert_eq!(decoded_event.message.text, large_text);
    assert!(
        opted_home_frames[1].2.len() * 3 < decoded.len(),
        "expected >= 3x shrinkage on 25 KB markdown (wire={} raw={})",
        opted_home_frames[1].2.len(),
        decoded.len()
    );

    let plain_home_frames = read_until_two_messages(&mut plain_home).await;
    assert_eq!(plain_home_frames[0].1, MESSAGE_EVENT);
    assert_eq!(plain_home_frames[1].1, MESSAGE_EVENT);
    let plain_large: LiveMessageEvent = serde_json::from_str(&plain_home_frames[1].2).unwrap();
    assert_eq!(plain_large.message.text, large_text);

    let mux_home_frames = read_until_two_messages(&mut mux_home).await;
    assert_eq!(mux_home_frames[0].1, MESSAGE_EVENT);
    assert_eq!(mux_home_frames[1].1, ZSTD_FRAME_EVENT);
    assert_eq!(
        mux_home_frames[1].0.as_deref(),
        Some(large_seq.to_string()).as_deref()
    );
    let mux_wrapped: CompressedSseFrame = serde_json::from_str(&mux_home_frames[1].2).unwrap();
    let mux_compressed = base64::engine::general_purpose::STANDARD
        .decode(&mux_wrapped.data)
        .unwrap();
    let mux_decoded = zstd::stream::decode_all(&mux_compressed[..]).unwrap();
    let mux_event: LiveMessageEvent = serde_json::from_slice(&mux_decoded).unwrap();
    assert_eq!(mux_event.message.text, large_text);

    let opted_room_frames = read_until_two_messages(&mut opted_room).await;
    assert_eq!(opted_room_frames[0].1, MESSAGE_EVENT);
    assert_eq!(opted_room_frames[1].1, ZSTD_FRAME_EVENT);
    assert_eq!(
        opted_room_frames[1].0.as_deref(),
        Some(large_seq.to_string()).as_deref()
    );
    let room_wrapped: CompressedSseFrame = serde_json::from_str(&opted_room_frames[1].2).unwrap();
    let room_compressed = base64::engine::general_purpose::STANDARD
        .decode(&room_wrapped.data)
        .unwrap();
    let room_decoded = zstd::stream::decode_all(&room_compressed[..]).unwrap();
    let room_event: LiveMessageEvent = serde_json::from_slice(&room_decoded).unwrap();
    assert_eq!(room_event.message.text, large_text);
}
