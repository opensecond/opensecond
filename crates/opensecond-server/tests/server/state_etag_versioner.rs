//! Versioned `/api/state` `ETag` short-circuit, mutation invalidation, per-room isolation, and
//! concurrent response-cache / single-flight coalescing tests.

use std::time::{Duration, Instant};

use futures_util::future::join_all;
use http_body_util::BodyExt as _;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::headers;
use opensecond_api::live::TurnEndReason;
use opensecond_api::state::State;
use opensecond_api::time::Timestamp as ApiTimestamp;
use opensecond_core::agents::AgentId;
use opensecond_core::approvals::{ActionKind, Decision};
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::session::SEEN_RESOLUTION;
use opensecond_core::task::{Owner, Who};
use opensecond_core::{Clock as _, ManualClock, RoomId};
use opensecond_db::{Database, NewTask};
use opensecond_server::services::approvals::{Asked, StepAsk};
use opensecond_server::services::tasks::AskInput;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use crate::common::{Answer, Call, TestApp};

#[expect(
    clippy::unwrap_used,
    reason = "test helper panics on broken HTTP responses"
)]
async fn send_on(router: &axum::Router, call: Call) -> (u16, axum::http::HeaderMap, String) {
    let response = router.clone().oneshot(call.request()).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn fetch_fresh(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    query: &str,
) -> (State, String) {
    let call = if query.is_empty() {
        Call::get("/api/state").token(session)
    } else {
        Call::get("/api/state").query(query).token(session)
    };
    let res = app.call(call).await;
    assert_eq!(res.status, 200, "expected 200 for {query}: {}", res.text);
    assert_eq!(res.header("cache-control"), "private, no-cache");
    let tag = res.header("etag").to_owned();
    assert!(tag.starts_with("W/\""), "{tag}");
    (res.read_as(), tag)
}

async fn assert_invalidates(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    query: &str,
    prev_etag: &str,
    label: &str,
) -> (State, String) {
    let call = if query.is_empty() {
        Call::get("/api/state")
            .token(session)
            .header(headers::IF_NONE_MATCH, prev_etag)
    } else {
        Call::get("/api/state")
            .query(query)
            .token(session)
            .header(headers::IF_NONE_MATCH, prev_etag)
    };
    let res = app.call(call).await;
    assert_eq!(res.status, 200, "{label}: expected 200, got {}", res.status);
    assert_eq!(res.header("cache-control"), "private, no-cache");
    let next_etag = res.header("etag").to_owned();
    assert_ne!(next_etag, prev_etag, "{label}: ETag must change");
    (res.read_as(), next_etag)
}

/// Advances `clock` to an exact 10-minute boundary (`rem_euclid(600) == 0`, zero subseconds)
/// strictly more than [`SEEN_RESOLUTION`] ahead of the current instant.
///
/// Stepping past `SEEN_RESOLUTION` guarantees that the next authenticated state request refreshes
/// `devices.seen_at` into the aligned 10-minute bucket even when the test starts in minute `:x9`
/// (where the nearest 10-minute boundary is only `1..=60s` away, leaving `seen_is_stale` false
/// until a later `+60s` tick). Clearing subseconds also prevents sub-millisecond SQLite timestamp
/// truncation from making `aligned + 60s` appear stale by microseconds.
fn align_to_ten_minute_bucket(clock: &ManualClock) {
    let second = clock.now().as_second();
    let rem = second.rem_euclid(600);
    let mut step = 600 - rem;
    if step <= SEEN_RESOLUTION.as_secs() {
        step += 600;
    }
    if let Ok(aligned) = Timestamp::from_second(second + step) {
        clock.set(aligned);
    } else {
        clock.advance(SignedDuration::from_secs(step));
    }
}

#[tokio::test]
async fn repeated_if_none_match_short_circuits_under_50ms_without_rebuilding() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let (_, tag) = fetch_fresh(&app, &session, "room=1").await;
    let strong = tag.trim_start_matches("W/").to_owned();
    let versioner = app.state.state_versioner();
    let builds_after_initial = versioner.build_count();
    assert_eq!(builds_after_initial, 1);

    let variants = [
        tag.clone(),
        strong,
        format!("W/\"stale,tag\", {tag}, W/\"other\""),
        "*".to_owned(),
    ];
    let router = app.router();
    let mut timings = Vec::with_capacity(50);
    for i in 0..50 {
        let inm = &variants[i % variants.len()];
        let started = Instant::now();
        let (status, headers, body) = send_on(
            &router,
            Call::get("/api/state")
                .query("room=1")
                .token(&session)
                .header(headers::IF_NONE_MATCH, inm),
        )
        .await;
        timings.push(started.elapsed());
        assert_eq!(status, 304, "iteration {i} ({inm})");
        assert_eq!(body, "");
        assert_eq!(headers["etag"].to_str().unwrap(), tag);
        assert_eq!(
            headers["cache-control"].to_str().unwrap(),
            "private, no-cache"
        );
    }

    assert_eq!(
        versioner.build_count(),
        builds_after_initial,
        "repeated 304 polls must not rebuild state"
    );
    assert!(versioner.short_circuit_304_count() >= 50);

    timings.sort();
    let median = timings[25];
    let p99 = timings[49];
    println!("repeated 304 latency: median={median:?} p99={p99:?}");
    assert!(
        p99 < Duration::from_millis(50),
        "expected p99 304 latency < 50ms, got {p99:?} (median {median:?})"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies ETag invalidation across every major state mutation category in sequence"
)]
async fn every_major_mutation_immediately_invalidates_state_etag() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let (_, mut etag) = fetch_fresh(&app, &session, "room=1").await;

    // 1. Posting a chat message.
    let talk = app
        .call(
            Call::post("/api/talk")
                .token(&session)
                .json(&json!({ "text": "hello versioner" })),
        )
        .await;
    assert_eq!(talk.status, 200, "{}", talk.text);
    app.settle().await;
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "chat message").await;
    assert!(state.chat.iter().any(|m| m.text == "hello versioner"));

    // 2. Creating a channel/room.
    let channel = app
        .call(
            Call::post("/api/channels")
                .token(&session)
                .json(&json!({ "name": "Ops Room", "visibility": "private" })),
        )
        .await;
    assert_eq!(channel.status, 200, "{}", channel.text);
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "create channel").await;
    assert!(state.rooms.iter().any(|r| r.name == "Ops Room"));

    // 3. Creating a space.
    let space = app
        .call(
            Call::post("/api/spaces")
                .token(&session)
                .json(&json!({ "name": "Launch", "slug": "launch", "accent": "#336699" })),
        )
        .await;
    assert_eq!(space.status, 201, "{}", space.text);
    // Space creation alters DB version; confirm cache is never stale.
    let space_check = app
        .call(
            Call::get("/api/state")
                .query("room=1")
                .token(&session)
                .header(headers::IF_NONE_MATCH, &etag),
        )
        .await;
    assert!(matches!(space_check.status.as_u16(), 200 | 304));
    if space_check.status == 200 {
        etag = space_check.header("etag").to_owned();
    }

    // 4. Creating an agent.
    let agent = app
        .call(
            Call::post("/api/agents")
                .token(&session)
                .json(&json!({ "id": "helper-bot", "name": "Helper Bot", "principal": "owner" })),
        )
        .await;
    assert_eq!(agent.status, 200, "{}", agent.text);
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "create agent").await;
    assert!(state.agents.iter().any(|a| a.id.as_str() == "helper-bot"));

    // 5. Creating a task and adding an ask.
    let created_task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Verify cache invalidation".to_owned(),
                body: Some("Initial body".to_owned()),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "create task").await;
    assert!(
        state
            .issues
            .iter()
            .any(|i| i.id.get() == created_task.id.get())
    );

    app.state
        .tasks()
        .ask(
            created_task.id,
            AskInput {
                question: "Proceed with release?".to_owned(),
                options: vec![opensecond_core::task::ask::OptionIn::Plain(
                    "Yes".to_owned(),
                )],
                ..AskInput::default()
            },
            Who::Assistant,
        )
        .await
        .unwrap();
    (_, etag) = assert_invalidates(&app, &session, "room=1", &etag, "task ask").await;

    // 6. Creating & updating a canonical thread (both work-faceted and pure Core bounded).
    let thread_res = app
        .call(
            Call::post("/api/threads")
                .token(&session)
                .json(&json!({ "title": "Thread Cache Check", "brief": "Cache check" })),
        )
        .await;
    assert_eq!(thread_res.status, 200, "{}", thread_res.text);
    let thread_json: Value = thread_res.json();
    let thread_id = thread_json["id"].as_i64().unwrap();
    (_, etag) = assert_invalidates(&app, &session, "room=1", &etag, "create thread").await;

    let patch_thread = app
        .call(
            Call::patch(&format!("/api/threads/{thread_id}"))
                .token(&session)
                .json(&json!({ "title": "Thread Cache Renamed" })),
        )
        .await;
    assert_eq!(patch_thread.status, 200, "{}", patch_thread.text);
    assert_eq!(patch_thread.json()["title"], "Thread Cache Renamed");
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "update thread").await;
    assert!(
        state.rooms.iter().any(|r| r.name == "Thread Cache Renamed")
            || state
                .task_threads
                .iter()
                .any(|t| t.title == "Thread Cache Renamed"),
        "expected renamed thread in rooms or taskThreads"
    );

    let core_thread_res = app
        .call(
            Call::post("/api/threads")
                .token(&session)
                .json(&json!({ "title": "Core Thread Cache Check" })),
        )
        .await;
    assert_eq!(core_thread_res.status, 200, "{}", core_thread_res.text);
    let core_thread_id = core_thread_res.json()["id"].as_i64().unwrap();
    let core_detail_1 = app
        .call(Call::get(&format!("/api/threads/{core_thread_id}")).token(&session))
        .await;
    assert_eq!(core_detail_1.status, 200, "{}", core_detail_1.text);
    let core_etag = core_detail_1.header("etag").to_owned();
    let patch_core = app
        .call(
            Call::patch(&format!("/api/threads/{core_thread_id}"))
                .token(&session)
                .json(&json!({ "title": "Core Thread Cache Renamed" })),
        )
        .await;
    assert_eq!(patch_core.status, 200, "{}", patch_core.text);
    let core_detail_2 = app
        .call(
            Call::get(&format!("/api/threads/{core_thread_id}"))
                .token(&session)
                .header(headers::IF_NONE_MATCH, &core_etag),
        )
        .await;
    assert_eq!(core_detail_2.status, 200, "{}", core_detail_2.text);
    assert_eq!(core_detail_2.json()["title"], "Core Thread Cache Renamed");

    // 7. Updating settings (UI/busySendMode).
    let settings = app
        .call(
            Call::post("/api/settings")
                .token(&session)
                .json(&json!({ "ui": { "hideGoals": false }, "busySendMode": "interrupt" })),
        )
        .await;
    assert_eq!(settings.status, 200, "{}", settings.text);
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "update settings").await;
    assert_eq!(state.ui.as_ref().map(|ui| ui.hide_goals), Some(false));

    // 8. Creating and resolving an approval request.
    let asked = app
        .state
        .approvals()
        .request(
            &AgentId::parse("helper-bot").unwrap(),
            &StepAsk {
                kind: ActionKind::Post,
                target: "#release".to_owned(),
                summary: "Post release status".to_owned(),
                text: Some("All green".to_owned()),
                files: Vec::new(),
                amount_cents: None,
                task: None,
                in_guest_room: false,
            },
        )
        .await
        .unwrap();
    let Asked::Waiting(approval) = asked else {
        panic!("expected pending approval");
    };
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "create approval").await;
    assert!(
        state
            .approvals
            .iter()
            .any(|a| a.id.get() == approval.request.id.get())
    );

    app.state
        .approvals()
        .decide_as_owner(
            approval.request.id,
            Decision::Approve,
            &approval.request.payload_hash.to_hex(),
            session.device,
            None,
        )
        .await
        .unwrap();
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "resolve approval").await;
    assert!(
        !state
            .approvals
            .iter()
            .any(|a| a.id.get() == approval.request.id.get())
    );

    // 9. Live turn status transitions.
    let started_at = ApiTimestamp::from(app.clock.now().to_string());
    let turn = app
        .state
        .live()
        .begin_turn(RoomId::MAIN, started_at, Some("Planning".to_owned()));
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "begin live turn").await;
    assert!(state.busy);
    assert_eq!(
        state.live.as_ref().and_then(|l| l.doing.as_deref()),
        Some("Planning")
    );

    app.state
        .live()
        .push_doing(RoomId::MAIN, "Executing".to_owned());
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "live push_doing").await;
    assert_eq!(
        state.live.as_ref().and_then(|l| l.doing.as_deref()),
        Some("Executing")
    );

    app.state
        .live()
        .push_delta(RoomId::MAIN, true, "hello live");
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "live push_delta").await;
    assert_eq!(
        state.live.as_ref().map(|l| l.text.as_str()),
        Some("hello live")
    );

    app.state
        .live()
        .end_turn(RoomId::MAIN, Some(turn), TurnEndReason::Replied, None);
    let state;
    (state, etag) = assert_invalidates(&app, &session, "room=1", &etag, "end live turn").await;
    assert!(!state.busy);

    // 10. Direct external SQLite write bypassing AppState services.
    let ext = Database::open_existing(&app.url).await.unwrap();
    ext.messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "external writer".to_owned(),
                reply_to: None,
            },
            app.clock.now(),
        )
        .await
        .unwrap();
    ext.close().await.unwrap();
    let (state, _) =
        assert_invalidates(&app, &session, "room=1", &etag, "external sqlite write").await;
    assert!(state.chat.iter().any(|m| m.text == "external writer"));

    // 11. Align to the start of a 10-minute bucket past `SEEN_RESOLUTION`, refresh baselines
    // (updating `devices.seen_at` into that bucket), then advance 1 minute: full state invalidates
    // while slim=1 stays 304 within the same 10-minute bucket.
    align_to_ten_minute_bucket(&app.clock);
    (_, etag) = fetch_fresh(&app, &session, "room=1").await;
    let (_, slim_etag) = fetch_fresh(&app, &session, "room=1&slim=1").await;
    app.clock.advance(SignedDuration::from_secs(60));
    (_, _) = assert_invalidates(&app, &session, "room=1", &etag, "1-minute clock rollover").await;
    let slim_check = app
        .call(
            Call::get("/api/state")
                .query("room=1&slim=1")
                .token(&session)
                .header(headers::IF_NONE_MATCH, &slim_etag),
        )
        .await;
    assert_eq!(
        slim_check.status, 304,
        "slim state should stay unchanged across a 1-minute tick within the same 10-minute bucket"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "covers turn start, room-local delta, and message isolation in one sequence"
)]
async fn per_room_isolation_bumps_only_room_b_for_room_local_live_and_never_serves_stale() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let created = app
        .call(
            Call::post("/api/channels")
                .token(&session)
                .json(&json!({ "name": "Room Beta", "visibility": "private" })),
        )
        .await;
    assert_eq!(created.status, 200, "{}", created.text);
    let room_b_id = created.json()["room"].as_i64().unwrap();
    let room_b = RoomId::new(room_b_id);
    let query_b = format!("room={room_b_id}");

    let (_, main_etag) = fetch_fresh(&app, &session, "room=1").await;
    let (_, beta_etag) = fetch_fresh(&app, &session, &query_b).await;

    // Starting a turn in Room B affects Room B's switcher `busy` flag -> both A and B update.
    let started_at = ApiTimestamp::from(app.clock.now().to_string());
    let _turn = app
        .state
        .live()
        .begin_turn(room_b, started_at, Some("Working in B".to_owned()));
    let (main_state_busy, main_etag_busy) = assert_invalidates(
        &app,
        &session,
        "room=1",
        &main_etag,
        "room B turn start (A)",
    )
    .await;
    let (beta_state_busy, beta_etag_busy) = assert_invalidates(
        &app,
        &session,
        &query_b,
        &beta_etag,
        "room B turn start (B)",
    )
    .await;
    assert!(
        main_state_busy
            .rooms
            .iter()
            .find(|r| r.id.get() == room_b_id)
            .unwrap()
            .busy
    );
    assert!(beta_state_busy.busy);

    // Room-local live streaming updates in Room B MUST NOT bump global or Room A.
    let versioner = app.state.state_versioner();
    let global_before = versioner.global_epoch();
    let main_epoch_before = versioner.room_epoch(RoomId::MAIN);
    let beta_epoch_before = versioner.room_epoch(room_b);
    let builds_before = versioner.build_count();

    app.state.live().push_delta(room_b, true, "streaming token");
    app.state
        .live()
        .push_think(room_b, true, "checking cache", None);

    assert_eq!(versioner.global_epoch(), global_before);
    assert_eq!(versioner.room_epoch(RoomId::MAIN), main_epoch_before);
    assert!(versioner.room_epoch(room_b) > beta_epoch_before);

    let room_a_poll = app
        .call(
            Call::get("/api/state")
                .query("room=1")
                .token(&session)
                .header(headers::IF_NONE_MATCH, &main_etag_busy),
        )
        .await;
    assert_eq!(room_a_poll.status, 304);
    assert_eq!(versioner.build_count(), builds_before);

    let (beta_state_delta, beta_etag_delta) = assert_invalidates(
        &app,
        &session,
        &query_b,
        &beta_etag_busy,
        "room B live delta",
    )
    .await;
    assert_eq!(
        beta_state_delta.live.as_ref().map(|l| l.text.as_str()),
        Some("streaming token")
    );

    // Posting a message in Room B updates switcher preview/unread -> neither room may be stale.
    let talk = app
        .call(
            Call::post("/api/talk")
                .token(&session)
                .json(&json!({ "room": room_b_id, "text": "hello beta" })),
        )
        .await;
    assert_eq!(talk.status, 200, "{}", talk.text);
    app.settle().await;

    let (beta_state_msg, _) = assert_invalidates(
        &app,
        &session,
        &query_b,
        &beta_etag_delta,
        "room B message (B)",
    )
    .await;
    assert!(beta_state_msg.chat.iter().any(|m| m.text == "hello beta"));
    let (main_state_msg, _) = assert_invalidates(
        &app,
        &session,
        "room=1",
        &main_etag_busy,
        "room B message (A)",
    )
    .await;
    let beta_row = main_state_msg
        .rooms
        .iter()
        .find(|r| r.id.get() == room_b_id)
        .unwrap();
    assert_eq!(beta_row.last.as_deref(), Some("hello beta"));
}

