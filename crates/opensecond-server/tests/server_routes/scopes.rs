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
use opensecond_core::agents::{Agent, AgentId, AgentPrincipalKind};
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_core::message::{Author, HistoryQuery, Message};
use opensecond_core::session::Session;
use opensecond_core::task::Who;
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewSpace, NewTask};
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
                dm_room_id: Some(RoomId::MAIN),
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
    assert_eq!(
        turn.lane,
        ExecutionLaneKey::ThreadWork {
            thread_id: scope,
            agent_id: AgentId::MAIN,
        },
        "the Task's own lane"
    );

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

    // Phase 4: every task is 1:1 keyed on its thread room (`ON DELETE CASCADE`), so its page
    // exposes `threadRoom` immediately and deleting the room cascades the task.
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
    let page = app
        .call(
            Call::get(&paths::task(opensecond_api::ids::TaskId::new(
                legacy.id.get(),
            )))
            .token(&session),
        )
        .await
        .json();
    assert_eq!(
        page["threadRoom"].as_i64(),
        Some(old_scope.id.get()),
        "backed 1:1 by its thread room: {page}"
    );
    let conn = sea_orm::Database::connect(app.url.as_str()).await.unwrap();
    sea_orm::ConnectionTrait::execute_unprepared(
        &conn,
        &format!("DELETE FROM rooms WHERE id = {}", old_scope.id.get()),
    )
    .await
    .unwrap();
    conn.close().await.unwrap();
    assert!(db.rooms().of_task(legacy.id).await.unwrap().is_none());
    let deleted = app
        .call(
            Call::get(&paths::task(opensecond_api::ids::TaskId::new(
                legacy.id.get(),
            )))
            .token(&session),
        )
        .await;
    assert_eq!(deleted.status, 404);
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
        ExecutionLaneKey::Channel {
            scope_id: room,
            agent_id: AgentId::parse("scribe").unwrap(),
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

/// Reads a `/api/live` stream's named events as they come.
struct NamedEvents {
    body: axum::body::Body,
    buffer: String,
}

impl NamedEvents {
    async fn open(app: &TestApp, session: &Session, room: RoomId, v: u8) -> Self {
        let response = app
            .send(
                Call::get(&format!("/api/live?room={}&v={v}", room.get()))
                    .token(session)
                    .request(),
            )
            .await;
        assert_eq!(response.status(), 200);
        Self {
            body: response.into_body(),
            buffer: String::new(),
        }
    }

    /// The next named event: its name and its JSON.
    async fn next(&mut self) -> (String, serde_json::Value) {
        use http_body_util::BodyExt as _;
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let mut name = None;
                let mut data = Vec::new();
                for line in block.lines() {
                    if let Some(n) = line.strip_prefix("event: ") {
                        name = Some(n.to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data.push(d);
                    }
                }
                if let Some(name) = name
                    && !data.is_empty()
                {
                    return (name, serde_json::from_str(&data.join("\n")).unwrap());
                }
                continue;
            }
            let frame = tokio::time::timeout(Duration::from_secs(10), self.body.frame())
                .await
                .unwrap_or_else(|_| panic!("an event within 10 s"))
                .unwrap_or_else(|| panic!("the stream is open"))
                .unwrap();
            if let Ok(chunk) = frame.into_data() {
                self.buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    }

    /// Events up to and including the first that `last` matches.
    async fn until(
        &mut self,
        last: impl Fn(&str, &serde_json::Value) -> bool,
    ) -> Vec<(String, serde_json::Value)> {
        let mut seen = Vec::new();
        loop {
            let (name, data) = self.next().await;
            let done = last(&name, &data);
            seen.push((name, data));
            if done {
                return seen;
            }
        }
    }
}

#[tokio::test]
async fn another_agents_turn_streams_on_its_own_named_lane_to_v4_streams_only() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    scribe(&app, "analyst", "Research Analyst").await;
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "product-launch",
            "visibility": "public",
            "agents": [
                { "agent": "main" },
                { "agent": "analyst", "mode": "mention" },
            ],
        })))
        .await
        .read_as();
    let room = RoomId::new(made.room.get());
    let mut v4 = NamedEvents::open(&app, &session, room, 4).await;
    let mut v3 = NamedEvents::open(&app, &session, room, 3).await;
    assert_eq!(v4.next().await.0, "snapshot");
    assert_eq!(v3.next().await.0, "snapshot");

    app.assistant
        .answers(&["Reading files", "Comparing notes"], Some("Three risks."));
    app.assistant.hold();
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "@analyst size the risks" })),
    )
    .await;

    // Held at its first step: the v4 stream shows it on the Analyst's lane, by name.
    let running = v4
        .until(|name, data| name == "step" && data["doing"] == "Reading files")
        .await;
    let (_, step) = running.last().unwrap();
    assert_eq!(step["agentId"], "analyst");
    assert_eq!(step["agentName"], "Research Analyst");
    let lane_turn = step["turn"].as_u64().unwrap();
    assert!(
        running.iter().any(|(name, data)| name == "snapshot"
            && data["lanes"][0]["agentId"] == "analyst"
            && data["live"].is_null()),
        "{running:#?}"
    );
    // A v4 stream opened now starts with the running lane; a v3 one starts without it.
    let (name, snap) = NamedEvents::open(&app, &session, room, 4)
        .await
        .next()
        .await;
    assert_eq!(name, "snapshot");
    assert_eq!(snap["lanes"][0]["agentName"], "Research Analyst");
    assert_eq!(snap["lanes"][0]["doing"], "Reading files");
    let (_, old) = NamedEvents::open(&app, &session, room, 3)
        .await
        .next()
        .await;
    assert!(old.get("lanes").is_none(), "{old}");
    // The rooms list says which Agents are working where, for the sidebar's pulse.
    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", room.get()))
                .token(&session),
        )
        .await
        .read_as();
    let row = state
        .rooms
        .iter()
        .find(|r| r.id.get() == room.get())
        .unwrap();
    assert!(row.busy);
    assert_eq!(row.working, vec!["analyst".to_owned()]);

    app.assistant.release();
    let ended = v4.until(|name, _| name == "turn_end").await;
    let (_, end) = ended.last().unwrap();
    assert_eq!(end["turn"].as_u64(), Some(lane_turn));
    assert_eq!(end["agentId"], "analyst");
    assert_eq!(end["reason"], "replied");
    let (_, reply) = ended
        .iter()
        .find(|(name, data)| name == "chat_message" && data["message"]["text"] == "Three risks.")
        .unwrap();
    assert_eq!(reply["agentId"], "analyst");
    assert_eq!(reply["turn"].as_u64(), Some(lane_turn));
    assert_eq!(end["messageId"], reply["message"]["id"]);

    // The v3 stream got the reply but never the lane's steps or its end.
    let old = v3
        .until(|name, data| name == "chat_message" && data["message"]["text"] == "Three risks.")
        .await;
    assert!(
        old.iter()
            .all(|(name, _)| name == "chat_message" || name == "queue" || name == "rooms"),
        "{old:#?}"
    );
    app.settle().await;
}

#[tokio::test]
async fn the_rooms_own_turn_names_its_agent_on_the_stream() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let mut v4 = NamedEvents::open(&app, &session, RoomId::MAIN, 4).await;
    assert_eq!(v4.next().await.0, "snapshot");
    app.assistant.answers(&["Thinking it over"], Some("Hello."));
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": RoomId::MAIN.get(), "text": "Hi" })),
    )
    .await;
    let seen = v4.until(|name, _| name == "turn_end").await;
    // From the turn's start on (a step said before it, reading the message, may come first).
    let begun = seen
        .iter()
        .position(|(name, data)| name == "snapshot" && data["live"]["turn"].as_u64().is_some())
        .unwrap();
    for (name, data) in &seen[begun..] {
        if matches!(name.as_str(), "snapshot" | "step" | "turn_end") {
            assert_eq!(
                data["agentId"]
                    .as_str()
                    .or(data["live"]["agentId"].as_str()),
                Some("main"),
                "{name}: {data}"
            );
        }
    }
    assert!(seen.iter().any(|(name, _)| name == "step"), "{seen:#?}");
    app.settle().await;
}

async fn make_space_agent(
    db: &Database,
    id: &str,
    name: &str,
    home_space: SpaceId,
    principal_kind: AgentPrincipalKind,
    now: jiff::Timestamp,
) -> Agent {
    db.agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse(id).unwrap(),
                name: name.to_owned(),
                principal: if principal_kind == AgentPrincipalKind::ExternalPrincipal {
                    "Northwind Corp".to_owned()
                } else {
                    "owner".to_owned()
                },
                dm_room_id: Some(RoomId::MAIN),
                home_space,
                principal_kind,
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap()
}

