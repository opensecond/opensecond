//! `GET /api/state`: the state, its `ETag` and 304, and the session gate.

use opensecond_api::compat::{API_VERSION, FEATURES, MIN_CLIENT_API_VERSION};
use opensecond_api::error::ErrorBody;
use opensecond_api::headers;
use opensecond_api::state::State;
use opensecond_core::RoomId;
use opensecond_server::config::AuthMode;
use serde_json::json;

use crate::common::{Call, TestApp};

#[tokio::test]
pub(crate) async fn the_state_is_main_s_with_an_etag_and_unchanged_is_304() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let first = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(first.status, 200);
    let state: State = first.read_as();
    assert!(state.room.is_main());
    assert_eq!(state.rooms.len(), 1);
    assert_eq!(state.rooms[0].name, "Main");
    assert_eq!(state.chat, []);
    assert!(!state.earlier && !state.busy && !state.unread);
    let auth = state.auth.unwrap();
    assert_eq!(auth.devices.len(), 1);
    assert_eq!(auth.devices[0].id.get(), session.device.get());

    let tag = first.header("etag").to_owned();
    assert!(tag.starts_with("W/\""), "{tag}");
    let unchanged = app
        .call(
            Call::get("/api/state")
                .token(&session)
                .header("if-none-match", &tag),
        )
        .await;
    assert_eq!(unchanged.status, 304);
    assert_eq!(unchanged.text, "");
    assert_eq!(unchanged.header("etag"), tag);

    app.state
        .talk()
        .talk(RoomId::MAIN, "hello".to_owned(), None)
        .await
        .unwrap();
    let changed = app
        .call(
            Call::get("/api/state")
                .token(&session)
                .header("if-none-match", &tag),
        )
        .await;
    assert_eq!(changed.status, 200);
    assert_ne!(changed.header("etag"), tag);
}

#[tokio::test]
async fn the_state_says_the_contract_version_and_what_the_server_can_do() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let state = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(state.json()["apiVersion"], API_VERSION);
    assert_eq!(state.json()["minApiVersion"], MIN_CLIENT_API_VERSION);
    assert_eq!(state.json()["features"], json!(FEATURES));
    // Each feature is one this server has: rosters on the rows, and the intake privacy route.
    assert!(state.json()["rooms"][0]["agents"].is_array());
    let privacy = app
        .call(Call::get("/api/privacy/intake").token(&session))
        .await;
    assert_eq!(privacy.status, 200);
}

#[tokio::test]
pub(crate) async fn without_a_session_enforce_mode_says_sign_in() {
    let app = TestApp::new().await;
    for call in [
        Call::get("/api/state"),
        Call::get("/api/state").header("authorization", "Bearer expired-or-wrong"),
    ] {
        let refused = app.call(call).await;
        assert_eq!(refused.status, 401);
        assert_eq!(
            refused.read_as::<ErrorBody>(),
            ErrorBody::sign_in_required()
        );
    }
}

#[tokio::test]
async fn report_mode_lets_a_request_without_a_session_through() {
    let app = TestApp::with_mode(AuthMode::Report).await;
    let answer = app.call(Call::get("/api/state")).await;
    assert_eq!(answer.status, 200);
    let state: State = answer.read_as();
    assert_eq!(
        state.auth.unwrap().mode,
        opensecond_api::auth::AuthMode::Report
    );
}

#[tokio::test]
async fn a_media_player_may_send_the_token_in_the_query() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let query = format!("token={}", session.tokens.access.as_str());
    let answer = app.call(Call::get("/api/state").query(&query)).await;
    assert_eq!(answer.status, 200);
}

#[tokio::test]
async fn an_unknown_or_odd_room_is_main() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    for room in ["room=99", "room=0", "room=main", "room=-1"] {
        let answer = app
            .call(Call::get("/api/state").query(room).token(&session))
            .await;
        assert_eq!(answer.status, 200, "{room}");
        assert!(answer.read_as::<State>().room.is_main(), "{room}");
    }
}