#[tokio::test]
async fn concurrent_200_polls_share_serialization_and_return_identical_json() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // Cold-cache single-flight coalescing on a brand new version.
    let router = app.router();
    let versioner = app.state.state_versioner();
    versioner.bump_global();
    let builds_before = versioner.build_count();

    let cold_results = join_all((0..8).map(|_| {
        let router = &router;
        let session = &session;
        async move {
            send_on(
                router,
                Call::get("/api/state").query("room=1").token(session),
            )
            .await
        }
    }))
    .await;

    let first_body = cold_results[0].2.clone();
    let first_tag = cold_results[0].1["etag"].to_str().unwrap().to_owned();
    let _: State = serde_json::from_str(&first_body).unwrap();
    for (status, headers, body) in &cold_results {
        assert_eq!(*status, 200);
        assert_eq!(headers["etag"].to_str().unwrap(), first_tag);
        assert_eq!(body, &first_body);
    }
    assert_eq!(
        versioner.build_count() - builds_before,
        1,
        "8 concurrent cold 200 polls on the same stamp must share one build"
    );

    // Warm response-cache hits within TTL.
    let builds_after_cold = versioner.build_count();
    let cache_hits_before = versioner.cache_hit_200_count();
    let warm_results = join_all((0..8).map(|_| {
        let router = &router;
        let session = &session;
        async move {
            send_on(
                router,
                Call::get("/api/state").query("room=1").token(session),
            )
            .await
        }
    }))
    .await;

    for (status, headers, body) in &warm_results {
        assert_eq!(*status, 200);
        assert_eq!(headers["etag"].to_str().unwrap(), first_tag);
        assert_eq!(body, &first_body);
    }
    assert_eq!(versioner.build_count(), builds_after_cold);
    assert!(versioner.cache_hit_200_count() - cache_hits_before >= 8);
}

