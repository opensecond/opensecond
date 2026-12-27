//! Message queueing and configurable queue-vs-interrupt behavior across `/api/talk`,
//! `/api/state`, `/api/live`, and `/api/settings`.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests assert loudly on unexpected state"
)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use opensecond_api::live::{LiveTurnEnd, TurnEndReason};
use opensecond_api::paths;
use opensecond_api::settings::SettingsReply;
use opensecond_api::state::State;
use opensecond_api::talk::BusySendMode;
use opensecond_core::session::Session;
use opensecond_core::{MessageId, RoomId};
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::json;
use tokio::sync::Notify;

use crate::common::{Call, TestApp};

#[derive(Debug, thiserror::Error)]
#[error("scripted interrupt error")]
struct InterruptedFailure;

#[derive(Clone, Copy, Debug)]
enum OnInterrupt {
    ReturnNone,
    ReturnError,
}

#[derive(Debug)]
struct ScriptedTurn {
    hold: bool,
    fail_on_interrupt: bool,
    reply: Option<String>,
}

#[derive(Debug, Default)]
struct QueueAgentState {
    started: Vec<(MessageId, String)>,
    holds: VecDeque<Arc<Notify>>,
    fail_next_interrupt: bool,
    interrupt_behavior: HashMap<MessageId, OnInterrupt>,
    gates: HashMap<MessageId, Arc<Notify>>,
    replies: HashMap<String, Option<String>>,
    hold_all: bool,
}

#[derive(Debug, Default)]
struct QueueAssistant {
    state: Mutex<QueueAgentState>,
    turn_started: Notify,
}

impl QueueAssistant {
    fn hold_all(&self, hold: bool) {
        self.state.lock().unwrap().hold_all = hold;
    }

    fn set_reply(&self, user_text: &str, reply: Option<&str>) {
        self.state
            .lock()
            .unwrap()
            .replies
            .insert(user_text.to_owned(), reply.map(str::to_owned));
    }

    fn fail_next_interrupt(&self) {
        self.state.lock().unwrap().fail_next_interrupt = true;
    }

    async fn wait_started_count(&self, count: usize) -> Vec<(MessageId, String)> {
        loop {
            let notified = self.turn_started.notified();
            {
                let guard = self.state.lock().unwrap();
                if guard.started.len() >= count {
                    return guard.started.clone();
                }
            }
            tokio::time::timeout(Duration::from_secs(5), notified)
                .await
                .expect("expected assistant turn to start within 5s");
        }
    }

    fn release_next(&self) {
        let notify = self.state.lock().unwrap().holds.pop_front();
        if let Some(gate) = notify {
            gate.notify_waiters();
        }
    }

    fn release_all(&self) {
        let mut guard = self.state.lock().unwrap();
        guard.hold_all = false;
        while let Some(gate) = guard.holds.pop_front() {
            gate.notify_waiters();
        }
    }
}

impl Assistant for QueueAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            let (gate, behavior, reply) = {
                let mut guard = self.state.lock().unwrap();
                guard.started.push((turn.said.id, turn.said.text.clone()));
                let fail = if guard.fail_next_interrupt {
                    guard.fail_next_interrupt = false;
                    OnInterrupt::ReturnError
                } else {
                    OnInterrupt::ReturnNone
                };
                let cfg = ScriptedTurn {
                    hold: guard.hold_all,
                    fail_on_interrupt: matches!(fail, OnInterrupt::ReturnError),
                    reply: guard
                        .replies
                        .get(&turn.said.text)
                        .cloned()
                        .unwrap_or_else(|| Some(format!("Reply: {}", turn.said.text))),
                };
                let gate = if cfg.hold {
                    let g = Arc::new(Notify::new());
                    guard.holds.push_back(Arc::clone(&g));
                    guard.gates.insert(turn.said.id, Arc::clone(&g));
                    Some(g)
                } else {
                    None
                };
                if cfg.fail_on_interrupt {
                    guard
                        .interrupt_behavior
                        .insert(turn.said.id, OnInterrupt::ReturnError);
                }
                (gate, fail, cfg.reply)
            };
            self.turn_started.notify_waiters();
            live.doing("Working");
            if let Some(gate) = gate {
                tokio::select! {
                    biased;
                    () = turn.interrupt.cancelled() => {
                        return match behavior {
                            OnInterrupt::ReturnNone => Ok(None),
                            OnInterrupt::ReturnError => Err(AssistantError::new(InterruptedFailure)),
                        };
                    }
                    () = gate.notified() => {}
                }
            }
            if turn.interrupt.is_cancelled() {
                return match behavior {
                    OnInterrupt::ReturnNone => Ok(None),
                    OnInterrupt::ReturnError => Err(AssistantError::new(InterruptedFailure)),
                };
            }
            Ok(reply)
        })
    }
}

