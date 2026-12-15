//! Multi-agent Channels (ADR 0045): making `#` and `🔒` Channels with their Agents, rosters,
//! stars and external connections over HTTP; every task's own Scope and its chat; and turns
//! routed between a Channel's Agents on their own lanes, with read cursors and the hop limit.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    reason = "integration tests assert HTTP responses and stored rows directly, in one story each"
)]

use std::time::Duration;

use opensecond_api::paths;
use opensecond_api::scopes::{ExternalConnection, ScopeView};
use opensecond_api::state::State;
use opensecond_api::task_message::{MessageTo, TaskMessageReply};
use opensecond_core::RoomId;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::message::{Author, HistoryQuery, Message};
use opensecond_core::task::Who;
use opensecond_db::{Database, NewTask};
use opensecond_server::services::agent_turns::SessionLane;
use serde_json::json;

use crate::common::{Call, TestApp};

fn scope_path(room: i64) -> String {
    format!("/api/rooms/{room}/scope")
}

async fn scribe(app: &TestApp, id: &str, name: &str) -> Agent {
    let db = Database::connect(&app.url).await.unwrap();
    db.agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse(id).unwrap(),
                name: name.to_owned(),
                room: RoomId::MAIN,
                ..Agent::main()
            },
            app.clock_now(),
        )
        .await
        .unwrap()
}

async fn messages(app: &TestApp, room: RoomId) -> Vec<Message> {
    let db = Database::connect(&app.url).await.unwrap();
    db.messages()
        .page(room, HistoryQuery::default())
        .await
        .unwrap()
}