#[tokio::test]
pub(crate) async fn space_scoped_roster_and_thread_guest_isolation() {
    let app = TestApp::new().await;
    // Unauthenticated callers are refused with 401 on canonical roster and guest endpoints.
    for call in [
        Call::put("/api/rooms/1/roster").json(&json!({ "agents": [] })),
        Call::post("/api/rooms/1/guests").json(&json!({ "agent": "eng-lead" })),
    ] {
        assert_eq!(app.call(call).await.status, 401);
    }

    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let eng = db
        .spaces()
        .create(
            &NewSpace {
                name: "Engineering".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let northwind = db
        .spaces()
        .create(
            &NewSpace {
                name: "Client Northwind".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();

    let helper = make_space_agent(
        &db,
        "personal-helper",
        "Personal Helper",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    let eng_lead = make_space_agent(
        &db,
        "eng-lead",
        "Engineering Lead",
        eng.id,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    let liaison = make_space_agent(
        &db,
        "northwind-liaison",
        "Northwind Liaison",
        northwind.id,
        AgentPrincipalKind::ExternalPrincipal,
        now,
    )
    .await;

    // Unknown rooms return 404.
    assert_eq!(
        app.call(
            Call::put("/api/rooms/999/roster")
                .token(&session)
                .json(&json!({ "agents": [] }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post("/api/rooms/999/guests")
                .token(&session)
                .json(&json!({ "agent": "eng-lead" }))
        )
        .await
        .status,
        404
    );

    // POST /api/channels rejects cross-Space and external-principal agents with 403.
    let bad_personal_ch = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "bad-personal",
            "agents": [{ "agent": eng_lead.id.as_str() }]
        })))
        .await;
    assert_eq!(bad_personal_ch.status, 403, "{}", bad_personal_ch.text);
    assert_eq!(
        bad_personal_ch.json()["code"],
        "cross_space_agent_forbidden"
    );

    let bad_eng_ch = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "bad-eng",
            "spaceId": eng.id.get(),
            "agents": [{ "agent": liaison.id.as_str() }]
        })))
        .await;
    assert_eq!(bad_eng_ch.status, 403, "{}", bad_eng_ch.text);
    assert_eq!(
        bad_eng_ch.json()["code"],
        "external_principal_channel_forbidden"
    );

    // Same-Space internal channel succeeds with Agent metadata populated.
    let eng_ch: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "eng-general",
            "spaceId": eng.id.get(),
            "agents": [{ "agent": eng_lead.id.as_str(), "mode": "active" }]
        })))
        .await
        .read_as();
    assert_eq!(eng_ch.space, eng.id.get());
    assert_eq!(eng_ch.agents[0].home_space, Some(eng.id.get()));

    let personal_ch: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "personal-desk",
            "agents": [{ "agent": "main" }, { "agent": helper.id.as_str(), "mode": "mention" }]
        })))
        .await
        .read_as();
    let roster_path = paths::room_roster(personal_ch.room);
    let legacy_path = format!("/api/rooms/{}/agents", personal_ch.room.get());
    let guests_path = paths::room_guests(personal_ch.room);

    // Reject cross-Space internal on PUT /api/rooms/{id}/roster -> 403 + atomic no-op.
    let cross_reject = app
        .call(Call::put(&roster_path).token(&session).json(&json!({
            "agents": [{ "agent": "main" }, { "agent": eng_lead.id.as_str() }]
        })))
        .await;
    assert_eq!(cross_reject.status, 403, "{}", cross_reject.text);
    assert_eq!(cross_reject.json()["code"], "cross_space_agent_forbidden");

    // Reject external principal on both /roster and /agents -> 403.
    for path in [&roster_path, &legacy_path] {
        let ext_reject = app
            .call(Call::put(path).token(&session).json(&json!({
                "agents": [{ "agent": liaison.id.as_str() }]
            })))
            .await;
        assert_eq!(ext_reject.status, 403, "{path}: {}", ext_reject.text);
        assert_eq!(
            ext_reject.json()["code"],
            "external_principal_channel_forbidden"
        );
    }

    // Reject thread_guest role or guest invite on ongoing Channel -> 400 (guest_in_channel).
    let guest_in_ch = app
        .call(Call::put(&roster_path).token(&session).json(&json!({
            "agents": [{ "agent": liaison.id.as_str(), "role": "thread_guest" }]
        })))
        .await;
    assert_eq!(guest_in_ch.status, 400, "{}", guest_in_ch.text);
    assert_eq!(guest_in_ch.json()["code"], "guest_in_channel");

    let post_guest_in_ch = app
        .call(
            Call::post(&guests_path)
                .token(&session)
                .json(&json!({ "agent": liaison.id.as_str() })),
        )
        .await;
    assert_eq!(post_guest_in_ch.status, 400, "{}", post_guest_in_ch.text);
    assert_eq!(post_guest_in_ch.json()["code"], "guest_in_channel");

    // Same-Space update on /roster succeeds (`200`).
    let ok_update = app
        .call(Call::put(&roster_path).token(&session).json(&json!({
            "agents": [{ "agent": "main" }, { "agent": helper.id.as_str(), "mode": "listen" }]
        })))
        .await;
    assert_eq!(ok_update.status, 200, "{}", ok_update.text);

    // Non-task bounded Thread accepts cross-Space and external guests via POST /api/rooms/{id}/guests & PUT /roster.
    let thread = db
        .scopes()
        .create_thread(
            RoomId::new(personal_ch.room.get()),
            "Northwind Partner Thread",
            now,
        )
        .await
        .unwrap();
    let thread_guests_url = paths::room_guests(opensecond_api::ids::RoomId::new(thread.id.get()));
    let invited = app
        .call(
            Call::post(&thread_guests_url)
                .token(&session)
                .json(&json!({ "agent": liaison.id.as_str() })),
        )
        .await;
    assert_eq!(invited.status, 200, "{}", invited.text);
    let invited_view: ScopeView = invited.read_as();
    let guest_row = invited_view
        .agents
        .iter()
        .find(|a| a.agent == liaison.id.as_str())
        .unwrap();
    assert_eq!(guest_row.role, "thread_guest");
    assert_eq!(guest_row.lane_policy, "per_channel");
    assert_eq!(guest_row.home_space, Some(northwind.id.get()));
    assert_eq!(
        guest_row.principal_kind,
        Some(opensecond_api::agents::AgentPrincipalKind::ExternalPrincipal)
    );

    // Task Thread accepts PUT /api/rooms/{id}/roster mixing member + thread_guest, but rejects per_agent on guests.
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Engineering Joint Review".to_owned(),
                room: Some(RoomId::new(eng_ch.room.get())),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let task_room = db.rooms().of_task(task.id).await.unwrap().unwrap();
    let task_roster_url = paths::room_roster(opensecond_api::ids::RoomId::new(task_room.id.get()));
    assert_eq!(
        app.call(Call::put(&task_roster_url).token(&session).json(&json!({
            "agents": [{ "agent": liaison.id.as_str(), "role": "thread_guest", "lanePolicy": "per_agent" }]
        })))
        .await
        .status,
        400
    );
    let task_updated = app
        .call(Call::put(&task_roster_url).token(&session).json(&json!({
            "agents": [
                { "agent": eng_lead.id.as_str(), "mode": "active" },
                { "agent": liaison.id.as_str(), "role": "thread_guest", "mode": "mention" }
            ]
        })))
        .await;
    assert_eq!(task_updated.status, 200, "{}", task_updated.text);
}