struct LiveReader {
    body: Body,
    buffer: String,
}

impl LiveReader {
    async fn open(app: &TestApp, session: &Session) -> Self {
        let response = app
            .send(Call::get("/api/live?room=1&v=3").token(session).request())
            .await;
        assert_eq!(response.status(), 200);
        Self {
            body: response.into_body(),
            buffer: String::new(),
        }
    }

    /// The data of the next event named `name`, skipping the others.
    async fn next_named(&mut self, name: &str) -> serde_json::Value {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let mut event_name = None;
                let mut data = Vec::new();
                for line in block.lines() {
                    if let Some(found) = line.strip_prefix("event: ") {
                        event_name = Some(found.to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data.push(d);
                    }
                }
                if event_name.as_deref() == Some(name) {
                    return serde_json::from_str(&data.join("\n")).unwrap();
                }
                continue;
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), self.body.frame())
                .await
                .expect("live event within 5s")
                .expect("live stream open")
                .expect("live frame");
            if let Ok(chunk) = frame.into_data() {
                self.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    }

    async fn next_turn_end(&mut self) -> Option<LiveTurnEnd> {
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
                if event_name.as_deref() == Some("turn_end") {
                    let json = data.join("\n");
                    return Some(
                        serde_json::from_str(&json)
                            .unwrap_or_else(|e| panic!("invalid LiveTurnEnd ({e}): {json}")),
                    );
                }
                return None;
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), self.body.frame())
                .await
                .expect("live event within 5s")
                .expect("live stream open")
                .expect("live frame");
            if let Ok(chunk) = frame.into_data() {
                self.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    }
}

async fn post_talk(app: &TestApp, session: &Session, text: &str, mode: Option<BusySendMode>) {
    let mut body = json!({ "text": text, "room": 1 });
    if let Some(mode) = mode {
        body["mode"] = serde_json::to_value(mode).unwrap();
    }
    let ans = app
        .call(Call::post(paths::TALK).token(session).json(&body))
        .await;
    assert_eq!(ans.status, 200, "{}", ans.text);
}

async fn get_state_with_etag(app: &TestApp, session: &Session) -> (State, String) {
    let response = app
        .send(Call::get("/api/state?room=1").token(session).request())
        .await;
    assert_eq!(response.status(), 200);
    let etag = response.headers()["etag"].to_str().unwrap().to_owned();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let state: State = serde_json::from_slice(&bytes).unwrap();
    (state, etag)
}