/// Waits (up to 10 s) until `done` holds for `room`'s messages.
async fn until(app: &TestApp, room: RoomId, done: impl Fn(&[Message]) -> bool) -> Vec<Message> {
    for _ in 0..200 {
        let seen = messages(app, room).await;
        if done(&seen) {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "{room}'s messages never got there: {:#?}",
        messages(app, room).await
    );
}

#[tokio::test]
pub(crate) async fn channels_rosters_stars_and_external_connections() {
    let app = TestApp::new().await;
    // Every route needs a signed-in device.
    for call in [
        Call::post(paths::CHANNELS).json(&json!({ "name": "x" })),
        Call::get(&scope_path(1)),
        Call::put("/api/rooms/1/agents").json(&json!({ "agents": [] })),
        Call::put("/api/rooms/1/star"),
        Call::delete("/api/rooms/1/star"),
        Call::post("/api/rooms/1/external").json(&json!({ "address": "a@b.c" })),
        Call::delete("/api/external/1"),
    ] {
        assert_eq!(app.call(call).await.status, 401);
    }
    let session = app.sign_in().await;
    scribe(&app, "scribe", "Scribe").await;

    // A public Channel with the assistant active and the scribe on mention.
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "launch",
            "visibility": "public",
            "agents": [{ "agent": "main" }, { "agent": "scribe", "mode": "mention" }],
        })))
        .await
        .read_as();
    assert_eq!(made.visibility, "public");
    assert_eq!(made.kind, "ongoing");
    assert_eq!(made.space, 1);
    let modes: Vec<(&str, &str)> = made
        .agents
        .iter()
        .map(|a| (a.agent.as_str(), a.mode.as_str()))
        .collect();
    assert_eq!(modes, [("main", "active"), ("scribe", "mention")]);
    let channel = made.room.get();
    for bad in [
        json!({ "name": " " }),
        json!({ "name": "launch" }),
        json!({ "name": "other", "visibility": "secret" }),
        json!({ "name": "other", "agents": [{ "agent": "nobody" }] }),
        json!({ "name": "other", "agents": [{ "agent": "main", "mode": "loud" }] }),
        json!({ "agents": "no name" }),
    ] {
        assert_eq!(
            app.call(Call::post(paths::CHANNELS).token(&session).json(&bad))
                .await
                .status,
            400,
            "{bad}"
        );
    }
    // A private one, by default.
    let private: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "secret plans" })),
        )
        .await
        .read_as();
    assert_eq!(private.visibility, "private");
    assert_eq!(private.agents[0].agent, "main");

    let read: ScopeView = app
        .call(Call::get(&scope_path(channel)).token(&session))
        .await
        .read_as();
    assert_eq!(read, made);
    assert_eq!(
        app.call(Call::get(&scope_path(999)).token(&session))
            .await
            .status,
        404
    );

    // The roster: the assistant on listen, the scribe out, the Channel private.
    let agents_path = format!("/api/rooms/{channel}/agents");
    let changed: ScopeView = app
        .call(Call::put(&agents_path).token(&session).json(&json!({
            "agents": [{ "agent": "main", "mode": "listen" }],
            "visibility": "private",
        })))
        .await
        .read_as();
    assert_eq!(changed.visibility, "private");
    assert_eq!(changed.agents.len(), 1);
    assert_eq!(changed.agents[0].mode, "listen");
    for bad in [
        json!({ "agents": [{ "agent": "main", "lanePolicy": "per_agent" }] }),
        json!({ "agents": [{ "agent": "ghost" }] }),
        json!({ "agents": 3 }),
    ] {
        assert_eq!(
            app.call(Call::put(&agents_path).token(&session).json(&bad))
                .await
                .status,
            400,
            "{bad}"
        );
    }
    assert_eq!(
        app.call(
            Call::put("/api/rooms/999/agents")
                .token(&session)
                .json(&json!({ "agents": [] }))
        )
        .await
        .status,
        404
    );

    // Stars.
    let star_path = format!("/api/rooms/{channel}/star");
    let starred: ScopeView = app
        .call(Call::put(&star_path).token(&session))
        .await
        .read_as();
    assert!(starred.starred);
    let state: State = app
        .call(Call::get(paths::STATE).token(&session))
        .await
        .read_as();
    assert_eq!(
        state.starred.unwrap(),
        [opensecond_api::ids::RoomId::new(channel)]
    );
    let row = state.rooms.iter().find(|r| r.id.get() == channel).unwrap();
    assert_eq!(row.starred, Some(true));
    assert_eq!(row.visibility.as_deref(), Some("private"));
    assert_eq!(row.kind.as_deref(), Some("ongoing"));
    assert_eq!(row.agents.as_ref().unwrap()[0].mode, "listen");
    let unstarred: ScopeView = app
        .call(Call::delete(&star_path).token(&session))
        .await
        .read_as();
    assert!(!unstarred.starred);
    for call in [
        Call::put("/api/rooms/999/star"),
        Call::delete("/api/rooms/999/star"),
    ] {
        assert_eq!(app.call(call.token(&session)).await.status, 404);
    }

    // A guest in a Task's Scope, never in a Channel.
    let db = Database::connect(&app.url).await.unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Ship the deck".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let task_room = db.rooms().of_task(task.id).await.unwrap().unwrap().id.get();
    let guest: ExternalConnection = app
        .call(
            Call::post(&format!("/api/rooms/{task_room}/external"))
                .token(&session)
                .json(&json!({ "address": "dana@example.com", "name": "Dana" })),
        )
        .await
        .read_as();
    assert_eq!(guest.role, "thread_guest");
    let with_guest: ScopeView = app
        .call(Call::get(&scope_path(task_room)).token(&session))
        .await
        .read_as();
    assert_eq!(with_guest.kind, "bounded");
    assert_eq!(
        with_guest.external_connections,
        std::slice::from_ref(&guest)
    );
    for (room, body) in [
        (channel, json!({ "address": "dana@example.com" })),
        (task_room, json!({ "address": " " })),
        (task_room, json!({ "address": "x@y.z", "role": "boss" })),
        (task_room, json!({ "name": "no address" })),
    ] {
        assert_eq!(
            app.call(
                Call::post(&format!("/api/rooms/{room}/external"))
                    .token(&session)
                    .json(&body)
            )
            .await
            .status,
            400,
            "{body}"
        );
    }
    assert_eq!(
        app.call(
            Call::post("/api/rooms/999/external")
                .token(&session)
                .json(&json!({ "address": "a@b.c" }))
        )
        .await
        .status,
        404
    );
    let revoke = format!("/api/external/{}", guest.id);
    assert_eq!(
        app.call(Call::delete(&revoke).token(&session)).await.status,
        200
    );
    assert_eq!(
        app.call(Call::delete(&revoke).token(&session)).await.status,
        404
    );
}

