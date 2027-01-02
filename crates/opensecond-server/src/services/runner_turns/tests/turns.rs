//! Async integration tests for hut turn execution, model switching, recovery, and usage.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::mcp::SERVER_NAME;
use opensecond_api::wire::mcp::{SESSION_HEADER, SESSION_HEADER_VALUE, TOKEN_HEADER_VALUE};
use opensecond_core::RoomId;
use opensecond_core::agents::AgentId;
use opensecond_core::compute::DriverKind as ComputeDriverKind;
use opensecond_core::message::{Author, HistoryQuery, NewMessage};
use opensecond_db::{Database, DbError};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::super::stream::{drain_sse_buf, drain_sse_buf_with_metadata, drain_sse_buf_with_tools};
use super::{FakeHutRunner, MutableClock, setup_huts, setup_huts_with_uploads};
use crate::convert::room_to_api;
use crate::services::claude::kept_key;
use crate::services::live_steps::Activity;
use crate::services::talk::{Assistant, AssistantError, LiveSink, Turn};

fn model_setting_calls(runner: &FakeHutRunner) -> Vec<Value> {
    runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, p, b)| {
            m == "POST"
                && p == "/sessions/sess-demo-1/settings"
                && b.as_ref().is_some_and(|b| b.get("model").is_some())
        })
        .map(|(_, _, b)| b.clone().unwrap())
        .collect()
}

fn owner_turn(room: RoomId, said: opensecond_core::message::Message, text: &str) -> Turn {
    Turn {
        room,
        said,
        history: Vec::new(),
        files: Vec::new(),
        stopping: CancellationToken::new(),
        prompt: text.to_owned(),
        from_owner: true,
        allow_no_reply: false,
        is_event: false,
        interrupt: CancellationToken::new(),
        agent_token: None,
        fresh_session: false,
        is_guest: false,
        lane: crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN),
        scope_snapshot: None,
    }
}