#[tokio::test]
async fn the_looking_header_marks_the_room_on_screen_and_changes_nothing_else() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let plain = app.call(Call::get("/api/state").token(&session)).await;
    let looking = app
        .call(
            Call::get("/api/state")
                .token(&session)
                .header(headers::LOOKING, "1"),
        )
        .await;
    assert_eq!(looking.status, 200);
    assert_eq!(looking.header("etag"), plain.header("etag"));
    assert!(app.state.presence().is_looked_at(RoomId::MAIN));
}

#[tokio::test]
async fn the_chat_shows_messages_oldest_first_with_replies_quoted() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let first = app
        .state
        .talk()
        .talk(RoomId::MAIN, "first".to_owned(), None)
        .await
        .unwrap()
        .message()
        .cloned()
        .expect("in the chat");
    app.settle().await;
    app.state
        .talk()
        .talk(RoomId::MAIN, "second".to_owned(), Some(first.id))
        .await
        .unwrap();
    app.settle().await;
    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let texts: Vec<&str> = state.chat.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["first", "second"]);
    assert!(state.chat.iter().all(|m| m.mine && m.time == "now"));
    let quote = state.chat[1].reply.as_ref().unwrap();
    assert_eq!(quote.id.get(), first.id.get());
    assert_eq!(quote.text, "first");
    assert_eq!(
        serde_json::to_value(&state.chat[0]).unwrap()["files"],
        json!([])
    );
}

#[tokio::test]
async fn a_big_state_is_gzipped_for_a_client_that_takes_it() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let long = "A sentence long enough to fill the page quickly. ".repeat(8);
    for _ in 0..60 {
        app.state
            .talk()
            .talk(RoomId::MAIN, long.clone(), None)
            .await
            .unwrap();
        // One at a time: a room holds at most eight turns.
        app.settle().await;
    }
    app.settle().await;
    let plain = app.call(Call::get("/api/state").token(&session)).await;
    assert!(plain.text.len() > 16 * 1024);
    assert!(plain.headers.get("content-encoding").is_none());

    let request = Call::get("/api/state")
        .token(&session)
        .header("accept-encoding", "gzip")
        .request();
    let zipped = app.send(request).await;
    assert_eq!(zipped.status(), 200);
    assert_eq!(zipped.headers()["content-encoding"], "gzip");
    assert_eq!(
        zipped.headers()["etag"],
        plain.header("etag"),
        "the same weak tag"
    );
}

#[tokio::test]
async fn an_idle_state_changes_at_most_once_a_minute_and_a_slim_one_hardly_at_all() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    for text in ["one", "two", "three"] {
        app.state
            .talk()
            .talk(RoomId::MAIN, text.to_owned(), None)
            .await
            .unwrap();
        app.settle().await;
        app.clock.advance(jiff::SignedDuration::from_secs(17));
    }
    let mut whole = std::collections::BTreeSet::new();
    let mut slim = std::collections::BTreeSet::new();
    // Five minutes of polls, 3 s apart.
    for _ in 0..100 {
        for (query, tags) in [("room=1", &mut whole), ("room=1&slim=1", &mut slim)] {
            let answer = app
                .call(Call::get("/api/state").query(query).token(&session))
                .await;
            tags.insert(answer.header("etag").to_owned());
        }
        app.clock.advance(jiff::SignedDuration::from_secs(3));
    }
    // Once a minute, and once more for the device's "last seen" (to ten minutes).
    assert!(whole.len() <= 7, "{} tags in five minutes", whole.len());
    assert!(slim.len() <= 2, "{} slim tags in five minutes", slim.len());
}