#[tokio::test]
async fn queue_mode_preserves_fifo_updates_state_and_etag_and_clears_on_start() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;

    post_talk(&app, &session, "First", None).await;
    let started = agent.wait_started_count(1).await;
    assert_eq!(started.len(), 1);

    let (s1, etag1) = get_state_with_etag(&app, &session).await;
    assert!(s1.busy);
    assert_eq!(s1.busy_send_mode, Some(BusySendMode::Queue));
    assert_eq!(s1.queued, Vec::new());

    post_talk(&app, &session, "Second\nwith line", None).await;
    let if_none_match = app
        .send(
            Call::get("/api/state?room=1")
                .token(&session)
                .header("if-none-match", &etag1)
                .request(),
        )
        .await;
    assert_eq!(
        if_none_match.status(),
        200,
        "queueing a message must invalidate /api/state ETag"
    );
    let (s2, etag2) = get_state_with_etag(&app, &session).await;
    assert_ne!(etag1, etag2);
    assert_eq!(s2.queued.len(), 1);
    assert_eq!(s2.queued[0].text, "Second with line");

    post_talk(&app, &session, "Third", None).await;
    let (s3, etag3) = get_state_with_etag(&app, &session).await;
    assert_ne!(etag2, etag3);
    assert_eq!(s3.queued.len(), 2);
    assert_eq!(
        s3.queued
            .iter()
            .map(|q| q.text.as_str())
            .collect::<Vec<_>>(),
        ["Second with line", "Third"]
    );

    // Releasing Turn 1 starts Turn 2 and immediately drops Second from `state.queued`.
    agent.release_next();
    agent.wait_started_count(2).await;
    let (s4, etag4) = get_state_with_etag(&app, &session).await;
    assert_ne!(etag3, etag4);
    assert_eq!(
        s4.queued
            .iter()
            .map(|q| q.text.as_str())
            .collect::<Vec<_>>(),
        ["Third"]
    );

    agent.release_all();
    app.settle().await;

    let (s5, _) = get_state_with_etag(&app, &session).await;
    assert!(!s5.busy);
    assert_eq!(s5.queued, Vec::new());

    let executed: Vec<String> = agent
        .state
        .lock()
        .unwrap()
        .started
        .iter()
        .map(|(_, text)| text.clone())
        .collect();
    assert_eq!(executed, ["First", "Second\nwith line", "Third"]);
}

#[tokio::test]
async fn a_queued_message_of_quote_comments_alone_shows_them_in_the_tray_then_its_bubble() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;

    post_talk(&app, &session, "Ship on Friday, then write the docs", None).await;
    agent.wait_started_count(1).await;
    let (busy, _) = get_state_with_etag(&app, &session).await;
    let first = busy.chat.iter().rev().find(|line| line.mine).unwrap().id;

    let body = json!({
        "text": "",
        "room": 1,
        "quotes": [
            { "messageId": first, "excerpt": "Ship on Friday", "comment": "  why not\nThursday?  " },
            { "messageId": first, "excerpt": "write the docs" },
            { "messageId": first, "comment": "and who reviews?" },
        ],
    });
    let ans = app
        .call(Call::post(paths::TALK).token(&session).json(&body))
        .await;
    assert_eq!(ans.status, 200, "{}", ans.text);

    let (queued, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(
        queued
            .queued
            .iter()
            .map(|q| (q.text.as_str(), q.full_text.as_str()))
            .collect::<Vec<_>>(),
        [("why not Thursday? \u{b7} and who reviews?", "")]
    );
    assert_eq!(
        queued.chat.iter().filter(|line| line.mine).count(),
        1,
        "the queued message is only in the tray until its turn starts"
    );

    agent.release_next();
    agent.wait_started_count(2).await;
    let (started, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(started.queued, Vec::new());
    let sent = started.chat.iter().rev().find(|line| line.mine).unwrap();
    assert_eq!(sent.text, "");
    assert_eq!(
        sent.quotes
            .iter()
            .map(|q| (q.text.as_str(), q.comment.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("Ship on Friday", Some("why not\nThursday?")),
            ("write the docs", None),
            (
                "Ship on Friday, then write the docs",
                Some("and who reviews?")
            ),
        ]
    );

    agent.release_all();
    app.settle().await;
}

#[tokio::test]
async fn interrupt_mode_persists_cancels_cleanly_without_stopped_noise_and_supports_override() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;

    let updated: SettingsReply = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "busySendMode": "interrupt" })),
        )
        .await
        .read_as();
    assert_eq!(updated.state.busy_send_mode, Some(BusySendMode::Interrupt));

    // Restart server over the same DB and confirm `busySendMode` persists without migrations.
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = app
        .restart_with_agent({
            let agent = Arc::clone(&agent);
            move |_, _| agent
        })
        .await;
    let (restarted_state, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(
        restarted_state.busy_send_mode,
        Some(BusySendMode::Interrupt)
    );

    let mut live = LiveReader::open(&app, &session).await;
    post_talk(&app, &session, "Slow 1", None).await;
    agent.wait_started_count(1).await;

    // Interrupt while Slow 1 returns Ok(None).
    agent.hold_all(false);
    agent.set_reply("Urgent 2", Some("Done urgently"));
    post_talk(&app, &session, "Urgent 2", None).await;
    app.settle().await;

    let mut saw_stopped = false;
    for _ in 0..25 {
        if let Some(end) = live.next_turn_end().await
            && end.reason == TurnEndReason::Stopped
        {
            saw_stopped = true;
            break;
        }
    }
    assert!(saw_stopped, "interrupted turn should end with Stopped");

    // Also test when the interrupted assistant returns Err(AssistantError).
    agent.hold_all(true);
    agent.fail_next_interrupt();
    post_talk(&app, &session, "Slow 3", None).await;
    agent.wait_started_count(3).await;
    agent.hold_all(false);
    post_talk(&app, &session, "Urgent 4", None).await;
    app.settle().await;

    let (state_after_interrupt, _) = get_state_with_etag(&app, &session).await;
    assert!(
        state_after_interrupt
            .chat
            .iter()
            .all(|m| !m.event && m.text != "Stopped." && !m.text.contains("Something went wrong")),
        "clean interrupt must not append Stopped. or failure event lines: {:?}",
        state_after_interrupt.chat
    );
    assert!(
        state_after_interrupt
            .chat
            .iter()
            .any(|m| !m.mine && m.text == "Done urgently")
    );

    // Switch back to queue mode and verify per-request `mode: "interrupt"` override still interrupts.
    let reset: SettingsReply = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "busySendMode": "queue" })),
        )
        .await
        .read_as();
    assert_eq!(reset.state.busy_send_mode, Some(BusySendMode::Queue));

    agent.hold_all(true);
    post_talk(&app, &session, "Slow 5", None).await;
    agent.wait_started_count(5).await;
    agent.hold_all(false);
    agent.set_reply("Override 6", Some("Override reply"));
    post_talk(&app, &session, "Override 6", Some(BusySendMode::Interrupt)).await;
    app.settle().await;

    let (final_state, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(final_state.busy_send_mode, Some(BusySendMode::Queue));
    assert!(
        final_state
            .chat
            .iter()
            .any(|m| !m.mine && m.text == "Override reply")
    );
    assert!(final_state.chat.iter().all(|m| m.text != "Stopped."));
}