async fn append_owner_msg(
    db: &Database,
    room: RoomId,
    text: &str,
    now: Timestamp,
) -> opensecond_core::message::Message {
    db.messages()
        .append(
            NewMessage {
                room,
                author: Author::User,
                text: text.to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn pinned_main_answers_on_the_selected_runner() {
    use opensecond_api::room_target::{PinnedTarget, RoomTarget, RoomTargetChange};
    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (huts, targets, _, live) = setup_huts(&db, runner, clock).await;
    let room = RoomId::MAIN;
    targets
        .change(
            room,
            RoomTargetChange {
                target: Some(RoomTarget::Pinned(PinnedTarget {
                    machine: "workstation".into(),
                    cwd: "~/api".to_owned(),
                    worktree: false,
                })),
                server_once: false,
            },
        )
        .await
        .unwrap();
    let msg = append_owner_msg(&db, room, "Hello", now).await;
    let reply = huts
        .respond(owner_turn(room, msg, "Hello"), LiveSink::new(live, room))
        .await
        .unwrap();
    assert_eq!(reply.as_deref(), Some("All fixed on workstation!"));
}

#[tokio::test]
async fn runs_turn_on_hut_streams_masked_trace_and_closes_idle() {
    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (huts, _targets, room, live) = setup_huts(&db, runner.clone(), clock.clone()).await;

    let msg = append_owner_msg(&db, room, "Run tests", now).await;
    let sink = LiveSink::new(live.clone(), room);
    let turn = owner_turn(room, msg, "Run tests");
    let reply = huts.respond(turn.clone(), sink.clone()).await.unwrap();
    assert_eq!(reply.as_deref(), Some("All fixed on workstation!"));
    let trace = sink.take_trace().unwrap();
    assert_eq!(trace.session.as_deref(), Some("sess-demo-1"));
    assert_eq!(
        sink.take_executed_target(),
        Some(crate::services::talk::ExecutedTarget::Hut {
            machine: "workstation".to_owned(),
            session: Some("sess-demo-1".to_owned()),
        })
    );
    assert!(
        !trace.steps[0]
            .detail
            .as_ref()
            .unwrap()
            .command
            .as_deref()
            .unwrap()
            .contains(&["sk-", "123456"].concat())
    );

    let calls = runner.calls.lock().unwrap().clone();
    let open_body = calls
        .iter()
        .find(|(m, p, _)| m == "POST" && p == "/sessions")
        .unwrap()
        .2
        .clone()
        .unwrap();
    assert_eq!(open_body["kind"], "room");
    assert_eq!(open_body["permission"], "ask");
    assert!(open_body["mcp"].get("url").is_none(), "{open_body}");
    assert_eq!(open_body["mcp"][SERVER_NAME]["type"], "http");
    assert_eq!(
        open_body["mcp"][SERVER_NAME]["url"],
        format!("http://127.0.0.1:8080{}", opensecond_api::paths::MCP_HUT)
    );
    assert_eq!(
        open_body["mcp"][SERVER_NAME]["headers"]["Authorization"],
        TOKEN_HEADER_VALUE
    );
    assert_eq!(
        open_body["mcp"][SERVER_NAME]["headers"][SESSION_HEADER],
        SESSION_HEADER_VALUE
    );
    assert!(open_body["token"].as_str().is_some_and(|s| !s.is_empty()));

    *clock.0.lock().unwrap() = now
        .checked_add(jiff::SignedDuration::from_mins(31))
        .unwrap();
    huts.close_idle();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        runner
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(m, p, _)| m == "POST" && p == "/sessions/sess-demo-1/stop")
    );

    let _ = AgentId::MAIN;
}

#[tokio::test]
async fn a_new_pick_moves_the_kept_hut_session_to_its_model_once() {
    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (huts, _targets, room, live) = setup_huts(&db, runner.clone(), clock.clone()).await;

    let said = append_owner_msg(&db, room, "First", now).await;
    huts.respond(
        owner_turn(room, said, "First"),
        LiveSink::new(live.clone(), room),
    )
    .await
    .unwrap();
    assert!(
        model_setting_calls(&runner).is_empty(),
        "a new session opens on its model"
    );

    let acp_target = opensecond_core::compute::ComputeTarget {
        device: "workstation".to_owned(),
        instance_id: "acp".to_owned(),
        driver: ComputeDriverKind::Acp,
        continuation_family: "acp:acp".to_owned(),
        model: "gemini-pro-orchestrator-neon".to_owned(),
        options: BTreeMap::new(),
        cost_class: opensecond_core::compute::CostClass::IncludedQuota,
        supports_native_swarm: false,
        supports_guarded_gate: true,
    };
    huts.compute
        .get()
        .unwrap()
        .set_room_chat_target(room, acp_target, BTreeMap::new(), None)
        .await
        .unwrap();
    let said = append_owner_msg(&db, room, "Second", now).await;
    huts.respond(
        owner_turn(room, said, "Second"),
        LiveSink::new(live.clone(), room),
    )
    .await
    .unwrap();
    assert_eq!(
        model_setting_calls(&runner),
        vec![json!({ "model": "gemini-pro-orchestrator-neon" })]
    );
    let calls = runner.calls.lock().unwrap().clone();
    let moved = calls
        .iter()
        .position(|(_, p, b)| {
            p == "/sessions/sess-demo-1/settings"
                && b.as_ref().is_some_and(|b| b.get("model").is_some())
        })
        .unwrap();
    let sent = calls
        .iter()
        .rposition(|(_, p, _)| p == "/sessions/sess-demo-1/send")
        .unwrap();
    assert!(moved < sent, "the session moves before the turn is sent");
    let kept = db.settings().get(&kept_key(room)).await.unwrap().unwrap();
    assert_eq!(kept.model.as_deref(), Some("gemini-pro-orchestrator-neon"));
    assert_eq!(kept.account, None, "the ACP agent runs on its own sign-in");

    let said = append_owner_msg(&db, room, "Third", now).await;
    huts.respond(owner_turn(room, said, "Third"), LiveSink::new(live, room))
        .await
        .unwrap();
    assert_eq!(
        model_setting_calls(&runner).len(),
        1,
        "an unchanged pick moves nothing"
    );
}

#[tokio::test]
async fn handles_mid_turn_drop_and_recovers_without_duplicate_answers() {
    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(true));
    let (huts, _targets, room, live) = setup_huts(&db, runner, clock).await;

    let msg = append_owner_msg(&db, room, "Fix bug", now).await;
    let reply = huts
        .respond(owner_turn(room, msg, "Fix bug"), LiveSink::new(live, room))
        .await
        .unwrap();
    assert_eq!(reply, None);

    let history = db
        .messages()
        .page(room, HistoryQuery::default())
        .await
        .unwrap();
    assert!(
        history
            .iter()
            .any(|m| m.author == Author::Event && m.text.contains("dropped off"))
    );

    huts.recover_dropped("workstation").await;
    huts.recover_dropped("workstation").await;
    let after = db
        .messages()
        .page(room, HistoryQuery::default())
        .await
        .unwrap();
    let answers: Vec<_> = after
        .iter()
        .filter(|m| m.author == Author::Assistant && m.text == "All fixed on workstation!")
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].author_agent_id, Some(AgentId::MAIN));
    assert!(
        db.message_traces()
            .get(answers[0].id)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn runner_context_events_and_session_head_propagate_to_room_context_service() {
    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (huts, _targets, room, live) = setup_huts(&db, runner, clock.clone()).await;
    let ctx_service = crate::services::room_context::RoomContextService::new(
        db.room_context(),
        db.settings(),
        live,
        clock,
    );
    huts.use_room_context(ctx_service.clone());
    let mut rx = ctx_service.events().subscribe();

    let mut buf = Vec::from(
        concat!(
            "data: {\"type\":\"context\",\"turn\":\"sess-demo-1:1\",\"context\":{\"usedTokens\":24000,\"maxTokens\":1000000,\"percent\":2,\"model\":\"gemini-pro-orchestrator-neon\",\"estimated\":false,\"updatedAt\":\"2026-02-01T00:00:00Z\"}}\n\n",
            "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"end\",\"outcome\":\"completed\"}}\n\n",
        )
        .as_bytes(),
    );
    let mut activity = Activity::new(LiveSink::new(huts.parts.live.clone(), room));
    let mut delta = String::new();
    let mut last = String::new();
    let mut outcome = None;
    let mut updates = Vec::new();
    drain_sse_buf(
        &mut buf,
        "sess-demo-1:1",
        &mut activity,
        &mut delta,
        &mut last,
        &mut outcome,
        &mut updates,
    );
    assert_eq!(outcome.as_deref(), Some("completed"));
    assert_eq!(updates.len(), 1);
    huts.record_remote_context(room, updates.pop().unwrap())
        .await;

    let saved = ctx_service.get(room).await.unwrap().expect("saved context");
    assert_eq!(saved.used_tokens, 24_000);
    assert_eq!(saved.max_tokens, 1_000_000);
    assert_eq!(saved.percent, 2);
    let ev = rx.recv().await.unwrap();
    assert_eq!(ev.room, room_to_api(room));
    assert_eq!(ev.context.as_ref().map(|c| c.used_tokens), Some(24_000));
}

#[tokio::test]
async fn recovers_dropped_turn_with_files_line_attaching_and_stripping() {
    let dir = tempfile::Builder::new()
        .prefix("hut-recover-")
        .tempdir()
        .unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(true));
    runner.set_last_answer("Recovered.\n\nFiles: /work/report.md, /work/.env");
    runner.add_file("/work/report.md", b"# Report");

    let (huts, _targets, room, live) = Box::pin(setup_huts_with_uploads(
        &db,
        runner,
        clock,
        Some(dir.path().join("uploads")),
    ))
    .await;

    let msg = append_owner_msg(&db, room, "Make report", now).await;
    assert_eq!(
        huts.respond(
            owner_turn(room, msg, "Make report"),
            LiveSink::new(live, room)
        )
        .await
        .unwrap(),
        None
    );

    huts.recover_dropped("workstation").await;
    let history = db
        .messages()
        .page(room, HistoryQuery::default())
        .await
        .unwrap();
    let reply = history
        .iter()
        .find(|m| m.author == Author::Assistant)
        .expect("recovered assistant message");
    assert_eq!(reply.text, "Recovered.\n\nFiles: /work/.env");
    assert_eq!(reply.author_agent_id, Some(AgentId::MAIN));
    let attached = db.files().of_messages(&[reply.id]).await.unwrap();
    let files = attached.get(&reply.id).expect("attached file");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "report.md");
}

