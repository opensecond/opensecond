use opensecond_api::node::LinkKind;
use opensecond_api::paths;
use opensecond_api::task_thread::BranchTaskReply;
use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::task::TaskId;
use opensecond_core::tree::Budget;
use opensecond_db::Database;
use opensecond_server::services::acp::engine::EngineSwitch;
use opensecond_server::services::claude::ClaudeAssistant;
use opensecond_server::services::ember_model::{Catalog, EmberModels, Provider};
use serde_json::json;
use std::sync::{Arc, Mutex};

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, agent, config, init, is_user, result};
use crate::support::{append_user_message, create_room};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "tests ordering, caps, and isolation together"
)]
async fn context_budget_prioritizes_ancestors_anchor_chain_links_cap_and_isolated_isolation() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let work = create_room(&app, "Work").await;
    let db = Database::connect(&app.url).await.unwrap();

    // Parent card & Main card.
    app.state
        .nodes()
        .set_card(RoomId::MAIN, "Main coordination goal", "person")
        .await
        .unwrap();
    app.state
        .nodes()
        .set_card(work.id, "Work parent decisions", "person")
        .await
        .unwrap();

    // Two-message reply chain ending at anchor.
    let db_msg_1 = db
        .messages()
        .append(
            NewMessage {
                room: work.id,
                author: Author::User,
                text: "Original thread premise".to_owned(),
                reply_to: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let db_msg_2 = db
        .messages()
        .append_attributed(
            NewMessage {
                room: work.id,
                author: Author::Assistant,
                text: "Anchor concrete spec".to_owned(),
                reply_to: Some(db_msg_1.id),
            },
            Some(&opensecond_core::agents::AgentId::MAIN),
            0,
            None,
            app.clock_now(),
        )
        .await
        .unwrap();
    let branched: BranchTaskReply = app
        .call(
            Call::post(&paths::message_branch(opensecond_api::ids::MessageId::new(
                db_msg_2.id.get(),
            )))
            .token(&session)
            .json(&json!({ "title": "Build worker flow", "start": false })),
        )
        .await
        .read_as();
    let thread_id = RoomId::new(branched.room.get());
    let task_id = TaskId::new(branched.task.get());

    // Branch brief automatically includes parent's node card.
    let task_row = db.tasks().get(task_id).await.unwrap().unwrap();
    assert!(
        task_row
            .body
            .as_deref()
            .unwrap_or_default()
            .contains("Work parent decisions"),
        "{:?}",
        task_row.body
    );

    // Create 10 linked peer nodes (1 depends_on, 9 relates_to) so >8 hits names-only overflow.
    let mut peer_ids = Vec::new();
    for idx in 0..10_i64 {
        app.advance_minutes(1);
        let peer = db
            .rooms()
            .create(&format!("Peer {idx}"), app.clock_now())
            .await
            .unwrap();
        peer_ids.push(peer.id);
        let kind = if idx == 0 {
            LinkKind::DependsOn
        } else {
            LinkKind::RelatesTo
        };
        app.state
            .nodes()
            .set_card(peer.id, &format!("Card summary {idx}"), "person")
            .await
            .unwrap();
        app.state
            .nodes()
            .set_link(thread_id, peer.id, kind, None, "person")
            .await
            .unwrap();
    }

    append_user_message(&app, thread_id, "Recent thread message").await;
    let assembled = app
        .state
        .nodes()
        .assemble_start_context(thread_id, Budget::default())
        .await
        .unwrap();
    assert!(assembled.text.contains("Work parent decisions"));
    assert!(assembled.text.contains("Main coordination goal"));
    assert!(assembled.text.contains("Original thread premise"));
    assert!(assembled.text.contains("Anchor concrete spec"));
    assert!(assembled.text.contains("Recent thread message"));
    assert!(
        assembled
            .text
            .contains("- Peer 0 [depends_on]: Card summary 0"),
        "{}",
        assembled.text
    );
    assert_eq!(assembled.included_linked.len(), 8);
    assert_eq!(assembled.overflow_linked.len(), 2);
    // Oldest relates_to peers overflow to names-only.
    assert!(assembled.overflow_linked.contains(&peer_ids[1]));

    // Isolated family room sees ONLY its own card/recents, never Main.
    let family = app
        .state
        .family()
        .unwrap()
        .store()
        .home_room("sam", app.clock_now())
        .await
        .unwrap();
    app.state
        .nodes()
        .set_card(family.id, "Sam personal note", "person")
        .await
        .unwrap();
    let family_ctx = app
        .state
        .nodes()
        .assemble_start_context(family.id, Budget::default())
        .await
        .unwrap();
    assert!(family_ctx.text.contains("Sam personal note"));
    assert!(!family_ctx.text.contains("Main coordination goal"));
}

#[tokio::test]
async fn compaction_refreshes_node_context_on_subsequent_turn() {
    let count = Arc::new(Mutex::new(0_usize));
    let count_clone = Arc::clone(&count);
    let cli = FakeCli::new(move |_, line| {
        if !is_user(line) {
            return Vec::new();
        }
        let mut n = count_clone.lock().unwrap();
        *n += 1;
        match *n {
            1 => vec![init("s-compact"), result("First answer")],
            2 => vec![
                json!({ "type": "system", "subtype": "compact_boundary" }).to_string(),
                result("Second answer"),
            ],
            _ => vec![result("After compaction")],
        }
    });

    let app = TestApp::with_agent(agent(&cli, config(&[]))).await;

    let session = app.sign_in().await;
    let room = create_room(&app, "Docs").await;
    app.state
        .nodes()
        .set_card(room.id, "Initial Docs card v1", "person")
        .await
        .unwrap();

    // Turn 1 starts the session with the Docs card in its boot envelope; turn 2 compacts.
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": room.id.get(), "text": "Hello one" })),
        )
        .await
        .status,
        200
    );
    app.settle().await;
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": room.id.get(), "text": "Trigger compact" })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    // Update card after compaction and send turn 3: prompt must include refreshed card.
    app.state
        .nodes()
        .set_card(room.id, "Refreshed Docs card v2", "person")
        .await
        .unwrap();
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": room.id.get(), "text": "Continue after compact" })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    // The refresh is a boot envelope again (ADR 0045): the compacted conversation lost the
    // first one, so the room, the rules, the profile and the cards come back with the note.
    let said = cli.raw_said();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[2].starts_with("[Session]\n"), "{}", said[2]);
    assert!(
        said[2].contains("(The session was compacted. Refreshed node context:)"),
        "{}",
        said[2]
    );
    assert!(said[2].contains("Refreshed Docs card v2"), "{}", said[2]);
    assert!(
        said[2].ends_with("[/Session]\n\nContinue after compact"),
        "{}",
        said[2]
    );
}