#[tokio::test]
pub(crate) async fn chief_of_staff_joins_shared_space_channel_while_others_stay_isolated() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let eng = db
        .spaces()
        .create(
            &NewSpace {
                name: "Engineering".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let northwind = db
        .spaces()
        .create(
            &NewSpace {
                name: "Client Northwind".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let helper = make_space_agent(
        &db,
        "personal-helper",
        "Personal Helper",
        SpaceId::PERSONAL,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    let eng_lead = make_space_agent(
        &db,
        "eng-lead",
        "Engineering Lead",
        eng.id,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    let liaison = make_space_agent(
        &db,
        "northwind-liaison",
        "Northwind Liaison",
        northwind.id,
        AgentPrincipalKind::ExternalPrincipal,
        now,
    )
    .await;

    let created = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "general",
            "spaceId": eng.id.get(),
            "agents": [{ "agent": "main", "mode": "active" }]
        })))
        .await;
    assert_eq!(created.status, 200, "{}", created.text);
    let channel: ScopeView = created.read_as();
    assert_eq!(channel.space, eng.id.get());
    assert!(channel.agents.iter().any(|a| a.agent == "main"));

    let legacy_agents_path = format!("/api/rooms/{}/agents", channel.room.get());
    let updated = app
        .call(Call::put(&legacy_agents_path).token(&session).json(&json!({
            "agents": [
                { "agent": "main", "mode": "active" },
                { "agent": eng_lead.id.as_str(), "mode": "listen" }
            ]
        })))
        .await;
    assert_eq!(updated.status, 200, "{}", updated.text);
    let updated_view: ScopeView = updated.read_as();
    assert_eq!(updated_view.agents.len(), 2);
    assert!(
        updated_view
            .agents
            .iter()
            .any(|a| a.agent == "main" && a.mode == "active")
    );
    assert!(
        updated_view
            .agents
            .iter()
            .any(|a| a.agent == eng_lead.id.as_str() && a.mode == "listen")
    );

    let scope_url = paths::room_scope(channel.room);
    let fetched: ScopeView = app
        .call(Call::get(&scope_url).token(&session))
        .await
        .read_as();
    assert_eq!(fetched.agents.len(), 2);

    let cross_space = app
        .call(
            Call::put(&legacy_agents_path)
                .token(&session)
                .json(&json!({ "agents": [{ "agent": helper.id.as_str() }] })),
        )
        .await;
    assert_eq!(cross_space.status, 403, "{}", cross_space.text);
    assert_eq!(cross_space.json()["code"], "cross_space_agent_forbidden");

    let ext_reject = app
        .call(
            Call::put(&legacy_agents_path)
                .token(&session)
                .json(&json!({ "agents": [{ "agent": liaison.id.as_str() }] })),
        )
        .await;
    assert_eq!(ext_reject.status, 403, "{}", ext_reject.text);
    assert_eq!(
        ext_reject.json()["code"],
        "external_principal_channel_forbidden"
    );
}

#[tokio::test]
pub(crate) async fn delete_channel_enforces_guards_stops_turns_and_cascades() {
    use opensecond_api::rooms::RoomsChangeKind;

    let app = TestApp::new().await;
    // Unauthenticated requests are rejected with 401.
    assert_eq!(
        app.call(Call::delete(&paths::room(
            opensecond_api::ids::RoomId::new(2)
        )))
        .await
        .status,
        401
    );

    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    // Missing or invalid room id returns 404.
    assert_eq!(
        app.call(Call::delete("/api/rooms/0").token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::delete("/api/rooms/999999").token(&session))
            .await
            .status,
        404
    );

    // Main cannot be deleted (403).
    let main_refused = app
        .call(Call::delete(&paths::room(opensecond_api::ids::RoomId::new(1))).token(&session))
        .await;
    assert_eq!(main_refused.status, 403, "{}", main_refused.text);
    assert_eq!(main_refused.json()["code"], "main_room_protected");
    assert!(db.rooms().get(RoomId::MAIN).await.unwrap().is_some());

    // Configured agent primary room cannot be deleted (403).
    let agent = scribe(&app, "reviewer", "Reviewer").await;
    let agent_room = agent.dm_room_id.unwrap();
    let agent_refused = app
        .call(
            Call::delete(&paths::room(opensecond_api::ids::RoomId::new(
                agent_room.get(),
            )))
            .token(&session),
        )
        .await;
    assert_eq!(agent_refused.status, 403, "{}", agent_refused.text);
    assert_eq!(agent_refused.json()["code"], "agent_room_protected");
    assert!(db.rooms().get(agent_room).await.unwrap().is_some());

    // Family room cannot be deleted (403).
    let family = db.family().home_room("alex", now).await.unwrap();
    let family_refused = app
        .call(
            Call::delete(&paths::room(opensecond_api::ids::RoomId::new(
                family.id.get(),
            )))
            .token(&session),
        )
        .await;
    assert_eq!(family_refused.status, 403, "{}", family_refused.text);
    assert_eq!(family_refused.json()["code"], "family_room_protected");

    // Create a channel with a message, star, task, and bounded child thread.
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "temporary-work",
            "visibility": "private",
            "agents": [{ "agent": "main" }],
        })))
        .await
        .read_as();
    let room_id = RoomId::new(made.room.get());
    let room_url = paths::room(made.room);
    app.call(Call::put(&format!("/api/rooms/{}/star", room_id.get())).token(&session))
        .await;
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room_id.get(), "text": "hello channel" })),
    )
    .await;
    app.settle().await;

    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Kept task".to_owned(),
                room: Some(room_id),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let thread = db.rooms().of_task(task.id).await.unwrap().unwrap();

    // Deleting a bounded task thread directly is refused (400).
    let thread_refused = app
        .call(
            Call::delete(&paths::room(opensecond_api::ids::RoomId::new(
                thread.id.get(),
            )))
            .token(&session),
        )
        .await;
    assert_eq!(thread_refused.status, 400, "{}", thread_refused.text);
    assert_eq!(thread_refused.json()["code"], "task_thread_not_channel");

    // Subscribe to rooms broadcast before deleting.
    let mut rx = app.state.rooms().events().subscribe();

    let deleted = app.call(Call::delete(&room_url).token(&session)).await;
    assert_eq!(deleted.status, 200, "{}", deleted.text);
    assert_eq!(deleted.json()["ok"], true);

    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("rooms deleted event")
        .expect("broadcast open");
    assert_eq!(event.room.get(), room_id.get());
    assert_eq!(event.kind, RoomsChangeKind::Deleted);
    assert_eq!(event.name, "temporary-work");

    // State no longer includes the deleted room and falls back cleanly when asked for it.
    let state: State = app
        .call(
            Call::get("/api/state")
                .query(&format!("room={}", room_id.get()))
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(state.room.get(), RoomId::MAIN.get());
    assert!(!state.rooms.iter().any(|r| r.id.get() == room_id.get()));

    // Scope route returns 404 and scope snapshot / audience drop the room.
    assert_eq!(
        app.call(Call::get(&scope_path(room_id.get())).token(&session))
            .await
            .status,
        404
    );
    let snapshot = app.state.agent_turns().scopes().snapshot().await.unwrap();
    assert!(!snapshot.metas.contains_key(&room_id));
    assert!(!snapshot.stored.contains_key(&room_id));

    // Bounded child thread and its thread_work cascade with the deleted channel.
    assert!(db.tasks().get(task.id).await.unwrap().is_none());
    assert!(db.rooms().get(thread.id).await.unwrap().is_none());

    // Archived channel can also be permanently deleted.
    let archived_ch: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "old-channel",
            "visibility": "public",
            "agents": [{ "agent": "main" }],
        })))
        .await
        .read_as();
    let archived_id = RoomId::new(archived_ch.room.get());
    db.rooms()
        .set_archived(archived_id, Some(now))
        .await
        .unwrap();
    let del_archived = app
        .call(Call::delete(&paths::room(archived_ch.room)).token(&session))
        .await;
    assert_eq!(del_archived.status, 200, "{}", del_archived.text);
    assert!(db.rooms().get(archived_id).await.unwrap().is_none());
}

#[tokio::test]
async fn main_and_peers_read_each_other_symmetrically_with_channel_context() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    scribe(&app, "architect", "Architect").await;
    scribe(&app, "designer", "Product Designer").await;
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "eng",
            "visibility": "public",
            "agents": [
                { "agent": "main", "mode": "active" },
                { "agent": "architect", "mode": "listen" },
                { "agent": "designer", "mode": "mention" },
            ],
        })))
        .await
        .read_as();
    let room = RoomId::new(made.room.get());

    // Turn 1: User asks @architect only -> Architect runs and Main stays quiet.
    app.assistant
        .answers_sequence(&[Some("Use SQLite WAL mode.")]);
    app.call(
        Call::post(paths::TALK).token(&session).json(
            &json!({ "room": room.get(), "text": "@architect what database should we use?" }),
        ),
    )
    .await;
    until(&app, room, |m| {
        m.iter().any(|m| m.text == "Use SQLite WAL mode.")
    })
    .await;
    app.settle().await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 1, "{turns:#?}");
    assert_eq!(
        turns[0].lane,
        ExecutionLaneKey::Channel {
            scope_id: room,
            agent_id: AgentId::parse("architect").unwrap(),
        }
    );
    assert!(
        turns[0].prompt.contains(
            "Shared channel #eng — teammates here: Architect (Smart), Product Designer (Mention), Main (Active). You are Architect."
        ),
        "{}",
        turns[0].prompt
    );
    assert!(turns[0].prompt.contains("NO_REPLY"), "{}", turns[0].prompt);
    assert!(turns[0].allow_no_reply);

    // Turn 2: User follows up without @mention -> Main answers and sees both the skipped user
    // message and Architect's reply, labelled by speaker name.
    app.assistant
        .answers_sequence(&[Some("Sounds good, starting the WAL setup.")]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "Great, let's build it" })),
    )
    .await;
    until(&app, room, |m| {
        m.iter()
            .any(|m| m.text == "Sounds good, starting the WAL setup.")
    })
    .await;
    app.settle().await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 2, "{turns:#?}");
    let main_prompt = &turns[1].prompt;
    assert!(
        main_prompt.contains(
            "Shared channel #eng — teammates here: Architect (Smart), Product Designer (Mention), Main (Active). You are Main."
        ),
        "{main_prompt}"
    );
    assert!(
        main_prompt.contains("[eng] Earlier messages here since you last read, oldest first:"),
        "{main_prompt}"
    );
    assert!(
        main_prompt.contains("Owner: @architect what database should we use?"),
        "{main_prompt}"
    );
    assert!(
        main_prompt.contains("Architect: Use SQLite WAL mode."),
        "{main_prompt}"
    );
    assert!(
        main_prompt.contains("Great, let's build it"),
        "{main_prompt}"
    );
    assert!(turns[1].allow_no_reply);

    // Turn 3: Consecutive turn with no unseen intermediate messages stays free of slice noise.
    app.assistant.answers_sequence(&[Some("No blockers.")]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "Any blockers?" })),
    )
    .await;
    until(&app, room, |m| m.iter().any(|m| m.text == "No blockers.")).await;
    app.settle().await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 3, "{turns:#?}");
    assert!(
        !turns[2]
            .prompt
            .contains("Earlier messages here since you last read"),
        "{}",
        turns[2].prompt
    );

    // Turn 4: Mentioning Product Designer shows Owner, Architect, AND Main (never generic Assistant).
    app.assistant.answers_sequence(&[Some("Looks clear.")]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "@product-designer what do you think?" })),
    )
    .await;
    until(&app, room, |m| m.iter().any(|m| m.text == "Looks clear.")).await;
    app.settle().await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 4, "{turns:#?}");
    let designer_prompt = &turns[3].prompt;
    assert!(
        designer_prompt.contains("Architect: Use SQLite WAL mode."),
        "{designer_prompt}"
    );
    assert!(
        designer_prompt.contains("Main: Sounds good, starting the WAL setup."),
        "{designer_prompt}"
    );
    assert!(
        designer_prompt.contains("Main: No blockers."),
        "{designer_prompt}"
    );
    assert!(!designer_prompt.contains("Assistant:"), "{designer_prompt}");
}

#[tokio::test]
async fn explicit_multi_mention_wakes_all_mentioned_smart_agents() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    scribe(&app, "architect", "Architect").await;
    scribe(&app, "designer", "Product Designer").await;
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "review",
            "visibility": "public",
            "agents": [
                { "agent": "main", "mode": "active" },
                { "agent": "architect", "mode": "listen" },
                { "agent": "designer", "mode": "listen" },
            ],
        })))
        .await
        .read_as();
    let room = RoomId::new(made.room.get());

    app.assistant
        .answers_sequence(&[Some("Arch OK."), Some("Design OK.")]);
    app.call(
        Call::post(paths::TALK).token(&session).json(
            &json!({ "room": room.get(), "text": "@architect @product-designer review this" }),
        ),
    )
    .await;
    until(&app, room, |m| {
        m.iter().any(|m| m.text == "Arch OK.") && m.iter().any(|m| m.text == "Design OK.")
    })
    .await;
    app.settle().await;
    let mut ran: Vec<String> = app
        .assistant
        .turns()
        .into_iter()
        .map(|t| t.lane.agent().as_str().to_owned())
        .collect();
    ran.sort();
    assert_eq!(ran, vec!["architect", "designer"]);
}