#[tokio::test]
async fn remote_hut_turn_records_room_turn_usage() {
    let dir = tempfile::Builder::new()
        .prefix("hut-turn-usage-")
        .tempdir()
        .unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (huts, _targets, room, live) = Box::pin(setup_huts_with_uploads(
        &db,
        runner,
        Arc::clone(&clock),
        None,
    ))
    .await;
    let ctx_service = crate::services::room_context::RoomContextService::new(
        db.room_context(),
        db.settings(),
        live.clone(),
        clock,
    )
    .with_turn_log(db.turn_usage());
    huts.use_room_context(ctx_service.clone());

    let mut buf = Vec::from(
        concat!(
            "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"result\",\"id\":\"c-1\",\"error\":false,\"text\":\"read 400 chars\"}}\n\n",
            "data: {\"type\":\"context\",\"turn\":\"sess-demo-1:1\",\"context\":{\"usedTokens\":32000,\"maxTokens\":200000,\"percent\":16,\"inputTokens\":200,\"cacheReadTokens\":30000,\"cacheWriteTokens\":1800,\"model\":\"claude-sonnet-5-5\",\"estimated\":false,\"updatedAt\":\"2026-02-01T00:00:00Z\"}}\n\n"
        )
        .as_bytes(),
    );
    let mut activity = Activity::new(LiveSink::new(live, room));
    let mut delta = String::new();
    let mut last = String::new();
    let mut outcome = None;
    let mut updates = Vec::new();
    let mut tool_outputs = Vec::new();
    drain_sse_buf_with_tools(
        &mut buf,
        "sess-demo-1:1",
        &mut activity,
        &mut delta,
        &mut last,
        &mut outcome,
        &mut updates,
        &mut tool_outputs,
    );
    let answer = huts
        .finish_live_answer_with_usage(
            room,
            "workstation",
            "sess-demo-1",
            "sess-demo-1:1",
            "Done".to_owned(),
            String::new(),
            "completed",
            updates.pop(),
            true,
            None,
            &tool_outputs,
        )
        .await
        .unwrap();
    assert_eq!(answer, "All fixed on workstation!");

    let rows = db
        .turn_usage()
        .since(Timestamp::from_second(0).unwrap())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].room, room);
    assert_eq!(rows[0].session_id.as_deref(), Some("sess-demo-1"));
    assert_eq!(rows[0].input_tokens, 200);
    assert_eq!(rows[0].cache_read_tokens, 30_000);
    assert_eq!(rows[0].cache_write_tokens, 1_800);
    assert_eq!(rows[0].context_tokens, 32_000);
    assert_eq!(rows[0].model.as_deref(), Some("claude-sonnet-5-5"));
    assert!(rows[0].fresh_session);
    assert_eq!(rows[0].tool_outputs, 1);
    assert!(ctx_service.take_turn(room).is_some());
}