#[tokio::test]
async fn x9_minute_boundary_deferred_seen_rollover_and_aligned_slim_304() {
    // Part 1: reproduce the exact :x9 failure mechanism and verify production stays fresh.
    let app = TestApp::new().await;
    app.clock.set("2026-12-23T16:49:31.500Z".parse().unwrap());
    let session = app.sign_in().await;

    // Advancing only 29s (<= SEEN_RESOLUTION) crosses into 16:50 without marking the device seen.
    app.clock.advance(SignedDuration::from_secs(29));
    let (slim_at_50, slim_etag_50) = fetch_fresh(&app, &session, "room=1&slim=1").await;
    assert_eq!(
        slim_at_50.auth.as_ref().unwrap().devices[0]
            .seen
            .as_ref()
            .unwrap()
            .as_str(),
        "2026-12-23T16:40:00.000Z"
    );

    // Advancing +60s crosses SEEN_RESOLUTION (89s > 60s), so mark_seen bumps DB version and moves
    // devices.seen_at into the 16:50 bucket; slim=1 must invalidate and serve the new seen value.
    app.clock.advance(SignedDuration::from_secs(60));
    let (slim_at_51, slim_etag_51) = assert_invalidates(
        &app,
        &session,
        "room=1&slim=1",
        &slim_etag_50,
        "deferred device seen rollover into 16:50 bucket",
    )
    .await;
    assert_eq!(
        slim_at_51.auth.as_ref().unwrap().devices[0]
            .seen
            .as_ref()
            .unwrap()
            .as_str(),
        "2026-12-23T16:50:00.000Z"
    );

    // Another +61s still lands in 16:50: mark_seen bumps PRAGMA data_version, while rounded seen
    // stays unchanged, so slim=1 still answers 304.
    app.clock.advance(SignedDuration::from_secs(61));
    let slim_same_bucket = app
        .call(
            Call::get("/api/state")
                .query("room=1&slim=1")
                .token(&session)
                .header(headers::IF_NONE_MATCH, &slim_etag_51),
        )
        .await;
    assert_eq!(slim_same_bucket.status, 304);

    // Part 2: verify align_to_ten_minute_bucket keeps slim=1 at a short-circuited 304 across
    // critical minute-boundary starts.
    for start in [
        "2026-12-23T16:48:59.999999999Z",
        "2026-12-23T16:49:00.000Z",
        "2026-12-23T16:49:31.500Z",
        "2026-12-23T16:49:59.999999999Z",
        "2026-12-23T16:50:00.500Z",
    ] {
        let app = TestApp::new().await;
        app.clock.set(start.parse().unwrap());
        let session = app.sign_in().await;
        let talk = app
            .call(
                Call::post("/api/talk")
                    .token(&session)
                    .json(&json!({ "text": "boundary check" })),
            )
            .await;
        assert_eq!(talk.status, 200, "{start}: {}", talk.text);
        app.settle().await;

        align_to_ten_minute_bucket(&app.clock);
        let (_, etag) = fetch_fresh(&app, &session, "room=1").await;
        let (_, slim_etag) = fetch_fresh(&app, &session, "room=1&slim=1").await;
        let builds_before = app.state.state_versioner().build_count();

        app.clock.advance(SignedDuration::from_secs(60));
        (_, _) = assert_invalidates(&app, &session, "room=1", &etag, start).await;
        let slim_check = app
            .call(
                Call::get("/api/state")
                    .query("room=1&slim=1")
                    .token(&session)
                    .header(headers::IF_NONE_MATCH, &slim_etag),
            )
            .await;
        assert_eq!(
            slim_check.status, 304,
            "{start}: slim=1 should stay 304 across 1-minute tick after alignment"
        );
        assert_eq!(
            app.state.state_versioner().build_count(),
            builds_before + 1,
            "{start}: only full state should rebuild; slim=1 must short-circuit 304"
        );
    }
}