#[tokio::test]
async fn every_task_has_a_scope_and_chats_in_it_like_a_channel() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Plan the offsite".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let page = app
        .call(
            Call::get(&paths::task(opensecond_api::ids::TaskId::new(
                task.id.get(),
            )))
            .token(&session),
        )
        .await
        .json();
    let scope = RoomId::new(
        page["threadRoom"]
            .as_i64()
            .expect("threadRoom is never null"),
    );

    // The person's reply on the task's page goes into its Scope, and the Scope's own turn
    // answers it there.
    app.assistant.answers(&[], Some("Booked the venue."));
    let reply: TaskMessageReply = app
        .call(
            Call::post(&paths::task_message(opensecond_api::ids::TaskId::new(
                task.id.get(),
            )))
            .token(&session)
            .json(&json!({ "text": "Find a venue" })),
        )
        .await
        .read_as();
    assert_eq!(reply.to, MessageTo::Assistant);
    let said = until(&app, scope, |m| {
        m.iter().any(|m| m.author == Author::Assistant)
    })
    .await;
    assert_eq!(said[0].text, "Find a venue");
    assert_eq!(said[0].author, Author::User);
    assert_eq!(said.last().unwrap().text, "Booked the venue.");
    let turn = app.assistant.turns().into_iter().last().unwrap();
    assert_eq!(turn.room, scope);
    assert_eq!(turn.lane, SessionLane::own(scope), "the Task's own lane");

    // The chat in the Task's Scope is the same pipeline: `POST /api/talk` in the room.
    app.assistant.answers(&[], Some("And the catering."));
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": scope.get(), "text": "Anything else?" }))
        )
        .await
        .status,
        200
    );
    until(&app, scope, |m| {
        m.iter().any(|m| m.text == "And the catering.")
    })
    .await;
    let history = db.tasks().history(task.id).await.unwrap();
    assert!(history.iter().any(|line| line.text == "Anything else?"));

    // A task made before every task had a Scope gets one when its page is read.
    let legacy = db
        .tasks()
        .create(
            NewTask {
                title: "Old one".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let old_scope = db.rooms().of_task(legacy.id).await.unwrap().unwrap();
    let conn = sea_orm::Database::connect(app.url.as_str()).await.unwrap();
    sea_orm::ConnectionTrait::execute_unprepared(
        &conn,
        &format!("DELETE FROM rooms WHERE id = {}", old_scope.id.get()),
    )
    .await
    .unwrap();
    conn.close().await.unwrap();
    assert!(db.rooms().of_task(legacy.id).await.unwrap().is_none());
    let page = app
        .call(
            Call::get(&paths::task(opensecond_api::ids::TaskId::new(
                legacy.id.get(),
            )))
            .token(&session),
        )
        .await
        .json();
    assert!(
        page["threadRoom"].as_i64().is_some(),
        "made when read: {page}"
    );
    assert!(db.rooms().of_task(legacy.id).await.unwrap().is_some());
    app.settle().await;
}

#[tokio::test]
async fn a_mention_runs_only_that_agent_on_its_lane_and_agents_stop_at_the_hop_limit() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    scribe(&app, "scribe", "Scribe").await;
    scribe(&app, "critic", "Critic").await;
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "desk",
            "visibility": "public",
            "agents": [
                { "agent": "main" },
                { "agent": "scribe", "mode": "mention" },
                { "agent": "critic", "mode": "mention" },
            ],
        })))
        .await
        .read_as();
    let room = RoomId::new(made.room.get());

    // The scribe is mentioned: it answers, alone, on its own lane; the active assistant stays
    // quiet for that message.
    app.assistant.answers(&[], Some("Noted."));
    assert_eq!(
        app.call(
            Call::post(paths::TALK)
                .token(&session)
                .json(&json!({ "room": room.get(), "text": "@scribe take notes" }))
        )
        .await
        .status,
        200
    );
    let said = until(&app, room, |m| m.iter().any(|m| m.text == "Noted.")).await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 1, "{turns:#?}");
    assert_eq!(
        turns[0].lane,
        SessionLane::Channel {
            room,
            agent: AgentId::parse("scribe").unwrap(),
        }
    );
    assert!(turns[0].prompt.contains("Owner: @scribe take notes"));
    let db = Database::connect(&app.url).await.unwrap();
    let trigger = said.iter().find(|m| m.author == Author::User).unwrap().id;
    let reply = said.iter().find(|m| m.text == "Noted.").unwrap().id;
    let hops = db.scopes().hops(&[reply]).await.unwrap();
    assert_eq!(hops[&reply], (AgentId::parse("scribe").unwrap(), 1));
    for _ in 0..100 {
        if db
            .scopes()
            .cursor(room, &AgentId::parse("scribe").unwrap())
            .await
            .unwrap()
            == Some(trigger)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        db.scopes()
            .cursor(room, &AgentId::parse("scribe").unwrap())
            .await
            .unwrap(),
        Some(trigger),
        "the cursor moved to the trigger once it replied"
    );

    // Two Agents that keep mentioning each other stop at the hop limit, with one line.
    app.assistant
        .answers(&[], Some("@scribe @critic over to you"));
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "@critic review it" })),
    )
    .await;
    let said = until(&app, room, |m| {
        m.iter()
            .any(|m| m.text == opensecond_agent_turn::AGENTS_PAUSED_LINE)
    })
    .await;
    let agent_replies = said
        .iter()
        .filter(|m| m.text == "@scribe @critic over to you")
        .count();
    assert_eq!(
        agent_replies,
        usize::try_from(opensecond_agent_turn::MAX_AGENT_HOPS).unwrap(),
        "{said:#?}"
    );
    app.settle().await;
}