#[derive(Debug, Default)]
struct CountingAssistant {
    prompt_calls: AtomicUsize,
}

impl Assistant for CountingAssistant {
    fn respond(
        &self,
        _turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async { Ok(None) })
    }

    fn can_think(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }

    fn room_prompt(&self, _room: RoomId) -> BoxFuture<'_, Result<Option<String>, DbError>> {
        self.prompt_calls.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Ok(Some("static system prompt".to_owned())) })
    }
}

#[tokio::test]
async fn existing_session_skips_room_system_prompt_until_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (service, _targets, room, live) = setup_huts(&db, runner.clone(), clock).await;
    let counting = Arc::new(CountingAssistant::default());
    let assistant_trait: Arc<dyn Assistant> = counting.clone();
    service.use_assistant(Arc::downgrade(&assistant_trait));

    let first = append_owner_msg(&db, room, "First", now).await;
    service
        .respond(
            owner_turn(room, first, "First"),
            LiveSink::new(live.clone(), room),
        )
        .await
        .unwrap();
    assert_eq!(counting.prompt_calls.load(Ordering::Relaxed), 1);

    let second = append_owner_msg(&db, room, "Second", now).await;
    service
        .respond(
            owner_turn(room, second, "Second"),
            LiveSink::new(live.clone(), room),
        )
        .await
        .unwrap();
    assert_eq!(counting.prompt_calls.load(Ordering::Relaxed), 1);

    runner.refuse_next_send.store(true, Ordering::Relaxed);
    let third = append_owner_msg(&db, room, "Third", now).await;
    service
        .respond(owner_turn(room, third, "Third"), LiveSink::new(live, room))
        .await
        .unwrap();
    assert_eq!(counting.prompt_calls.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn end_step_with_last_and_context_skips_get_sessions_rpc() {
    let dir = tempfile::Builder::new()
        .prefix("hut-skip-get-")
        .tempdir()
        .unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (huts, _targets, room, live) = Box::pin(setup_huts_with_uploads(
        &db,
        Arc::clone(&runner),
        Arc::clone(&clock),
        None,
    ))
    .await;
    let ctx_service = crate::services::room_context::RoomContextService::new(
        db.room_context(),
        db.settings(),
        live.clone(),
        clock,
    )
    .with_turn_log(db.turn_usage());
    huts.use_room_context(ctx_service.clone());

    let mut buf = Vec::from(
        concat!(
            "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"text\",\"text\":\"Fast reply\"}}\n\n",
            "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"end\",\"outcome\":\"completed\",\"last\":\"Fast reply\",\"context\":{\"usedTokens\":18000,\"maxTokens\":200000,\"percent\":9,\"inputTokens\":150,\"cacheReadTokens\":16000,\"cacheWriteTokens\":1200,\"model\":\"claude-sonnet-5-5\",\"estimated\":false,\"updatedAt\":\"2026-02-01T00:00:00Z\"}}}\n\n"
        )
        .as_bytes(),
    );
    let mut activity = Activity::new(LiveSink::new(live, room));
    let mut delta = String::new();
    let mut last = String::new();
    let mut outcome = None;
    let mut end_has_final_metadata = false;
    let mut updates = Vec::new();
    let mut tool_outputs = Vec::new();
    drain_sse_buf_with_metadata(
        &mut buf,
        "sess-demo-1:1",
        &mut activity,
        &mut delta,
        &mut last,
        &mut outcome,
        &mut end_has_final_metadata,
        &mut updates,
        &mut tool_outputs,
    );
    assert!(end_has_final_metadata);
    assert_eq!(outcome.as_deref(), Some("completed"));
    let answer = huts
        .finish_live_answer_with_metadata(
            room,
            "workstation",
            "sess-demo-1",
            "sess-demo-1:1",
            last,
            delta,
            "completed",
            end_has_final_metadata,
            updates.pop(),
            false,
            None,
            &tool_outputs,
        )
        .await
        .unwrap();
    assert_eq!(answer, "Fast reply");
    let get_session_calls = runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, p, _)| m == "GET" && p == "/sessions/sess-demo-1")
        .count();
    assert_eq!(
        get_session_calls, 0,
        "expected no synchronous GET /sessions/{{id}} when end step carries final metadata"
    );
    let rows = db
        .turn_usage()
        .since(Timestamp::from_second(0).unwrap())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].context_tokens, 18_000);
    assert!(ctx_service.take_turn(room).is_some());
}