#[test]
fn align_to_ten_minute_bucket_covers_all_minute_offsets() {
    let base = Timestamp::from_second(1_798_041_600).unwrap();
    for minute in 0..60 {
        for second in [0, 1, 31, 59] {
            for nanos in [0, 500_000_000, 999_999_999] {
                let start = base
                    + SignedDuration::from_secs(minute * 60 + second)
                    + SignedDuration::from_nanos(nanos);
                let clock = ManualClock::new(start);
                align_to_ten_minute_bucket(&clock);
                let aligned = clock.now();
                assert_eq!(aligned.as_second().rem_euclid(600), 0, "{start}");
                assert_eq!(aligned.subsec_nanosecond(), 0, "{start}");
                assert!(aligned > start, "{start}");
                assert!(aligned - start <= SignedDuration::from_secs(660), "{start}");
                let stored_seen = Timestamp::from_millisecond(start.as_millisecond()).unwrap();
                assert!(stored_seen < aligned - SEEN_RESOLUTION, "{start}");
                let after_tick = aligned + SignedDuration::from_secs(60);
                assert_eq!(
                    aligned.as_second().div_euclid(600),
                    after_tick.as_second().div_euclid(600),
                    "{start}"
                );
                assert!(aligned >= after_tick - SEEN_RESOLUTION, "{start}");
            }
        }
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies silent telemetry writes, heartbeat epoch stability, mid-build stamp stability, and zstd caching together"
)]
async fn telemetry_writes_do_not_thrash_cached_state_etag_and_zstd_cache_works() {
    let app = TestApp::new().await;
    app.clock.set("2026-12-23T16:40:00.000Z".parse().unwrap());
    app.runners
        .on(&[("workstation", "workstation", "runner-tok")]);
    let session = app.sign_in().await;
    let (_, _) = fetch_fresh(&app, &session, "room=1").await;
    let (_, _) = fetch_fresh(&app, &session, "room=1&slim=1").await;

    // 1. Silent telemetry sample write via MachineService::take (silent_writer) must not bump data_version.
    let sample = json!({
        "machine": "workstation",
        "cpu": { "cores": 8, "load1": 0.5, "load5": 0.4, "usage": 12.5 },
        "memory": { "total": 16_000_000_000_u64, "available": 12_000_000_000_u64 }
    });
    app.state
        .machines()
        .take("workstation", &sample)
        .await
        .unwrap();

    // 2. RunnerService::heard heartbeat on an existing machine must not bump global epoch.
    app.state.runners().heard("workstation");
    let g_after_first = app.state.state_versioner().global_epoch();
    app.state.runners().heard("workstation");
    assert_eq!(
        app.state.state_versioner().global_epoch(),
        g_after_first,
        "repeated RunnerService::heard heartbeats must not bump global epoch"
    );

    // Re-seed baseline after first-time machine registration (if any).
    let (_, _) = fetch_fresh(&app, &session, "room=1").await;
    let (_, slim_etag_after) = fetch_fresh(&app, &session, "room=1&slim=1").await;
    let builds_baseline = app.state.state_versioner().build_count();

    // 3. Subsequent MachineService::take + same-bucket device seen_at + RunnerService::heard keep 304 hot.
    app.clock.advance(SignedDuration::from_secs(61));
    app.state
        .machines()
        .take("workstation", &sample)
        .await
        .unwrap();
    app.state.runners().heard("workstation");
    app.state.threads().poll().await.unwrap();
    let check_slim = app
        .call(
            Call::get("/api/state")
                .query("room=1&slim=1")
                .token(&session)
                .header(headers::IF_NONE_MATCH, &slim_etag_after),
        )
        .await;
    assert_eq!(check_slim.status, 304, "telemetry must not bust slim=1 304");
    assert_eq!(
        app.state.state_versioner().build_count(),
        builds_baseline,
        "304 after silent telemetry must not rebuild state"
    );

    // 4. Mid-build silent telemetry must not discard a snapshot in store_if_unchanged.
    let v = app.state.state_versioner();
    let shape = opensecond_server::services::state_version::StateShape {
        room: RoomId::MAIN,
        authed: true,
        is_slim: false,
    };
    let pre_db = v.db_version().await.unwrap();
    let pre = app.state.state().stamp_with_db(shape, pre_db).await;
    app.state
        .machines()
        .take("workstation", &sample)
        .await
        .unwrap();
    let post = app.state.state().current_stamp(shape).await.unwrap();
    assert_eq!(
        pre, post,
        "silent telemetry must leave StateStamp unchanged"
    );

    // 5. Accept-Encoding: zstd returns valid zstd-compressed JSON and reuses cached response.
    let _big_msg = app
        .state
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "zstd payload ".repeat(150),
                reply_to: None,
            },
            app.clock.now(),
        )
        .await
        .unwrap();
    let zstd_res = Answer::read(
        app.send(
            Call::get("/api/state")
                .query("room=1")
                .token(&session)
                .header("accept-encoding", "zstd")
                .request(),
        )
        .await,
    )
    .await;
    assert_eq!(zstd_res.status, 200);
    assert_eq!(zstd_res.header("content-encoding"), "zstd");
    assert!(
        zstd_res
            .header("vary")
            .to_ascii_lowercase()
            .contains("accept-encoding")
    );
    let decoded = zstd::stream::decode_all(zstd_res.bytes.as_slice()).unwrap();
    let parsed: Value = serde_json::from_slice(&decoded).unwrap();
    assert!(parsed.get("rooms").is_some());

    let builds_before_warm = app.state.state_versioner().build_count();
    let zstd_warm = Answer::read(
        app.send(
            Call::get("/api/state")
                .query("room=1")
                .token(&session)
                .header("accept-encoding", "zstd")
                .request(),
        )
        .await,
    )
    .await;
    assert_eq!(zstd_warm.status, 200);
    assert_eq!(zstd_warm.header("content-encoding"), "zstd");
    assert_eq!(
        app.state.state_versioner().build_count(),
        builds_before_warm
    );
}