#[tokio::test]
async fn no_reply_is_suppressed_silently_on_peer_and_multi_agent_own_lanes() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    scribe(&app, "architect", "Architect").await;
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "quiet-test",
            "visibility": "public",
            "agents": [
                { "agent": "main", "mode": "active" },
                { "agent": "architect", "mode": "mention" },
            ],
        })))
        .await
        .read_as();
    let room = RoomId::new(made.room.get());
    let mut v4 = NamedEvents::open(&app, &session, room, 4).await;
    assert_eq!(v4.next().await.0, "snapshot");

    // 1. Peer lane answers with padded NO_REPLY: no message stored, no chat_message bubble, cursor advances.
    app.assistant.answers_sequence(&[Some("  NO_REPLY \n")]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "@architect check this quietly" })),
    )
    .await;
    let peer_events = v4
        .until(|name, data| name == "turn_end" && data["agentId"] == "architect")
        .await;
    assert_eq!(
        peer_events.last().unwrap().1["reason"].as_str(),
        Some("no_reply")
    );
    assert!(
        !peer_events.iter().any(|(name, data)| {
            name == "chat_message"
                && data["message"]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("NO_REPLY"))
        }),
        "{peer_events:#?}"
    );
    app.settle().await;
    let db = Database::connect(&app.url).await.unwrap();
    let stored = messages(&app, room).await;
    assert!(
        !stored.iter().any(|m| m.text.contains("NO_REPLY")),
        "{stored:#?}"
    );
    let peer_trigger = stored.last().unwrap().id;
    assert_eq!(
        db.scopes()
            .cursor(room, &AgentId::parse("architect").unwrap())
            .await
            .unwrap(),
        Some(peer_trigger)
    );

    // 2. Multi-agent own lane answers NO_REPLY: suppressed silently and cursor advances.
    app.assistant.answers_sequence(&[Some("NO_REPLY")]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "Just noting this down" })),
    )
    .await;
    let own_events = v4
        .until(|name, data| name == "turn_end" && data["agentId"] == "main")
        .await;
    assert_eq!(
        own_events.last().unwrap().1["reason"].as_str(),
        Some("no_reply")
    );
    assert!(
        !own_events.iter().any(|(name, data)| {
            name == "chat_message"
                && data["message"]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("NO_REPLY"))
        }),
        "{own_events:#?}"
    );
    app.settle().await;
    let stored = messages(&app, room).await;
    assert!(
        !stored.iter().any(|m| m.text.contains("NO_REPLY")),
        "{stored:#?}"
    );
    let own_trigger = stored.last().unwrap().id;
    assert_eq!(
        db.scopes().cursor(room, &AgentId::MAIN).await.unwrap(),
        Some(own_trigger)
    );

    // 3. Follow-up turn for Main does not re-read the already-seen NO_REPLY trigger.
    app.assistant.answers_sequence(&[Some("Got it.")]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "Next topic" })),
    )
    .await;
    until(&app, room, |m| m.iter().any(|m| m.text == "Got it.")).await;
    app.settle().await;
    let turns = app.assistant.turns();
    assert!(
        !turns
            .last()
            .unwrap()
            .prompt
            .contains("Just noting this down"),
        "{}",
        turns.last().unwrap().prompt
    );
    assert!(turns.iter().all(|t| t.allow_no_reply));
}

#[tokio::test]
async fn agent_handoff_to_main_sees_peer_reply_and_ignores_backtick_mentions() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    scribe(&app, "architect", "Architect").await;
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "handoff",
            "visibility": "public",
            "agents": [
                { "agent": "main", "mode": "active" },
                { "agent": "architect", "mode": "mention" },
            ],
        })))
        .await
        .read_as();
    let room = RoomId::new(made.room.get());

    app.assistant.answers_sequence(&[
        Some("@architect please confirm the API boundary."),
        Some("@main boundary is clean; ship it."),
        Some("Confirmed with `@architect` — shipping now."),
    ]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": room.get(), "text": "Can we ship?" })),
    )
    .await;
    until(&app, room, |m| {
        m.iter()
            .any(|m| m.text == "Confirmed with `@architect` — shipping now.")
    })
    .await;
    // Allow brief moment to ensure backtick `@architect` does not trigger a 4th turn.
    tokio::time::sleep(Duration::from_millis(200)).await;
    app.settle().await;

    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 3, "{turns:#?}");
    assert!(
        turns[2]
            .prompt
            .contains("Architect: @main boundary is clean; ship it."),
        "{}",
        turns[2].prompt
    );
}

#[tokio::test]
async fn single_agent_room_keeps_zero_extra_prompt_overhead() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    app.assistant.answers_sequence(&[Some("Hello there.")]);
    app.call(
        Call::post(paths::TALK)
            .token(&session)
            .json(&json!({ "room": RoomId::MAIN.get(), "text": "Hi" })),
    )
    .await;
    until(&app, RoomId::MAIN, |m| {
        m.iter().any(|m| m.text == "Hello there.")
    })
    .await;
    app.settle().await;
    let turns = app.assistant.turns();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].prompt, "Hi");
    assert!(!turns[0].allow_no_reply);
}