#[derive(Debug, Default)]
struct RecordingPromptAssistant {
    calls: Mutex<Vec<(RoomId, Option<AgentId>, bool)>>,
}

impl Assistant for RecordingPromptAssistant {
    fn respond(
        &self,
        _turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async { Ok(None) })
    }

    fn room_prompt(&self, room: RoomId) -> BoxFuture<'_, Result<Option<String>, DbError>> {
        self.calls.lock().unwrap().push((room, None, false));
        Box::pin(async { Ok(Some("default room prompt".to_owned())) })
    }

    fn room_prompt_for<'a>(
        &'a self,
        room: RoomId,
        agent: &'a AgentId,
        is_guest: bool,
    ) -> BoxFuture<'a, Result<Option<String>, DbError>> {
        self.calls
            .lock()
            .unwrap()
            .push((room, Some(agent.clone()), is_guest));
        let prompt = format!("prompt:{}:guest={is_guest}", agent.as_str());
        Box::pin(async move { Ok(Some(prompt)) })
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies snapshot-backed and storage-fallback hut identities end to end"
)]
async fn runner_turn_uses_room_prompt_for_and_real_space_and_guest_identity() {
    use opensecond_core::execution::{EndpointKind, ExecutionLaneKey};
    use opensecond_core::scope::{ScopeLifetime, ScopeMeta, Visibility};
    use opensecond_db::{NewSpace, RoomOwnerUpdate};

    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (service, _targets, room, live) = setup_huts(&db, runner.clone(), clock).await;
    let custom_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Workspace Alpha".to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            now,
        )
        .await
        .unwrap();
    db.compute()
        .set_space_config(
            custom_space.id,
            None,
            &BTreeMap::new(),
            &[opensecond_core::compute::SpaceComputeGrant {
                space_id: custom_space.id.get(),
                device: "workstation".to_owned(),
                instance_id: "a1".to_owned(),
            }],
            true,
            now,
        )
        .await
        .unwrap();
    db.rooms()
        .update_owner_fields(
            room,
            RoomOwnerUpdate {
                space: Some(custom_space.id),
                ..RoomOwnerUpdate::default()
            },
        )
        .await
        .unwrap();
    let recorder = Arc::new(RecordingPromptAssistant::default());
    let assistant_trait: Arc<dyn Assistant> = recorder.clone();
    service.use_assistant(Arc::downgrade(&assistant_trait));

    let specialist = AgentId::parse("lead").unwrap();
    let meta = ScopeMeta {
        room,
        space: custom_space.id,
        visibility: Visibility::Public,
        lifetime: ScopeLifetime::Ongoing,
        parent: None,
        task: None,
        group_brief: None,
        group_brief_version: 0,
        group_brief_updated_by: None,
        lead_agent_id: Some(specialist.clone()),
    };
    let snapshot = Arc::new(crate::services::scopes::ScopeSnapshot {
        metas: BTreeMap::from([(room, meta)]),
        ..crate::services::scopes::ScopeSnapshot::default()
    });
    let first = append_owner_msg(&db, room, "Check status", now).await;
    let turn_with_snapshot = Turn {
        lane: ExecutionLaneKey::Channel {
            scope_id: room,
            agent_id: specialist.clone(),
        },
        is_guest: true,
        scope_snapshot: Some(snapshot),
        ..owner_turn(room, first, "Check status")
    };
    service
        .respond(turn_with_snapshot, LiveSink::new(live.clone(), room))
        .await
        .unwrap();

    assert_eq!(
        *recorder.calls.lock().unwrap(),
        vec![(room, Some(specialist.clone()), true)]
    );
    let open_body = runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|(m, p, _)| m == "POST" && p == "/sessions")
        .and_then(|(_, _, b)| b.clone())
        .unwrap();
    assert_eq!(open_body["system"], "prompt:lead:guest=true");
    let first_tok = open_body["token"].as_str().unwrap();
    let first_grant = service
        .parts
        .execution_tokens
        .resolve(first_tok, EndpointKind::Hut)
        .unwrap();
    assert_eq!(first_grant.grant.identity.actor_agent_id, specialist);
    assert_eq!(first_grant.grant.identity.space_id, custom_space.id);
    assert!(first_grant.grant.identity.is_guest);

    // Fallback when scope_snapshot is absent reads the room's actual Space from storage.
    let second = append_owner_msg(&db, room, "Second check", now).await;
    let turn_without_snapshot = Turn {
        lane: ExecutionLaneKey::Channel {
            scope_id: room,
            agent_id: specialist.clone(),
        },
        is_guest: false,
        scope_snapshot: None,
        fresh_session: true,
        ..owner_turn(room, second, "Second check")
    };
    service
        .respond(turn_without_snapshot, LiveSink::new(live, room))
        .await
        .unwrap();
    let calls = runner.calls.lock().unwrap().clone();
    let second_open = calls
        .iter()
        .filter(|(m, p, _)| m == "POST" && p == "/sessions")
        .nth(1)
        .and_then(|(_, _, b)| b.clone())
        .unwrap();
    assert_eq!(second_open["system"], "prompt:lead:guest=false");
    assert_eq!(
        *recorder.calls.lock().unwrap(),
        vec![
            (room, Some(specialist.clone()), true),
            (room, Some(specialist.clone()), false),
        ]
    );
    let second_tok = second_open["token"].as_str().unwrap();
    let second_grant = service
        .parts
        .execution_tokens
        .resolve(second_tok, EndpointKind::Hut)
        .unwrap();
    assert_eq!(second_grant.grant.identity.actor_agent_id, specialist);
    assert_eq!(second_grant.grant.identity.space_id, custom_space.id);
    assert!(!second_grant.grant.identity.is_guest);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies legacy main reuse, consecutive reuse, and fresh sessions on agent switches"
)]
async fn switching_room_agent_discards_kept_hut_session_while_same_agent_reuses() {
    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (service, _targets, room, live) = setup_huts(&db, runner.clone(), clock).await;
    let recorder = Arc::new(RecordingPromptAssistant::default());
    let assistant_trait: Arc<dyn Assistant> = recorder.clone();
    service.use_assistant(Arc::downgrade(&assistant_trait));

    // Seed a legacy main session where `kept.agent` is None.
    db.settings()
        .set(
            &kept_key(room),
            &crate::services::claude::KeptSession {
                huts: BTreeMap::from([("workstation".to_owned(), "sess-demo-1".to_owned())]),
                agent: None,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let count_calls = |method: &str, path: &str| -> usize {
        runner
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, p, _)| m == method && p == path)
            .count()
    };

    // Legacy `main` session with `kept.agent: None` is reused and backfills `kept.agent`.
    let m1 = append_owner_msg(&db, room, "Main 1", now).await;
    service
        .respond(
            owner_turn(room, m1, "Main 1"),
            LiveSink::new(live.clone(), room),
        )
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions"), 0);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 1);
    assert!(recorder.calls.lock().unwrap().is_empty());
    let kept = db.settings().get(&kept_key(room)).await.unwrap().unwrap();
    assert_eq!(kept.agent.as_deref(), Some("main"));

    // Consecutive `main` turn keeps reusing the session.
    let m2 = append_owner_msg(&db, room, "Main 2", now).await;
    service
        .respond(
            owner_turn(room, m2, "Main 2"),
            LiveSink::new(live.clone(), room),
        )
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions"), 0);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 2);
    assert!(recorder.calls.lock().unwrap().is_empty());

    // Switching `main` -> `lead` discards kept hut session and opens fresh with lead's prompt.
    let lead = AgentId::parse("lead").unwrap();
    let m3 = append_owner_msg(&db, room, "Lead 1", now).await;
    let lead_turn_1 = Turn {
        lane: crate::services::agent_turns::direct_dm_lane(room, lead.clone()),
        ..owner_turn(room, m3, "Lead 1")
    };
    service
        .respond(lead_turn_1, LiveSink::new(live.clone(), room))
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions"), 1);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 2);
    let first_open = runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|(m, p, _)| m == "POST" && p == "/sessions")
        .and_then(|(_, _, b)| b.clone())
        .unwrap();
    assert_eq!(first_open["system"], "prompt:lead:guest=false");
    let kept = db.settings().get(&kept_key(room)).await.unwrap().unwrap();
    assert_eq!(kept.agent.as_deref(), Some("lead"));

    // Consecutive `lead` turn reuses `lead`'s session.
    let m4 = append_owner_msg(&db, room, "Lead 2", now).await;
    let lead_turn_2 = Turn {
        lane: crate::services::agent_turns::direct_dm_lane(room, lead.clone()),
        ..owner_turn(room, m4, "Lead 2")
    };
    service
        .respond(lead_turn_2, LiveSink::new(live.clone(), room))
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions"), 1);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 3);
    assert_eq!(recorder.calls.lock().unwrap().len(), 1);

    // Switching `lead` -> `peer` discards `lead`'s session and opens fresh with peer's prompt.
    let peer = AgentId::parse("peer").unwrap();
    let m5 = append_owner_msg(&db, room, "Peer 1", now).await;
    let peer_turn = Turn {
        lane: crate::services::agent_turns::direct_dm_lane(room, peer.clone()),
        ..owner_turn(room, m5, "Peer 1")
    };
    service
        .respond(peer_turn, LiveSink::new(live, room))
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions"), 2);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 3);
    let second_open = runner
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, p, _)| m == "POST" && p == "/sessions")
        .nth(1)
        .and_then(|(_, _, b)| b.clone())
        .unwrap();
    assert_eq!(second_open["system"], "prompt:peer:guest=false");
    let kept = db.settings().get(&kept_key(room)).await.unwrap().unwrap();
    assert_eq!(kept.agent.as_deref(), Some("peer"));
    assert_eq!(
        *recorder.calls.lock().unwrap(),
        vec![(room, Some(lead), false), (room, Some(peer), false),]
    );
}