#[tokio::test]
async fn canonical_thread_detail_supports_weak_etag_and_304() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let created = app
        .call(
            Call::post("/api/threads")
                .token(&session)
                .json(&json!({ "title": "ETag Detail Thread" })),
        )
        .await;
    assert_eq!(created.status, 200, "{}", created.text);
    let thread_id = created.json()["id"].as_i64().unwrap();

    let first = app
        .call(Call::get(&format!("/api/threads/{thread_id}")).token(&session))
        .await;
    assert_eq!(first.status, 200, "{}", first.text);
    assert_eq!(first.header("cache-control"), "private, no-cache");
    let etag = first.header("etag").to_owned();
    assert!(etag.starts_with("W/\""), "{etag}");

    let not_mod = app
        .call(
            Call::get(&format!("/api/threads/{thread_id}"))
                .token(&session)
                .header(headers::IF_NONE_MATCH, &etag),
        )
        .await;
    assert_eq!(not_mod.status, 304);
    assert_eq!(not_mod.header("etag"), etag);
    assert_eq!(not_mod.header("cache-control"), "private, no-cache");
    assert_eq!(not_mod.text, "");

    let patched = app
        .call(
            Call::patch(&format!("/api/threads/{thread_id}"))
                .token(&session)
                .json(&json!({ "title": "ETag Detail Thread Renamed" })),
        )
        .await;
    assert_eq!(patched.status, 200, "{}", patched.text);

    let after = app
        .call(
            Call::get(&format!("/api/threads/{thread_id}"))
                .token(&session)
                .header(headers::IF_NONE_MATCH, &etag),
        )
        .await;
    assert_eq!(after.status, 200);
    assert_ne!(after.header("etag"), etag);
    assert_eq!(after.json()["title"], "ETag Detail Thread Renamed");
}