#[tokio::test]
async fn a_slim_state_leaves_out_what_a_phone_reads_elsewhere() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.state
        .talk()
        .talk(RoomId::MAIN, "hello".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let read = async |query: &str| -> State {
        app.call(Call::get("/api/state").query(query).token(&session))
            .await
            .read_as()
    };
    let whole = read("room=1").await;
    let slim = read("room=1&slim=1").await;
    assert!(whole.chat.iter().all(|m| m.time == "now"));
    assert!(slim.chat.iter().all(|m| m.time.is_empty()));
    let texts = |state: &State| -> Vec<_> {
        state
            .chat
            .iter()
            .map(|m| (m.id, m.text.clone(), m.at.clone()))
            .collect()
    };
    assert_eq!(texts(&slim), texts(&whole));
    // Anything but `1` is the whole state.
    assert_eq!(read("room=1&slim=no").await.chat, whole.chat);
}

#[tokio::test]
async fn legacy_looking_header_marks_the_room_on_screen_too() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let looking = app
        .call(
            Call::get("/api/state")
                .token(&session)
                .header(opensecond_api::wire::LOOKING_HEADERS[1], "1"),
        )
        .await;
    assert_eq!(looking.status, 200);
    assert!(app.state.presence().is_looked_at(RoomId::MAIN));
}

#[tokio::test]
async fn state_exposes_canonical_supervision_fields_across_issues_executions_and_threads() {
    use opensecond_core::Clock as _;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let now = app.clock.now();
    let created = app
        .state
        .tasks()
        .create(
            opensecond_db::NewTask {
                title: "Review release checklist".to_owned(),
                body: Some("Confirm checklist items.".to_owned()),
                owner: Some(opensecond_core::task::Owner::Assistant),
                ..opensecond_db::NewTask::default()
            },
            opensecond_core::task::Who::Assistant,
        )
        .await
        .unwrap();
    app.state
        .tasks()
        .ask(
            created.id,
            opensecond_server::services::tasks::AskInput {
                question: "Ready to ship?".to_owned(),
                options: vec![
                    opensecond_core::task::ask::OptionIn::Plain("Ship".to_owned()),
                    opensecond_core::task::ask::OptionIn::Plain("Hold".to_owned()),
                ],
                ..opensecond_server::services::tasks::AskInput::default()
            },
            opensecond_core::task::Who::Assistant,
        )
        .await
        .unwrap();
    let db = opensecond_db::Database::open_existing(&app.url)
        .await
        .unwrap();
    let _room = db
        .rooms()
        .create_thread(
            opensecond_db::NewThreadRoom {
                parent: RoomId::MAIN,
                task: created.id,
                anchor: None,
                name: "Review release checklist".to_owned(),
                project: None,
            },
            now,
        )
        .await
        .unwrap();

    let answer = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(answer.status, 200);
    let body = answer.json();
    let issue = body["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == created.id.get())
        .expect("created task in state.issues");
    assert_eq!(issue["live"]["workState"], "escalated");
    assert_eq!(issue["live"]["threadState"], "waiting");
    assert_eq!(issue["live"]["threadGroup"], "waiting");
    assert_eq!(issue["live"]["surface"], "needs_you");
    assert_eq!(issue["live"]["statusLabel"], "Needs you");
    assert_eq!(issue["live"]["statusSummary"], "Decide: ready to ship?");

    let exec = body["executions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["task"] == created.id.get())
        .expect("created task in state.executions");
    assert_eq!(exec["workState"], "escalated");
    assert_eq!(exec["threadGroup"], "waiting");
    assert_eq!(exec["threadState"], "waiting");
    assert_eq!(exec["surface"], "needs_you");
    assert_eq!(exec["statusLabel"], "Needs you");
    assert_eq!(exec["statusSummary"], "Decide: ready to ship?");

    let anchor = body["taskThreads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["task"] == created.id.get())
        .expect("created task in state.taskThreads");
    assert_eq!(anchor["threadGroup"], "waiting");
    assert_eq!(anchor["surface"], "needs_you");
    assert_eq!(anchor["statusSummary"], "Decide: ready to ship?");
}

#[tokio::test]
async fn room_rows_expose_last_id_for_the_latest_non_event_message() {
    use opensecond_core::Clock as _;
    use opensecond_core::message::{Author, NewMessage};

    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let empty = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(empty.status, 200);
    assert!(empty.json()["rooms"][0].get("lastId").is_none());

    let db = opensecond_db::Database::open_existing(&app.url)
        .await
        .unwrap();
    let said = db
        .messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "hello".to_owned(),
                reply_to: None,
            },
            app.clock.now(),
        )
        .await
        .unwrap();
    db.messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Event,
                text: "internal event".to_owned(),
                reply_to: None,
            },
            app.clock.now(),
        )
        .await
        .unwrap();

    let after = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(after.status, 200);
    assert_eq!(after.json()["rooms"][0]["lastId"], json!(said.id.get()));
    let state: State = after.read_as();
    assert_eq!(
        state.rooms[0]
            .last_id
            .map(opensecond_api::ids::MessageId::get),
        Some(said.id.get())
    );
    assert_eq!(
        state
            .chat
            .iter()
            .rev()
            .find(|m| !m.event)
            .map(|m| m.id.get()),
        Some(said.id.get())
    );
}