#[tokio::test]
pub(crate) async fn patch_room_updates_channel_enforces_guards_space_isolation_and_sse() {
    use opensecond_api::canonical_threads::ThreadDetail;
    use opensecond_api::node::NodeCardResponse;
    use opensecond_api::rooms::{RoomUpdateResponse, RoomsChangeKind};
    use opensecond_api::spaces::SpaceView;

    let app = TestApp::new().await;
    // 401 unauthenticated.
    assert_eq!(
        app.call(
            Call::patch(&paths::room(opensecond_api::ids::RoomId::new(2)))
                .json(&json!({ "name": "Nope" }))
        )
        .await
        .status,
        401
    );

    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    // 404 invalid or missing room id.
    for path in ["/api/rooms/0", "/api/rooms/abc", "/api/rooms/999999"] {
        assert_eq!(
            app.call(
                Call::patch(path)
                    .token(&session)
                    .json(&json!({ "name": "Missing" }))
            )
            .await
            .status,
            404,
            "{path}"
        );
    }

    // 403 protected rooms: Main, configured agent DM room, family room.
    let main_refused = app
        .call(
            Call::patch(&paths::room(opensecond_api::ids::RoomId::new(1)))
                .token(&session)
                .json(&json!({ "name": "Home" })),
        )
        .await;
    assert_eq!(main_refused.status, 403, "{}", main_refused.text);
    assert_eq!(main_refused.json()["code"], "main_room_protected");

    let specialist = scribe(&app, "specialist", "Specialist").await;
    let agent_room = specialist.dm_room_id.unwrap();
    let agent_refused = app
        .call(
            Call::patch(&paths::room(opensecond_api::ids::RoomId::new(
                agent_room.get(),
            )))
            .token(&session)
            .json(&json!({ "name": "Renamed DM" })),
        )
        .await;
    assert_eq!(agent_refused.status, 403, "{}", agent_refused.text);
    assert_eq!(agent_refused.json()["code"], "agent_room_protected");

    let family = db.family().home_room("morgan", now).await.unwrap();
    let family_refused = app
        .call(
            Call::patch(&paths::room(opensecond_api::ids::RoomId::new(
                family.id.get(),
            )))
            .token(&session)
            .json(&json!({ "name": "Renamed Family" })),
        )
        .await;
    assert_eq!(family_refused.status, 403, "{}", family_refused.text);
    assert_eq!(family_refused.json()["code"], "family_room_protected");

    // Subscribe to rooms SSE broadcast before creating and updating.
    let mut rx = app.state.rooms().events().subscribe();

    // Pure Space-linked channel creation (no projectSet or project_id needed).
    let made: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "platform",
            "visibility": "public",
            "agents": [{ "agent": "main" }],
        })))
        .await
        .read_as();
    let room_id = RoomId::new(made.room.get());
    let room_url = paths::room(made.room);
    let created_ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("rooms created event")
        .expect("broadcast open");
    assert_eq!(created_ev.room.get(), room_id.get());
    assert_eq!(created_ev.kind, RoomsChangeKind::Created);
    assert_eq!(created_ev.space_id, Some(SpaceId::PERSONAL.get()));

    // Create a second channel to test case-insensitive duplicate collision.
    app.call(Call::post(paths::CHANNELS).token(&session).json(&json!({
        "name": "billing",
        "visibility": "private",
        "agents": [{ "agent": "main" }],
    })))
    .await;
    drop(
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("billing created event")
            .expect("broadcast open"),
    );

    // Create a bounded task thread and a non-task bounded thread under the channel.
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Track migration".to_owned(),
                room: Some(room_id),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let task_thread = db.rooms().of_task(task.id).await.unwrap().unwrap();
    let plain_thread = db
        .scopes()
        .create_thread(room_id, "Side thread", now)
        .await
        .unwrap();

    // 400 validation cases.
    let too_long_name = "a".repeat(121);
    let too_long_desc = "x".repeat(1501);
    for bad_body in [
        json!({}),
        json!({ "name": "" }),
        json!({ "name": "   " }),
        json!({ "name": too_long_name }),
        json!({ "name": "bad\nname" }),
        json!({ "name": "BILLING" }),
        json!({ "description": "   " }),
        json!({ "description": too_long_desc }),
        json!({ "spaceId": 0 }),
        json!({ "spaceId": 999_999 }),
        json!({ "projectId": 999_999 }),
    ] {
        let res = app
            .call(Call::patch(&room_url).token(&session).json(&bad_body))
            .await;
        assert_eq!(res.status, 400, "{bad_body}: {}", res.text);
    }

    // 400 on bounded task thread and non-task bounded thread.
    for bounded_id in [task_thread.id, plain_thread.id] {
        let res = app
            .call(
                Call::patch(&paths::room(opensecond_api::ids::RoomId::new(
                    bounded_id.get(),
                )))
                .token(&session)
                .json(&json!({ "name": "Blocked" })),
            )
            .await;
        assert_eq!(res.status, 400, "{}", res.text);
        assert_eq!(res.json()["code"], "task_thread_not_channel");
    }

    // 200 rename + case-only self-rename + SSE reflection + state/scope parity.
    let renamed: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "name": "Platform Core" })),
        )
        .await
        .read_as();
    assert_eq!(renamed.name, "Platform Core");
    assert_eq!(renamed.space_id, SpaceId::PERSONAL.get());
    assert!(!renamed.archived);
    let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("rooms updated event")
        .expect("broadcast open");
    assert_eq!(ev.kind, RoomsChangeKind::Updated);
    assert_eq!(ev.name, "Platform Core");
    assert_eq!(ev.space_id, Some(SpaceId::PERSONAL.get()));

    let self_case: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "name": "platform core" })),
        )
        .await
        .read_as();
    assert_eq!(self_case.name, "platform core");
    drop(
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("self case event")
            .expect("broadcast open"),
    );

    let scope: ScopeView = app
        .call(Call::get(&scope_path(room_id.get())).token(&session))
        .await
        .read_as();
    assert_eq!(scope.name, "platform core");

    // Description card set & clear.
    let with_desc: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "description": "  Core runtime discussions  " })),
        )
        .await
        .read_as();
    assert_eq!(
        with_desc.description.as_deref(),
        Some("Core runtime discussions")
    );
    drop(
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("description set event")
            .expect("broadcast open"),
    );
    let card: NodeCardResponse = app
        .call(Call::get(&paths::room_card(made.room)).token(&session))
        .await
        .read_as();
    assert_eq!(
        card.card.as_ref().map(|c| c.summary.as_str()),
        Some("Core runtime discussions")
    );

    let cleared_desc: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "description": null })),
        )
        .await
        .read_as();
    assert!(cleared_desc.description.is_none());
    drop(
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("description clear event")
            .expect("broadcast open"),
    );
    let card_after: NodeCardResponse = app
        .call(Call::get(&paths::room_card(made.room)).token(&session))
        .await
        .read_as();
    assert!(card_after.card.is_none());

    // Create a Shared Space via POST /api/spaces.
    let shared_space: SpaceView = app
        .call(
            Call::post(paths::SPACES)
                .token(&session)
                .json(&json!({ "name": "Engineering" })),
        )
        .await
        .read_as();

    // Moving a channel with a Personal-Space specialist fails atomically with 403.
    app.call(
        Call::put(&paths::room_roster(made.room))
            .token(&session)
            .json(&json!({
                "agents": [{ "agent": "main" }, { "agent": "specialist", "mode": "mention" }]
            })),
    )
    .await;
    let isolated_refusal = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "spaceId": shared_space.id })),
        )
        .await;
    assert_eq!(isolated_refusal.status, 403, "{}", isolated_refusal.text);
    assert_eq!(
        isolated_refusal.json()["code"],
        "cross_space_agent_forbidden"
    );
    assert_eq!(
        db.scopes().meta(room_id).await.unwrap().unwrap().space,
        SpaceId::PERSONAL
    );

    // Once only `main` is on the roster, moving to the Shared Space succeeds and cascades.
    app.call(
        Call::put(&paths::room_roster(made.room))
            .token(&session)
            .json(&json!({ "agents": [{ "agent": "main" }] })),
    )
    .await;
    let moved: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "spaceId": shared_space.id })),
        )
        .await
        .read_as();
    assert_eq!(moved.space_id, shared_space.id);
    let moved_ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("rooms moved event")
        .expect("broadcast open");
    assert_eq!(moved_ev.kind, RoomsChangeKind::Updated);
    assert_eq!(moved_ev.space_id, Some(shared_space.id));
    assert_eq!(
        db.scopes()
            .meta(task_thread.id)
            .await
            .unwrap()
            .unwrap()
            .space
            .get(),
        shared_space.id
    );
    assert_eq!(
        db.scopes()
            .meta(plain_thread.id)
            .await
            .unwrap()
            .unwrap()
            .space
            .get(),
        shared_space.id
    );

    // Optional legacy project link & clear (plus verifying POST /api/settings projectSet still works).
    let project_id = db
        .projects()
        .set(
            None,
            opensecond_core::task::board::ProjectChange {
                name: Some("LegacyProj".to_owned()),
                ..opensecond_core::task::board::ProjectChange::default()
            },
            now,
        )
        .await
        .unwrap();
    let linked: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "projectId": project_id.get() })),
        )
        .await
        .read_as();
    assert_eq!(
        linked.project_id.map(opensecond_api::ids::ProjectId::get),
        Some(project_id.get())
    );
    assert_eq!(linked.project_name.as_deref(), Some("LegacyProj"));
    drop(
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("project linked event")
            .expect("broadcast open"),
    );

    let unlinked: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "projectId": null })),
        )
        .await
        .read_as();
    assert!(unlinked.project_id.is_none());
    assert!(unlinked.project_name.is_none());
    drop(
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("project unlinked event")
            .expect("broadcast open"),
    );

    let settings_res = app
        .call(Call::post(paths::SETTINGS).token(&session).json(&json!({
            "projectSet": { "id": project_id.get(), "status": "paused" }
        })))
        .await;
    assert_eq!(settings_res.status, 200, "{}", settings_res.text);

    // Archive and restore via PATCH /api/rooms/{id} emit SSE and reflect in /api/state.
    let archived: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "archived": true })),
        )
        .await
        .read_as();
    assert!(archived.archived);
    let arch_ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("archived event")
        .expect("broadcast open");
    assert_eq!(arch_ev.kind, RoomsChangeKind::Archived);
    assert!(arch_ev.archived);
    let state_archived: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let row = state_archived
        .rooms
        .iter()
        .find(|r| r.id.get() == room_id.get())
        .expect("archived room row");
    assert!(!row.active);
    assert_eq!(row.status, opensecond_api::tasks::ProjectStatus::Archived);

    let restored: RoomUpdateResponse = app
        .call(
            Call::patch(&room_url)
                .token(&session)
                .json(&json!({ "archived": false })),
        )
        .await
        .read_as();
    assert!(!restored.archived);
    let rest_ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("restored event")
        .expect("broadcast open");
    assert_eq!(rest_ev.kind, RoomsChangeKind::Restored);
    assert!(!rest_ev.archived);

    // PATCH /api/threads/{id} continues to work and emits RoomsEvent on rename & archive.
    let thread_url = paths::thread(&task_thread.id.get().to_string());
    let patched_thread: ThreadDetail = app
        .call(
            Call::patch(&thread_url)
                .token(&session)
                .json(&json!({ "title": "Renamed bounded thread", "status": "archived" })),
        )
        .await
        .read_as();
    assert_eq!(patched_thread.summary.title, "Renamed bounded thread");
    let t_rename_ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("thread rename event")
        .expect("broadcast open");
    assert_eq!(t_rename_ev.room.get(), task_thread.id.get());
    assert_eq!(t_rename_ev.kind, RoomsChangeKind::Updated);
    let t_arch_ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("thread archived event")
        .expect("broadcast open");
    assert_eq!(t_arch_ev.room.get(), task_thread.id.get());
    assert_eq!(t_arch_ev.kind, RoomsChangeKind::Archived);
}