#[derive(Debug)]
struct UnusedCliSpawner;

impl crate::services::claude::CliSpawner for UnusedCliSpawner {
    fn spawn(
        &self,
        launch: &crate::services::claude::Launch,
    ) -> Result<crate::services::claude::CliPipes, crate::services::claude::SpawnError> {
        Err(crate::services::claude::SpawnError {
            program: launch.program.display().to_string(),
            source: std::io::Error::other("unused in hut prompt refresh test"),
        })
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies pre-upgrade reopen with handover history, steady-state reuse, and config-change reopen"
)]
async fn warm_specialist_hut_session_reopens_with_handover_on_prompt_fingerprint_change() {
    use crate::services::claude::{AgentRooms, ClaudeAssistant, ClaudeConfig, SPECIALIST_CORE};
    use opensecond_core::agents::{Agent, AgentPrincipalKind};

    let dir = tempfile::tempdir().unwrap();
    let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let now = Timestamp::from_second(1_770_000_000).unwrap();
    let clock = Arc::new(MutableClock(Mutex::new(now)));
    let runner = Arc::new(FakeHutRunner::new(false));
    let (service, _targets, room, live) = setup_huts(&db, runner.clone(), clock.clone()).await;

    let specialist = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("lead").unwrap(),
                name: "Release Lead".to_owned(),
                principal: "owner".to_owned(),
                principal_kind: AgentPrincipalKind::InternalSpecialist,
                persona: Some("Reviews rollout readiness.".to_owned()),
                max_concurrent_threads: 6,
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();

    let real_assistant = Arc::new(
        ClaudeAssistant::new(
            ClaudeConfig {
                command: std::path::PathBuf::from("agent-cli"),
                args: Vec::new(),
                model: None,
                workdir: None,
                permission_mode: None,
                accounts: Vec::new(),
                mcp_url: format!("http://127.0.0.1:8080{}", opensecond_api::paths::MCP_ROOM),
                prompt: None,
                max_sessions: 4,
                task_plans: false,
            },
            Arc::new(UnusedCliSpawner),
            db.settings(),
            db.rooms(),
            clock,
        )
        .with_agents(AgentRooms::new(
            db.agents(),
            dir.path().join("secrets"),
            dir.path().to_path_buf(),
        )),
    );
    let assistant_trait: Arc<dyn Assistant> = real_assistant.clone();
    service.use_assistant(Arc::downgrade(&assistant_trait));

    // Seed earlier conversation history and a warm pre-upgrade hut session without a prompt hash.
    append_owner_msg(&db, room, "Earlier user question", now).await;
    db.messages()
        .append_attributed(
            NewMessage {
                room,
                author: Author::Assistant,
                text: "Earlier lead answer".to_owned(),
                reply_to: None,
            },
            Some(&specialist.id),
            1,
            None,
            now,
        )
        .await
        .unwrap();
    db.settings()
        .set(
            &kept_key(room),
            &crate::services::claude::KeptSession {
                agent: Some("lead".to_owned()),
                huts: BTreeMap::from([("workstation".to_owned(), "sess-demo-1".to_owned())]),
                hut_prompt_hashes: BTreeMap::new(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let count_calls = |method: &str, path: &str| -> usize {
        runner
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, p, _)| m == method && p == path)
            .count()
    };
    let open_bodies = || -> Vec<Value> {
        runner
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, p, _)| m == "POST" && p == "/sessions")
            .filter_map(|(_, _, b)| b.clone())
            .collect()
    };

    // Turn 1: missing prompt hash triggers stop + fresh open with dispatcher prompt & handover history.
    let m1 = append_owner_msg(&db, room, "Current question", now).await;
    let t1 = Turn {
        lane: crate::services::agent_turns::direct_dm_lane(room, specialist.id.clone()),
        ..owner_turn(room, m1, "Current question")
    };
    service
        .respond(t1, LiveSink::new(live.clone(), room))
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/stop"), 1);
    assert_eq!(count_calls("POST", "/sessions"), 1);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 0);
    let opens = open_bodies();
    let sys1 = opens[0]["system"].as_str().unwrap();
    assert!(sys1.contains("Lead Agent = Fast Dispatcher"), "{sys1}");
    assert!(sys1.contains("up to 6 concurrent threads"), "{sys1}");
    assert!(sys1.contains(SPECIALIST_CORE), "{sys1}");
    let prompt1 = opens[0]["prompt"].as_str().unwrap();
    assert!(prompt1.contains("Earlier user question"), "{prompt1}");
    assert!(prompt1.contains("Earlier lead answer"), "{prompt1}");
    assert!(prompt1.contains("Current question"), "{prompt1}");
    let kept1 = db.settings().get(&kept_key(room)).await.unwrap().unwrap();
    let fp1 = kept1
        .hut_prompt_hashes
        .get("workstation")
        .cloned()
        .expect("stored prompt hash after open");

    // Turn 2: unchanged prompt reuses the warm session without reopening or stopping.
    let m2 = append_owner_msg(&db, room, "Follow-up", now).await;
    let t2 = Turn {
        lane: crate::services::agent_turns::direct_dm_lane(room, specialist.id.clone()),
        ..owner_turn(room, m2, "Follow-up")
    };
    service
        .respond(t2, LiveSink::new(live.clone(), room))
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/stop"), 1);
    assert_eq!(count_calls("POST", "/sessions"), 1);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 1);

    // Turn 3: changing max_concurrent_threads invalidates the hash and reopens with the updated prompt.
    let mut changed = specialist.clone();
    changed.max_concurrent_threads = 10;
    db.agents().update(&changed, now).await.unwrap();
    let m3 = append_owner_msg(&db, room, "After update", now).await;
    let t3 = Turn {
        lane: crate::services::agent_turns::direct_dm_lane(room, specialist.id.clone()),
        ..owner_turn(room, m3, "After update")
    };
    service
        .respond(t3, LiveSink::new(live, room))
        .await
        .unwrap();
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/stop"), 2);
    assert_eq!(count_calls("POST", "/sessions"), 2);
    assert_eq!(count_calls("POST", "/sessions/sess-demo-1/send"), 1);
    let opens = open_bodies();
    let sys2 = opens[1]["system"].as_str().unwrap();
    assert!(sys2.contains("up to 10 concurrent threads"), "{sys2}");
    let prompt2 = opens[1]["prompt"].as_str().unwrap();
    assert!(prompt2.contains("Follow-up"), "{prompt2}");
    assert!(prompt2.contains("After update"), "{prompt2}");
    let kept2 = db.settings().get(&kept_key(room)).await.unwrap().unwrap();
    let fp2 = kept2
        .hut_prompt_hashes
        .get("workstation")
        .cloned()
        .expect("updated prompt hash after reopen");
    assert_ne!(fp1, fp2);
}