#[tokio::test]
async fn hut_handover_includes_node_card_and_bounded_recents() {
    let cli = FakeCli::new(|_, _| Vec::new());
    let app = TestApp::with_agent(move |db, clock| {
        let claude = Arc::new(ClaudeAssistant::new(
            config(&[]),
            Arc::clone(&cli) as _,
            db.settings(),
            db.rooms(),
            Arc::clone(&clock) as _,
        ));
        let catalog =
            Catalog::default().with(Provider::Claude, &["a-model=Claude A".to_owned()], vec![]);
        let models = EmberModels::new(
            db.settings(),
            db.rooms(),
            db.messages(),
            clock,
            catalog,
            Some(Arc::clone(&claude)),
        );
        Arc::new(EngineSwitch::new(claude, None, models))
    })
    .await;
    let session = app.sign_in().await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    app.runners.answer(
        "box",
        "/sessions",
        json!({ "id": "sess-handover-1", "turn": "sess-handover-1:1" }),
    );
    app.runners.answer(
        "box",
        "/sessions/sess-handover-1",
        json!({
            "id": "sess-handover-1",
            "turns": [{ "id": "sess-handover-1:1", "outcome": "completed", "last": "Done on hut" }]
        }),
    );
    let sse = |payload: serde_json::Value| format!("data: {payload}\n\n");
    app.runners.live(&[
        &sse(json!({ "type": "step", "step": { "kind": "text", "turn": "sess-handover-1:1", "text": "Handled on hut." } })),
        &sse(json!({ "type": "step", "step": { "kind": "end", "turn": "sess-handover-1:1", "outcome": "ok" } })),
    ]);
    app.state.runners().heard("box");

    let work = create_room(&app, "Work").await;
    app.state
        .nodes()
        .set_card(work.id, "Work handover card summary", "person")
        .await
        .unwrap();
    append_user_message(&app, work.id, "Earlier Work discussion").await;
    assert_eq!(
        app.call(
            Call::post(&paths::room_target(opensecond_api::ids::RoomId::new(
                work.id.get()
            )))
            .token(&session)
            .json(&json!({ "target": { "machine": "box", "cwd": "/work/app" } })),
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": work.id.get(), "text": "Continue on Workstation" })),
        )
        .await
        .status,
        200
    );
    app.settle().await;

    let req = app
        .runners
        .requests_to("/sessions")
        .into_iter()
        .next()
        .expect("hut session opened");
    let turn_prompt = req.body.as_ref().unwrap()["prompt"].as_str().unwrap();
    assert!(
        turn_prompt.contains("Work handover card summary"),
        "{turn_prompt}"
    );
    assert!(
        turn_prompt.contains("Earlier Work discussion"),
        "{turn_prompt}"
    );
}