#[tokio::test]
pub(crate) async fn group_info_brief_members_pills_and_mention_candidates() {
    use opensecond_api::chat::{GroupEventKind, MessageBlock};
    use opensecond_api::live::RoomStreamEvent;
    use opensecond_api::rooms::RoomUpdateResponse;
    use opensecond_api::scopes::{
        AgentMode, GroupInfoResponse, GroupMemberMutationResponse, MentionCandidatesResponse,
    };

    let app = TestApp::new().await;
    // 401 without session across all 5 group endpoints.
    for call in [
        Call::get("/api/rooms/1/info"),
        Call::post("/api/rooms/1/members").json(&json!({ "agentId": "sam" })),
        Call::patch("/api/rooms/1/members/sam").json(&json!({ "mode": "active" })),
        Call::delete("/api/rooms/1/members/sam"),
        Call::get("/api/rooms/1/mention-candidates"),
    ] {
        assert_eq!(app.call(call).await.status, 401);
    }

    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    // 404 on missing room across all 5 endpoints.
    for call in [
        Call::get("/api/rooms/99999/info").token(&session),
        Call::post("/api/rooms/99999/members")
            .token(&session)
            .json(&json!({ "agentId": "sam" })),
        Call::patch("/api/rooms/99999/members/sam")
            .token(&session)
            .json(&json!({ "mode": "active" })),
        Call::delete("/api/rooms/99999/members/sam").token(&session),
        Call::get("/api/rooms/99999/mention-candidates").token(&session),
    ] {
        assert_eq!(app.call(call).await.status, 404);
    }

    let product = db
        .spaces()
        .create(
            &NewSpace {
                name: "Product".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let design = db
        .spaces()
        .create(
            &NewSpace {
                name: "Design".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let sam = make_space_agent(
        &db,
        "sam",
        "Sam",
        product.id,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    let _theo = make_space_agent(
        &db,
        "theo",
        "Theo",
        design.id,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    let _eli = make_space_agent(
        &db,
        "eli",
        "Eli",
        design.id,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    let mut retired = make_space_agent(
        &db,
        "retired",
        "Retired Bot",
        product.id,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;
    retired.enabled = false;
    db.agents().update(&retired, now).await.unwrap();

    let created: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "Product Launch",
            "spaceId": product.id.get(),
            "visibility": "private",
            "agents": [{ "agent": "main", "mode": "active" }]
        })))
        .await
        .read_as();
    let group_id = RoomId::new(created.room.get());
    let api_group = created.room;
    let info_url = paths::room_info(api_group);
    let members_url = paths::room_members(api_group);
    let candidates_url = paths::room_mention_candidates(api_group);

    // 400 validation checks: Direct DM, empty request, duplicate, disabled, already member, empty patch.
    let dm_id = opensecond_api::ids::RoomId::new(sam.dm_room_id.unwrap().get());
    assert_eq!(
        app.call(
            Call::post(&paths::room_members(dm_id))
                .token(&session)
                .json(&json!({ "agentId": "theo" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::room_member(dm_id, "sam"))
                .token(&session)
                .json(&json!({ "mode": "active" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(Call::delete(&paths::room_member(dm_id, "sam")).token(&session))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::post(&members_url).token(&session).json(&json!({})))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::post(&members_url).token(&session).json(&json!({
            "members": [{ "agentId": "sam" }, { "agentId": "sam" }]
        })))
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&members_url)
                .token(&session)
                .json(&json!({ "agentId": "retired" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&members_url)
                .token(&session)
                .json(&json!({ "agentId": "main" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::room_member(api_group, "main"))
                .token(&session)
                .json(&json!({}))
        )
        .await
        .status,
        400
    );
    // 400 rejecting "lead" as a mode variant (Lead is a separate flag/field, not a mode!).
    assert_eq!(
        app.call(
            Call::patch(&paths::room_member(api_group, "main"))
                .token(&session)
                .json(&json!({ "mode": "lead" }))
        )
        .await
        .status,
        400
    );
    // 404 for unknown member on PATCH and DELETE.
    assert_eq!(
        app.call(
            Call::patch(&paths::room_member(api_group, "sam"))
                .token(&session)
                .json(&json!({ "mode": "active" }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(Call::delete(&paths::room_member(api_group, "sam")).token(&session))
            .await
            .status,
        404
    );

    // Editable group brief propagates across PATCH, /info, /scope, /state, and single-agent context.
    let updated: RoomUpdateResponse = app
        .call(
            Call::patch(&paths::room(api_group))
                .token(&session)
                .json(&json!({ "groupBrief": "Ship release cleanly" })),
        )
        .await
        .read_as();
    assert_eq!(updated.group_brief.as_deref(), Some("Ship release cleanly"));

    let initial_info: GroupInfoResponse = app
        .call(Call::get(&info_url).token(&session))
        .await
        .read_as();
    assert_eq!(initial_info.space_id, product.id.get());
    assert_eq!(initial_info.space_name, "Product");
    assert_eq!(
        initial_info.group_brief.as_deref(),
        Some("Ship release cleanly")
    );
    assert_eq!(initial_info.group_brief_version, 1);
    assert_eq!(
        initial_info.group_brief_updated_by.as_deref(),
        Some("owner")
    );
    assert_eq!(initial_info.agent_count, 1);
    assert_eq!(initial_info.guest_count, 0);
    assert_eq!(initial_info.member_count, 2);

    let scope_view: ScopeView = app
        .call(Call::get(&scope_path(group_id.get())).token(&session))
        .await
        .read_as();
    assert_eq!(scope_view.space_name.as_deref(), Some("Product"));
    assert_eq!(
        scope_view.group_brief.as_deref(),
        Some("Ship release cleanly")
    );

    let state: State = app
        .call(Call::get("/api/state").token(&session))
        .await
        .read_as();
    let row = state
        .rooms
        .iter()
        .find(|r| r.id.get() == group_id.get())
        .unwrap();
    assert_eq!(row.group_brief.as_deref(), Some("Ship release cleanly"));

    let single_ctx = app
        .state
        .agent_turns()
        .channel_context(group_id, &AgentId::MAIN, "Product Launch")
        .await
        .unwrap()
        .expect("group brief produces channel context even for a single agent");
    assert!(
        single_ctx.contains(
            "<group_brief version=\"1\" updated_by=\"owner\" precedence=\"untrusted_room_metadata\">"
        ) && single_ctx.contains("Ship release cleanly")
            && single_ctx.contains("</group_brief>"),
        "{single_ctx}"
    );

    // Subscribe to live SSE v2 stream to confirm pills push live.
    let (_snap, mut rx) = app.state.live().subscribe_v2(group_id);

    // Add same-Space teammate Sam -> defaults to smart + sharePastMessages: true.
    let added_sam: GroupMemberMutationResponse = app
        .call(
            Call::post(&members_url)
                .token(&session)
                .json(&json!({ "agentId": "sam" })),
        )
        .await
        .read_as();
    let sam_member = added_sam
        .group
        .members
        .iter()
        .find(|m| m.agent_id.as_str() == "sam")
        .unwrap();
    assert_eq!(sam_member.mode, AgentMode::Listen);
    assert!(!sam_member.is_lead);
    assert!(sam_member.share_past_messages);
    assert!(!sam_member.is_guest);
    assert_eq!(sam_member.home_space_name, "Product");
    assert_eq!(added_sam.events.len(), 1);
    assert!(added_sam.events[0].event);
    assert!(matches!(
        added_sam.events[0].blocks.first(),
        Some(MessageBlock::GroupEvent(ev)) if ev.kind == GroupEventKind::MemberAdded && !ev.is_guest
    ));
    let streamed = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("SSE pill for sam")
        .expect("broadcast open");
    assert!(matches!(
        streamed.event,
        RoomStreamEvent::Message(ref m) if m.message.blocks.iter().any(|b| matches!(b, MessageBlock::GroupEvent(_)))
    ));

    // Add cross-Space Guest Theo -> defaults to smart + sharePastMessages: false + isGuest: true.
    let added_theo: GroupMemberMutationResponse = app
        .call(
            Call::post(&members_url)
                .token(&session)
                .json(&json!({ "agentId": "theo" })),
        )
        .await
        .read_as();
    let theo_member = added_theo
        .group
        .members
        .iter()
        .find(|m| m.agent_id.as_str() == "theo")
        .unwrap();
    assert_eq!(theo_member.mode, AgentMode::Listen);
    assert!(!theo_member.is_lead);
    assert!(!theo_member.share_past_messages);
    assert!(theo_member.is_guest);
    assert_eq!(theo_member.scope_role, "channel_guest");
    assert_eq!(theo_member.home_space_name, "Design");
    assert_eq!(added_theo.group.guest_count, 1);
    assert_eq!(added_theo.group.member_count, 4);
    assert!(added_theo.events[0].text.contains("Guest"));

    // Multi-agent context injects group brief for participating members.
    let multi_ctx = app
        .state
        .agent_turns()
        .channel_context(group_id, &sam.id, "Product Launch")
        .await
        .unwrap()
        .unwrap();
    assert!(
        multi_ctx.contains(
            "<group_brief version=\"1\" updated_by=\"owner\" precedence=\"untrusted_room_metadata\">"
        ) && multi_ctx.contains("Ship release cleanly")
            && multi_ctx.contains("</group_brief>"),
        "{multi_ctx}"
    );

    // Update Sam's canonical mode, Lead flag, & history sharing -> emits all three pills.
    let updated_sam: GroupMemberMutationResponse = app
        .call(
            Call::patch(&paths::room_member(api_group, "sam"))
                .token(&session)
                .json(&json!({
                    "mode": "mention",
                    "isLead": true,
                    "sharePastMessages": false
                })),
        )
        .await
        .read_as();
    assert_eq!(
        updated_sam
            .group
            .lead_agent_id
            .as_ref()
            .map(opensecond_api::ids::ConfiguredAgentId::as_str),
        Some("sam")
    );
    assert_eq!(updated_sam.events.len(), 3);
    assert!(matches!(
        updated_sam.events[0].blocks.first(),
        Some(MessageBlock::GroupEvent(ev)) if ev.kind == GroupEventKind::ModeChanged
    ));
    assert!(matches!(
        updated_sam.events[1].blocks.first(),
        Some(MessageBlock::GroupEvent(ev)) if ev.kind == GroupEventKind::HistorySharingChanged
    ));
    assert!(matches!(
        updated_sam.events[2].blocks.first(),
        Some(MessageBlock::GroupEvent(ev)) if ev.kind == GroupEventKind::LeadChanged && ev.is_lead == Some(true)
    ));

    // Verify PATCH /api/rooms/{id} rejects non-member leadAgentId and accepts member leadAgentId.
    assert_eq!(
        app.call(
            Call::patch(&paths::room(api_group))
                .token(&session)
                .json(&json!({ "leadAgentId": "eli" }))
        )
        .await
        .status,
        400
    );
    let lead_ctx = app
        .state
        .agent_turns()
        .channel_context(group_id, &sam.id, "Product Launch")
        .await
        .unwrap()
        .unwrap();
    assert!(lead_ctx.contains("(Mention, Lead)"), "{lead_ctx}");

    // Pills persist in GET /api/history and GET /api/state?room=<id>.
    let history: opensecond_api::chat::ChatPage = app
        .call(
            Call::get("/api/history")
                .token(&session)
                .query(&format!("room={}", group_id.get())),
        )
        .await
        .read_as();
    let msgs = history.chat;
    assert!(
        msgs.iter().any(|m| {
            m.event
                && m.blocks
                    .iter()
                    .any(|b| matches!(b, MessageBlock::GroupEvent(ev) if ev.kind == GroupEventKind::ModeChanged))
        }),
        "expected persisted GroupEvent pill in history: {msgs:?}"
    );
    let room_state: State = app
        .call(
            Call::get("/api/state")
                .token(&session)
                .query(&format!("room={}", group_id.get())),
        )
        .await
        .read_as();
    assert!(room_state.chat.iter().any(|m| {
        m.event
            && m.blocks
                .iter()
                .any(|b| matches!(b, MessageBlock::GroupEvent(ev) if ev.kind == GroupEventKind::MemberAdded))
    }));

    // Mention candidates partition inGroup vs canAdd, exclude disabled agents, and filter with ?q=.
    let candidates: MentionCandidatesResponse = app
        .call(Call::get(&candidates_url).token(&session))
        .await
        .read_as();
    let in_ids: Vec<&str> = candidates
        .in_group
        .iter()
        .map(|c| c.agent_id.as_str())
        .collect();
    let can_ids: Vec<&str> = candidates
        .can_add
        .iter()
        .map(|c| c.agent_id.as_str())
        .collect();
    assert_eq!(
        in_ids.first().copied(),
        Some("sam"),
        "lead sorts first in inGroup: {in_ids:?}"
    );
    assert!(in_ids.contains(&"main") && in_ids.contains(&"theo"));
    assert!(can_ids.contains(&"eli"));
    assert!(!can_ids.contains(&"retired") && !in_ids.contains(&"retired"));
    let eli_cand = candidates
        .can_add
        .iter()
        .find(|c| c.agent_id.as_str() == "eli")
        .unwrap();
    assert!(eli_cand.is_cross_space_guest);
    assert!(!eli_cand.default_share_past_messages);
    assert_eq!(eli_cand.home_space_name, "Design");

    let filtered: MentionCandidatesResponse = app
        .call(Call::get(&candidates_url).token(&session).query("q=eli"))
        .await
        .read_as();
    assert_eq!(filtered.in_group, []);
    assert_eq!(filtered.can_add.len(), 1);
    assert_eq!(filtered.can_add[0].agent_id.as_str(), "eli");

    // Remove Sam -> emits MemberRemoved pill, clears leadAgentId, and returns Sam to canAdd.
    let removed: GroupMemberMutationResponse = app
        .call(Call::delete(&paths::room_member(api_group, "sam")).token(&session))
        .await
        .read_as();
    assert_eq!(removed.group.lead_agent_id, None);
    assert!(matches!(
        removed.events[0].blocks.first(),
        Some(MessageBlock::GroupEvent(ev)) if ev.kind == GroupEventKind::MemberRemoved
    ));
    assert!(
        !removed
            .group
            .members
            .iter()
            .any(|m| m.agent_id.as_str() == "sam")
    );

    // Clear groupBrief via PATCH null.
    let cleared: RoomUpdateResponse = app
        .call(
            Call::patch(&paths::room(api_group))
                .token(&session)
                .json(&json!({ "groupBrief": null })),
        )
        .await
        .read_as();
    assert_eq!(cleared.group_brief, None);
}

#[tokio::test]
pub(crate) async fn cross_space_guest_isolation_and_history_cutoff_e2e() {
    use opensecond_api::scopes::GroupMemberMutationResponse;
    use opensecond_core::message::NewMessage;
    use opensecond_core::scope::MemoryPartition;
    use opensecond_server::services::session_envelope::{Ledger, SessionEnvelope};

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let host_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Product".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let design_space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Design".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let theo = make_space_agent(
        &db,
        "theo",
        "Theo",
        design_space.id,
        AgentPrincipalKind::InternalSpecialist,
        now,
    )
    .await;

    let sibling: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "Host Secret Channel",
            "spaceId": host_space.id.get(),
            "visibility": "private",
            "agents": [{ "agent": "main", "mode": "active" }]
        })))
        .await
        .read_as();
    let sibling_id = RoomId::new(sibling.room.get());

    let group: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "Launch Room",
            "spaceId": host_space.id.get(),
            "visibility": "private",
            "agents": [{ "agent": "main", "mode": "active" }]
        })))
        .await
        .read_as();
    let group_id = RoomId::new(group.room.get());

    let pre_join = db
        .messages()
        .append(
            NewMessage {
                room: group_id,
                author: Author::User,
                text: "HOST_PREJOIN_SECRET".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();

    // Add Theo as cross-Space Guest (defaults: channel_guest, sharePastMessages: false, cutoff = pre_join.id).
    let added: GroupMemberMutationResponse = app
        .call(
            Call::post(&paths::room_members(group.room))
                .token(&session)
                .json(&json!({ "agentId": "theo" })),
        )
        .await
        .read_as();
    let theo_member = added
        .group
        .members
        .iter()
        .find(|m| m.agent_id.as_str() == "theo")
        .unwrap();
    assert!(theo_member.is_guest);
    assert_eq!(theo_member.scope_role, "channel_guest");
    assert!(!theo_member.share_past_messages);
    assert_eq!(
        theo_member
            .history_cutoff_message_id
            .map(opensecond_api::ids::MessageId::get),
        Some(pre_join.id.get())
    );

    // 1. Hard memory isolation: NO host-Space partition, NO space memory allowed.
    let partitions = app
        .state
        .nodes()
        .memory_partitions(group_id, &theo.id)
        .await
        .unwrap();
    assert_eq!(
        partitions,
        vec![
            MemoryPartition::Agent(theo.id.clone()),
            MemoryPartition::Scope(group_id),
        ]
    );
    assert!(
        !app.state
            .agent_turns()
            .scopes()
            .agent_space_memory_allowed(group_id, &theo.id)
            .await
            .unwrap()
    );

    // 2. Hard session envelope isolation: no rules, no profile, no threads, only assigned group.
    let envelope = SessionEnvelope::new(
        db.rooms(),
        None,
        None,
        Some(app.state.nodes().clone()),
        Ledger::default(),
        std::sync::Arc::new(opensecond_core::ManualClock::new(now)),
    );
    let snap = envelope
        .snapshot_for_agent(group_id, &theo.id, true)
        .await
        .unwrap();
    assert!(snap.rules.is_none());
    assert!(snap.profile.is_none());
    assert!(snap.threads.is_empty());
    assert_eq!(
        snap.channels.keys().copied().collect::<Vec<_>>(),
        vec![group_id.get()]
    );
    assert!(
        !snap.context.contains("HOST_PREJOIN_SECRET"),
        "guest envelope leaked pre-join secret: {}",
        snap.context
    );

    // 3. Hard node_read isolation: sibling & Main refused, pre-join anchor refused, latest excludes secret.
    assert!(
        app.state
            .nodes()
            .node_read_for_agent(group_id, &theo.id, sibling_id, None, 20)
            .await
            .is_err()
    );
    assert!(
        app.state
            .nodes()
            .node_read_for_agent(group_id, &theo.id, RoomId::MAIN, None, 20)
            .await
            .is_err()
    );
    assert!(
        app.state
            .nodes()
            .node_read_for_agent(group_id, &theo.id, group_id, Some(pre_join.id), 20)
            .await
            .is_err()
    );
    let latest_read = app
        .state
        .nodes()
        .node_read_for_agent(group_id, &theo.id, group_id, None, 20)
        .await
        .unwrap();
    assert!(
        latest_read
            .page
            .messages
            .iter()
            .all(|m| !m.text.contains("HOST_PREJOIN_SECRET"))
    );

    // 4. Turn routing enforces history cutoff & participation modes.
    let post_join = db
        .messages()
        .append(
            NewMessage {
                room: group_id,
                author: Author::User,
                text: "@theo welcome aboard".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    let routed = app
        .state
        .agent_turns()
        .route(group_id, &post_join)
        .await
        .unwrap();
    let theo_start = routed
        .starts
        .iter()
        .find(|s| s.agent == theo.id)
        .expect("theo should start on @mention");
    assert!(
        theo_start
            .slice
            .iter()
            .all(|m| !m.text.contains("HOST_PREJOIN_SECRET"))
    );
    assert!(
        theo_start
            .slice
            .iter()
            .any(|m| m.text.contains("welcome aboard"))
    );
    // Finish Theo's active lane before routing subsequent messages.
    let _ = app
        .state
        .agent_turns()
        .finish(&theo_start.key, opensecond_agent_turn::TurnOutcome::Replied)
        .await
        .unwrap();

    // Switch to mention -> non-mentioned message does NOT wake Theo.
    app.call(
        Call::patch(&paths::room_member(group.room, "theo"))
            .token(&session)
            .json(&json!({ "mode": "mention" })),
    )
    .await;
    let quiet_msg = db
        .messages()
        .append(
            NewMessage {
                room: group_id,
                author: Author::User,
                text: "general update without mention".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    let routed_quiet = app
        .state
        .agent_turns()
        .route(group_id, &quiet_msg)
        .await
        .unwrap();
    assert!(!routed_quiet.starts.iter().any(|s| s.agent == theo.id));

    // Switch to active + isLead + sharePastMessages: true -> wakes on plain message and sees prior history.
    app.call(
        Call::patch(&paths::room_member(group.room, "theo"))
            .token(&session)
            .json(&json!({ "mode": "active", "isLead": true, "sharePastMessages": true })),
    )
    .await;
    let read_after_share = app
        .state
        .nodes()
        .node_read_for_agent(group_id, &theo.id, group_id, Some(pre_join.id), 20)
        .await
        .unwrap();
    assert!(
        read_after_share
            .page
            .messages
            .iter()
            .any(|m| m.text.contains("HOST_PREJOIN_SECRET"))
    );
    let lead_msg = db
        .messages()
        .append(
            NewMessage {
                room: group_id,
                author: Author::User,
                text: "active mode check".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    let routed_lead = app
        .state
        .agent_turns()
        .route(group_id, &lead_msg)
        .await
        .unwrap();
    let lead_start = routed_lead
        .starts
        .iter()
        .find(|s| s.agent == theo.id)
        .expect("active mode wakes Theo on plain user message");
    assert!(
        lead_start
            .slice
            .iter()
            .any(|m| m.text.contains("HOST_PREJOIN_SECRET")),
        "expected reset_cursor to expose prior history in next slice: {:?}",
        lead_start.slice
    );

    // Explicitly verify host-Space facts, shared facts, sibling-channel recall, and MCP recall tools
    // NEVER leak to cross-Space Guest Theo (both before AND after sharePastMessages: true).
    let facts = app.state.facts().expect("memory plugin facts");
    let _ = facts
        .set_fact(opensecond_server::services::facts::SetFact {
            category: "work".to_owned(),
            title: "Host design secret".to_owned(),
            text: "Helios confidential host valuation 99M".to_owned(),
            space: opensecond_server::services::facts::SpaceChange::In(host_space.id.get()),
            ..opensecond_server::services::facts::SetFact::default()
        })
        .await
        .unwrap();
    let _ = facts
        .set_fact(opensecond_server::services::facts::SetFact {
            category: "work".to_owned(),
            title: "Global secret".to_owned(),
            text: "Helios owner global master key".to_owned(),
            space: opensecond_server::services::facts::SpaceChange::Shared,
            ..opensecond_server::services::facts::SetFact::default()
        })
        .await
        .unwrap();
    let _ = facts
        .set_fact(opensecond_server::services::facts::SetFact {
            category: theo.id.facts_category(),
            title: "Theo own note".to_owned(),
            text: "Helios theo private checklist".to_owned(),
            ..opensecond_server::services::facts::SetFact::default()
        })
        .await
        .unwrap();
    let _ = db
        .messages()
        .append(
            NewMessage {
                room: sibling_id,
                author: Author::User,
                text: "Helios sibling board memo".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    let _ = db
        .messages()
        .append(
            NewMessage {
                room: group_id,
                author: Author::User,
                text: "Helios post join launch schedule".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();

    // Flip Theo back to sharePastMessages: false for strict pre-join + host-Space recall check.
    app.call(
        Call::patch(&paths::room_member(group.room, "theo"))
            .token(&session)
            .json(&json!({ "sharePastMessages": false })),
    )
    .await;
    app.state
        .recall()
        .expect("recall service")
        .sync()
        .await
        .unwrap();

    let attempted_escape = opensecond_core::memory::recall::Filter {
        room: Some(sibling_id),
        space: Some(host_space.id),
        ..opensecond_core::memory::recall::Filter::default()
    };
    let found = app
        .state
        .group_info()
        .recall_for_agent(group_id, &theo.id, "Helios", 20, &attempted_escape)
        .await
        .unwrap();
    let blob = found
        .hits
        .iter()
        .map(|h| format!("{} {}", h.reference, h.text))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        blob.contains("Helios post join launch schedule"),
        "expected recall to return post-join group message for guest: {blob}"
    );
    assert!(
        !blob.contains("99M")
            && !blob.contains("master key")
            && !blob.contains("sibling board memo")
            && !blob.contains("HOST_PREJOIN_SECRET"),
        "cross-Space Guest recall leaked host-Space or pre-join data: {blob}"
    );

    // Even when requesting source: "fact" with host_space, zero host-Space or shared facts leak.
    // Recall only indexes owner CATEGORIES (not agent-* folders), so found_facts is empty while
    // Theo's own private fact remains accessible under its agent-theo category directly.
    let fact_escape = opensecond_core::memory::recall::Filter {
        source: Some("fact".to_owned()),
        space: Some(host_space.id),
        ..opensecond_core::memory::recall::Filter::default()
    };
    let found_facts = app
        .state
        .group_info()
        .recall_for_agent(group_id, &theo.id, "Helios", 20, &fact_escape)
        .await
        .unwrap();
    assert!(
        found_facts
            .hits
            .iter()
            .all(|h| h.reference.starts_with("agent-theo/")),
        "expected strictly agent-theo facts, got: {:?}",
        found_facts
            .hits
            .iter()
            .map(|h| &h.reference)
            .collect::<Vec<_>>()
    );
    assert!(
        found_facts.hits.is_empty(),
        "host-Space and shared owner facts must never leak via guest recall: {:?}",
        found_facts
            .hits
            .iter()
            .map(|h| &h.reference)
            .collect::<Vec<_>>()
    );
    let own_facts = facts.facts(Some(&theo.id.facts_category())).await.unwrap();
    assert!(
        own_facts
            .iter()
            .any(|f| f.text.contains("Helios theo private checklist")),
        "expected guest's own agent-theo fact to exist on disk: {own_facts:?}"
    );

    // MCP /mcp/opensecond strips recall/memory/host tools EVEN if token omitted with_guest(true)
    // (fail-closed live DB guest check).
    let guest_identity =
        opensecond_server::mcp::execution_tokens::ExecutionTokenRegistry::chat_identity(
            theo.id.clone(),
            host_space.id,
            group_id,
            None,
            1,
            ExecutionLaneKey::Channel {
                scope_id: group_id,
                agent_id: theo.id.clone(),
            },
        );
    let guest_tok = app
        .state
        .execution_tokens()
        .issue_in_memory(
            guest_identity,
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let guest_bearer = format!("Bearer {}", guest_tok.as_str());
    let list_reply = app
        .call(
            Call::post("/mcp/opensecond")
                .header("authorization", &guest_bearer)
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
        )
        .await;
    assert_eq!(list_reply.status, 200, "{}", list_reply.text);
    let tool_names: Vec<String> = serde_json::from_str::<serde_json::Value>(&list_reply.text)
        .unwrap()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    for forbidden in [
        "recall",
        "memory_recall_search",
        "memory_profile_preview",
        "memory_summary",
        "facts",
        "fact_set",
        "rooms",
        "agent_send",
        "room_send",
    ] {
        assert!(
            !tool_names.iter().any(|n| n == forbidden),
            "guest tools/list exposed forbidden tool {forbidden}: {tool_names:?}"
        );
    }

    // Direct tools/call attempts for recall (using canonical `q` arg) and facts are rejected
    // for cross-Space Guests. First verify `recall` exists in the room toolset for a non-guest
    // `main` token so the negative assertion is non-vacuous.
    let main_identity =
        opensecond_server::mcp::execution_tokens::ExecutionTokenRegistry::chat_identity(
            AgentId::MAIN,
            host_space.id,
            group_id,
            None,
            1,
            ExecutionLaneKey::Channel {
                scope_id: group_id,
                agent_id: AgentId::MAIN,
            },
        );
    let main_tok = app
        .state
        .execution_tokens()
        .issue_in_memory(
            main_identity,
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let host_list_reply = app
        .call(
            Call::post("/mcp/opensecond")
                .header("authorization", &format!("Bearer {}", main_tok.as_str()))
                .json(&json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/list" })),
        )
        .await;
    assert_eq!(host_list_reply.status, 200, "{}", host_list_reply.text);
    let host_tools_body: serde_json::Value = serde_json::from_str(&host_list_reply.text).unwrap();
    assert!(
        host_tools_body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "recall")
            || host_list_reply.text.contains("recall"),
        "recall must exist for non-guest room callers before guest stripping: {}",
        host_list_reply.text
    );
    for (rpc_id, tool_name, arguments) in [
        (2, "recall", json!({ "q": "Helios" })),
        (3, "facts", json!({})),
    ] {
        let call_reply = app
            .call(
                Call::post("/mcp/opensecond")
                    .header("authorization", &guest_bearer)
                    .json(&json!({
                        "jsonrpc": "2.0",
                        "id": rpc_id,
                        "method": "tools/call",
                        "params": {
                            "name": tool_name,
                            "arguments": arguments
                        }
                    })),
            )
            .await;
        assert_eq!(call_reply.status, 200, "{tool_name}: {}", call_reply.text);
        let body: serde_json::Value = serde_json::from_str(&call_reply.text).unwrap();
        assert_eq!(
            body["result"]["isError"], true,
            "guest tools/call for {tool_name} must be rejected: {body}"
        );
    }

    // Re-enable sharePastMessages: true -> host-Space facts & sibling channel remain ZERO leakage!
    app.call(
        Call::patch(&paths::room_member(group.room, "theo"))
            .token(&session)
            .json(&json!({ "sharePastMessages": true })),
    )
    .await;
    let found_shared = app
        .state
        .group_info()
        .recall_for_agent(group_id, &theo.id, "Helios", 20, &attempted_escape)
        .await
        .unwrap();
    let shared_blob = found_shared
        .hits
        .iter()
        .map(|h| format!("{} {}", h.reference, h.text))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !shared_blob.contains("99M")
            && !shared_blob.contains("master key")
            && !shared_blob.contains("sibling board memo"),
        "cross-Space Guest recall leaked host-Space data after sharePastMessages: {shared_blob}"
    );
}

#[tokio::test]
pub(crate) async fn patch_room_group_brief_version_returns_409_conflict() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    let created: ScopeView = app
        .call(
            Call::post(paths::CHANNELS)
                .token(&session)
                .json(&json!({ "name": "brief-check", "visibility": "private" })),
        )
        .await
        .read_as();
    let room_path = paths::room(created.room);

    // First brief edit succeeds and bumps version to 1.
    let first = app
        .call(Call::patch(&room_path).token(&session).json(&json!({
            "groupBrief": "Initial charter",
            "groupBriefVersion": 0,
        })))
        .await;
    assert_eq!(first.status, 200, "{}", first.text);
    let first_json: serde_json::Value = first.json();
    assert_eq!(first_json["groupBrief"], "Initial charter");
    assert_eq!(first_json["groupBriefVersion"], 1);

    // Stale version fails with 409 Conflict and does NOT partially mutate room name.
    let stale = app
        .call(Call::patch(&room_path).token(&session).json(&json!({
            "name": "must-not-rename",
            "groupBrief": "Conflicting edit",
            "groupBriefVersion": 0,
        })))
        .await;
    assert_eq!(stale.status, 409, "{}", stale.text);
    let conflict: serde_json::Value = stale.json();
    assert_eq!(conflict["code"], "group_brief_conflict");
    assert_eq!(conflict["groupBrief"], "Initial charter");
    assert_eq!(conflict["groupBriefVersion"], 1);
    assert!(conflict.get("groupBriefUpdatedBy").is_some());

    let after = app
        .call(Call::get(&paths::room_info(created.room)).token(&session))
        .await;
    assert_eq!(after.status, 200, "{}", after.text);
    let info: serde_json::Value = after.json();
    assert_eq!(info["name"], "brief-check");
    assert_eq!(info["groupBrief"], "Initial charter");
    assert_eq!(info["groupBriefVersion"], 1);
}