#[tokio::test]
async fn queue_cancel_drops_the_message_leaving_nothing_in_the_chat_and_never_runs_or_replays() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;

    post_talk(&app, &session, "Turn 1", None).await;
    agent.wait_started_count(1).await;

    post_talk(&app, &session, "Drop me", None).await;
    post_talk(&app, &session, "Keep me", None).await;
    let (queued_state, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(queued_state.queued.len(), 2);
    let drop_id = queued_state.queued[0].id;
    let keep_id = queued_state.queued[1].id;

    let cancel_reply: SettingsReply = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "queueCancel": { "room": 1, "message": drop_id.get() } })),
        )
        .await
        .read_as();
    assert_eq!(cancel_reply.state.queued.len(), 1);
    assert_eq!(cancel_reply.state.queued[0].id, keep_id);
    assert!(
        cancel_reply.state.chat.iter().all(|m| m.text != "Drop me"),
        "a cancelled message leaves no bubble"
    );

    agent.release_all();
    app.settle().await;

    let executed: Vec<String> = agent
        .state
        .lock()
        .unwrap()
        .started
        .iter()
        .map(|(_, text)| text.clone())
        .collect();
    assert_eq!(executed, ["Turn 1", "Keep me"]);
    let (done, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(
        texts(&done),
        ["Turn 1", "Reply: Turn 1", "Keep me", "Reply: Keep me"]
    );

    // A restart never brings the cancelled message back.
    let replay_agent = Arc::new(QueueAssistant::default());
    let restarted = app
        .restart_with_agent({
            let replay_agent = Arc::clone(&replay_agent);
            move |_, _| replay_agent
        })
        .await;
    assert_eq!(restarted.state.talk().replay().await.unwrap(), 0);
    assert_eq!(restarted.state.talk().resume_held().await.unwrap(), 0);
    restarted.settle().await;
    assert_eq!(replay_agent.state.lock().unwrap().started, Vec::new());
}