#[tokio::test]
async fn state_projects_persisted_supervision_hierarchy_budgets_and_calm_surfaces() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    for body in [
        json!({
            "id": "eng-lead",
            "name": "Eng Lead",
            "principal": "owner",
            "budgetLimitCents": 1000
        }),
        json!({
            "id": "qa-bot",
            "name": "QA Bot",
            "principal": "owner",
            "reportsTo": "eng-lead",
            "budgetLimitCents": 500
        }),
    ] {
        let resp = app
            .call(Call::post("/api/agents").token(&session).json(&body))
            .await;
        assert_eq!(resp.status, 200, "{}", resp.text);
    }

    let calm = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(calm.status, 200);
    let agents = calm.json()["agents"].as_array().unwrap().clone();
    let qa = agents.iter().find(|a| a["id"] == "qa-bot").unwrap();
    assert_eq!(qa["reportsTo"], "eng-lead");
    assert_eq!(qa["surface"], "team_drawer");
    assert_eq!(qa["drawerLead"], "eng-lead");
    assert_eq!(qa["budget"]["brake"], "ok");

    // Reaching 80% on eng-lead via child spend surfaces soft_warn while keeping qa-bot tucked.
    assert_eq!(
        app.call(
            Call::patch("/api/agents/qa-bot/supervision")
                .token(&session)
                .json(&json!({ "budgetSpentCents": 400 }))
        )
        .await
        .status,
        200
    );
    let warn = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(warn.status, 200);
    let warn_agents = warn.json()["agents"].as_array().unwrap().clone();
    let lead = warn_agents.iter().find(|a| a["id"] == "eng-lead").unwrap();
    assert_eq!(lead["budget"]["subtreeSpentCents"], 400);
    assert_eq!(lead["budget"]["utilizationPct"], 40);
    let qa = warn_agents.iter().find(|a| a["id"] == "qa-bot").unwrap();
    assert_eq!(qa["budget"]["brake"], "soft_warn");
    assert_eq!(qa["surface"], "team_drawer");

    // Reaching 100% triggers hard_brake and bubbles qa-bot to needs_you.
    assert_eq!(
        app.call(
            Call::patch("/api/agents/qa-bot/supervision")
                .token(&session)
                .json(&json!({ "budgetSpentCents": 500 }))
        )
        .await
        .status,
        200
    );
    let brake = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(brake.status, 200);
    let brake_agents = brake.json()["agents"].as_array().unwrap().clone();
    let qa = brake_agents.iter().find(|a| a["id"] == "qa-bot").unwrap();
    assert_eq!(qa["budget"]["brake"], "hard_brake");
    assert_eq!(qa["surface"], "needs_you");
}