#[tokio::test]
async fn a_queued_message_joins_the_chat_after_the_reply_it_waited_for() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;
    let mut live = LiveReader::open(&app, &session).await;

    post_talk(&app, &session, "First", None).await;
    agent.wait_started_count(1).await;
    post_talk(&app, &session, "Second", None).await;

    let queue = live.next_named("queue").await;
    assert_eq!(queue["queued"][0]["text"], "Second");
    assert_eq!(queue["queued"][0]["fullText"], "Second");
    let (waiting, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(
        texts(&waiting),
        ["First"],
        "only in the tray while it waits"
    );
    assert_eq!(waiting.queued.len(), 1);

    agent.release_all();
    app.settle().await;
    let (done, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(
        texts(&done),
        ["First", "Reply: First", "Second", "Reply: Second"]
    );
    let ids: Vec<i64> = done.chat.iter().map(|m| m.id.get()).collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");
    assert_eq!(done.queued, Vec::new());
}

#[tokio::test]
async fn queue_edit_changes_the_whole_text_and_keeps_its_quotes_and_files() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;

    post_talk(&app, &session, "Plan the launch", None).await;
    agent.wait_started_count(1).await;
    let (busy, _) = get_state_with_etag(&app, &session).await;
    let first = busy.chat.iter().rev().find(|line| line.mine).unwrap().id;
    let file = upload(&app, &session, "notes.png", "PNG bytes").await;
    let body = json!({
        "text": "short",
        "room": 1,
        "files": [file],
        "quotes": [{ "messageId": first, "excerpt": "the launch", "comment": "which week?" }],
    });
    let ans = app
        .call(Call::post(paths::TALK).token(&session).json(&body))
        .await;
    assert_eq!(ans.status, 200, "{}", ans.text);
    let (queued, _) = get_state_with_etag(&app, &session).await;
    let id = queued.queued[0].id;

    let mut live = LiveReader::open(&app, &session).await;
    let long = format!(
        "Also: {}",
        "check every step of the launch plan. ".repeat(8)
    );
    let edited: SettingsReply = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "queueEdit": { "room": 1, "message": id.get(), "text": long } })),
        )
        .await
        .read_as();
    let item = &edited.state.queued[0];
    assert_eq!(item.id, id);
    assert_eq!(item.full_text, long, "the whole text, never cut");
    assert!(item.text.chars().count() <= 141, "{}", item.text);
    assert!(item.text.starts_with("Also: check every step"));
    let queue = live.next_named("queue").await;
    assert_eq!(queue["queued"][0]["fullText"], long.as_str());
    assert_eq!(texts(&edited.state), ["Plan the launch"]);

    agent.release_all();
    app.settle().await;
    let (done, _) = get_state_with_etag(&app, &session).await;
    let sent = done.chat.iter().rev().find(|line| line.mine).unwrap();
    assert_eq!(sent.text, long);
    assert_eq!(sent.files.len(), 1);
    assert_eq!(sent.files[0].name, "notes.png");
    assert_eq!(
        sent.quotes
            .iter()
            .map(|q| (q.text.as_str(), q.comment.as_deref()))
            .collect::<Vec<_>>(),
        [("the launch", Some("which week?"))]
    );
    let started = agent.state.lock().unwrap().started.clone();
    assert_eq!(started[1].1, long, "the assistant reads the edited text");

    // Once its turn has started it is no longer queued: an edit is refused.
    let late = app
        .call(
            Call::post(paths::SETTINGS).token(&session).json(
                &json!({ "queueEdit": { "room": 1, "message": id.get(), "text": "too late" } }),
            ),
        )
        .await;
    assert_eq!(late.status, 400, "{}", late.text);
}

#[tokio::test]
async fn queue_edit_refuses_to_blank_a_message_of_text_alone() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;
    post_talk(&app, &session, "Busy", None).await;
    agent.wait_started_count(1).await;
    post_talk(&app, &session, "Keep my words", None).await;
    let (queued, _) = get_state_with_etag(&app, &session).await;
    let id = queued.queued[0].id;
    let blank = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "queueEdit": { "room": 1, "message": id.get(), "text": "  " } })),
        )
        .await;
    assert_eq!(blank.status, 400, "{}", blank.text);
    let (still, _) = get_state_with_etag(&app, &session).await;
    assert_eq!(still.queued[0].full_text, "Keep my words");
    agent.release_all();
    app.settle().await;
}

#[tokio::test]
async fn a_queued_message_survives_a_restart_and_is_answered_after_it() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;
    post_talk(&app, &session, "Running", None).await;
    agent.wait_started_count(1).await;
    post_talk(&app, &session, "Waiting", None).await;
    let talk = app.state.talk();
    talk.drain();
    agent.release_all();
    assert!(talk.drained(Duration::from_secs(5)).await);

    let after = Arc::new(QueueAssistant::default());
    let restarted = app
        .restart_with_agent({
            let after = Arc::clone(&after);
            move |_, _| after
        })
        .await;
    let session = restarted.sign_in().await;
    assert_eq!(restarted.state.talk().resume_held().await.unwrap(), 1);
    restarted.settle().await;
    let (done, _) = get_state_with_etag(&restarted, &session).await;
    assert_eq!(
        texts(&done),
        ["Running", "Reply: Running", "Waiting", "Reply: Waiting"]
    );
    assert_eq!(done.queued, Vec::new());
}

/// The chat's texts, oldest first.
fn texts(state: &State) -> Vec<&str> {
    state.chat.iter().map(|m| m.text.as_str()).collect()
}

/// Stores `body` as `name` with `POST /api/uploads`: the file to send back with a message.
async fn upload(
    app: &TestApp,
    session: &Session,
    name: &str,
    body: &str,
) -> opensecond_api::chat::ChatFile {
    let query = opensecond_api::uploads::UploadQuery::new(name).to_query();
    let request = axum::http::Request::post(format!("/api/uploads?{query}"))
        .header("content-type", "application/octet-stream")
        .header("content-length", body.len())
        .header(
            "authorization",
            format!("Bearer {}", session.tokens.access.as_str()),
        )
        .body(Body::from(body.to_owned()))
        .unwrap();
    let response = app.send(request).await;
    assert_eq!(response.status(), 200);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice::<opensecond_api::uploads::UploadReply>(&bytes)
        .unwrap()
        .file
}

#[tokio::test]
async fn queue_run_now_interrupts_active_turn_and_runs_selected_message_next() {
    let agent = Arc::new(QueueAssistant::default());
    agent.hold_all(true);
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let session = app.sign_in().await;

    post_talk(&app, &session, "Active 1", None).await;
    agent.wait_started_count(1).await;

    post_talk(&app, &session, "Queued 2", None).await;
    post_talk(&app, &session, "Urgent 3", None).await;
    let (queued_state, _) = get_state_with_etag(&app, &session).await;
    let urgent_id = queued_state.queued[1].id;

    // Release subsequent turns once Active 1 stops so Urgent 3 and Queued 2 complete.
    agent.hold_all(false);
    let run_now_reply = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "queueRunNow": { "room": 1, "message": urgent_id.get() } })),
        )
        .await;
    assert_eq!(run_now_reply.status, 200, "{}", run_now_reply.text);

    app.settle().await;

    let executed: Vec<String> = agent
        .state
        .lock()
        .unwrap()
        .started
        .iter()
        .map(|(_, text)| text.clone())
        .collect();
    assert_eq!(executed, ["Active 1", "Urgent 3", "Queued 2"]);

    let (state, _) = get_state_with_etag(&app, &session).await;
    assert!(
        state.chat.iter().all(|m| m.text != "Stopped."),
        "Run now should cleanly interrupt without appending Stopped."
    );
    assert_eq!(state.queued, Vec::new());

    // Invalid payloads are refused cleanly with 400.
    let bad_mode = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "busySendMode": "invalid" })),
        )
        .await;
    assert_eq!(bad_mode.status, 400);

    let bad_target = app
        .call(
            Call::post(paths::SETTINGS)
                .token(&session)
                .json(&json!({ "queueCancel": { "room": 0, "message": 1 } })),
        )
        .await;
    assert_eq!(bad_target.status, 400);

    let _ = RoomId::MAIN;
}

#[derive(Debug, Default)]
struct DualLaneAssistant {
    turns: Mutex<Vec<(bool, opensecond_core::execution::ExecutionLaneKey, String)>>,
    event_gate: Arc<Notify>,
    user_gate: Arc<Notify>,
    started: Notify,
}

impl DualLaneAssistant {
    async fn wait_started(&self, expected: usize) {
        loop {
            let notified = self.started.notified();
            if self.turns.lock().unwrap().len() >= expected {
                return;
            }
            tokio::time::timeout(Duration::from_secs(5), notified)
                .await
                .expect("expected turn to start within 5s");
        }
    }
}

impl Assistant for DualLaneAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        let is_event = turn.is_event;
        let lane = turn.lane.clone();
        let text = turn.said.text.clone();
        let gate = if is_event {
            Arc::clone(&self.event_gate)
        } else {
            Arc::clone(&self.user_gate)
        };
        let label = if is_event {
            "Checking background event"
        } else {
            "Answering owner"
        };
        Box::pin(async move {
            self.turns
                .lock()
                .unwrap()
                .push((is_event, lane, text.clone()));
            self.started.notify_waiters();
            live.doing(label);
            gate.notified().await;
            Ok(Some(format!("Reply({is_event}): {text}")))
        })
    }
}

#[tokio::test]
async fn background_event_turn_does_not_queue_interactive_user_message_and_uses_isolated_lane() {
    use opensecond_core::agents::AgentId;
    use opensecond_core::execution::ExecutionLaneKey;
    use opensecond_server::services::talk::Said;

    let agent = Arc::new(DualLaneAssistant::default());
    let app = TestApp::with_agent({
        let agent = Arc::clone(&agent);
        move |_, _| agent
    })
    .await;
    let talk = app.state.talk();

    // Start a long-running background Event: turn in Main.
    talk.post(RoomId::MAIN, "check-in: morning scan".to_owned())
        .await
        .unwrap();
    agent.wait_started(1).await;
    assert!(talk.busy(RoomId::MAIN), "busy is true during event turn");

    // While the background Event: turn is held, an interactive user message must NOT be queued.
    let said = talk
        .talk(RoomId::MAIN, "Quick owner question".to_owned(), None)
        .await
        .unwrap();
    assert!(
        matches!(said, Said::Posted(_)),
        "owner turn must start immediately rather than queue behind background Event: {said:?}"
    );
    assert_eq!(talk.queued(RoomId::MAIN), Vec::new());

    // Both turns are now running concurrently on separate execution lanes!
    agent.wait_started(2).await;
    let recorded = agent.turns.lock().unwrap().clone();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded[0],
        (
            true,
            ExecutionLaneKey::BackgroundEvents {
                room_id: RoomId::MAIN,
                agent_id: AgentId::MAIN,
            },
            "check-in: morning scan".to_owned(),
        )
    );
    assert_eq!(
        recorded[1],
        (
            false,
            ExecutionLaneKey::DirectDm {
                room_id: RoomId::MAIN,
                agent_id: AgentId::MAIN,
            },
            "Quick owner question".to_owned(),
        )
    );

    // Finish the background Event: turn while the interactive turn is still active;
    // the interactive turn's live status must remain intact and not be cleared!
    agent.event_gate.notify_waiters();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(talk.busy(RoomId::MAIN), "interactive turn still running");
    let live_now = app.state.live().now(RoomId::MAIN);
    assert!(
        live_now.is_some(),
        "finishing background Event turn must not clear active interactive live status"
    );

    // Finish the interactive turn and verify both replies landed cleanly.
    agent.user_gate.notify_waiters();
    app.settle().await;
    assert!(!talk.busy(RoomId::MAIN));
    let state = app.state.state().state(RoomId::MAIN).await.unwrap();
    let texts: Vec<&str> = state.chat.iter().map(|m| m.text.as_str()).collect();
    assert!(
        texts.contains(&"Reply(true): check-in: morning scan"),
        "{texts:?}"
    );
    assert!(
        texts.contains(&"Reply(false): Quick owner question"),
        "{texts:?}"
    );
}
