//! Integration tests for channel-lead `Event:` wakes, peer `@mention` routing, `NO_REPLY`
//! handling, `Main` fallback without a lead, and router invalidation when `lead_agent_id` changes.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests assert explicit routing, token, prompt, and persistence state"
)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use opensecond_api::paths;
use opensecond_core::agents::AgentId;
use opensecond_core::execution::EndpointKind;
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewSpace};
use opensecond_server::services::claude::{AgentRooms, ClaudeAssistant, SPECIALIST_CORE};
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, config};

#[derive(Debug, Default)]
struct RecordingAssistant {
    turns: Mutex<Vec<Turn>>,
    per_agent: Mutex<BTreeMap<AgentId, VecDeque<Option<String>>>>,
    default_reply: Mutex<Option<String>>,
}

impl RecordingAssistant {
    fn queue_for(&self, agent: &AgentId, replies: &[Option<&str>]) {
        self.per_agent
            .lock()
            .unwrap()
            .entry(agent.clone())
            .or_default()
            .extend(replies.iter().map(|r| r.map(str::to_owned)));
    }

    fn set_default(&self, reply: Option<&str>) {
        *self.default_reply.lock().unwrap() = reply.map(str::to_owned);
    }

    fn turns(&self) -> Vec<Turn> {
        self.turns.lock().unwrap().clone()
    }

    fn clear_turns(&self) {
        self.turns.lock().unwrap().clear();
    }
}

impl Assistant for RecordingAssistant {
    fn respond(
        &self,
        turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        let agent = turn.lane.agent().clone();
        self.turns.lock().unwrap().push(turn);
        let reply = {
            let mut per_agent = self.per_agent.lock().unwrap();
            if let Some(queue) = per_agent.get_mut(&agent)
                && let Some(next) = queue.pop_front()
            {
                next
            } else {
                self.default_reply.lock().unwrap().clone()
            }
        };
        Box::pin(async move { Ok(reply) })
    }
}

async fn app_with_recorder() -> (TestApp, Arc<RecordingAssistant>) {
    let recorder = Arc::new(RecordingAssistant::default());
    let cloned = Arc::clone(&recorder);
    let app = TestApp::with_agent(move |_db, _clock| cloned as _).await;
    (app, recorder)
}

async fn create_space(app: &TestApp, name: &str) -> SpaceId {
    let db = Database::connect(&app.url).await.unwrap();
    db.spaces()
        .create(
            &NewSpace {
                name: name.to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap()
        .id
}

async fn create_specialist(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    id: &str,
    name: &str,
    persona: &str,
    space_id: SpaceId,
) -> AgentId {
    let res = app
        .call(Call::post(paths::AGENTS).token(session).json(&json!({
            "id": id,
            "name": name,
            "principal": "owner",
            "principalKind": "internal_specialist",
            "persona": persona,
            "homeSpace": space_id.get(),
            "createDmRoom": true,
        })))
        .await;
    assert_eq!(res.status, 200, "create specialist {id}: {}", res.text);
    AgentId::parse(id).unwrap()
}

async fn setup_channel_with_lead(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    space_id: SpaceId,
    name: &str,
    roster: &[(&AgentId, &str)],
    lead: Option<&AgentId>,
) -> RoomId {
    let agents: Vec<_> = roster
        .iter()
        .map(|(id, mode)| json!({ "agent": id.as_str(), "mode": mode }))
        .collect();
    let created = app
        .call(Call::post("/api/channels").token(session).json(&json!({
            "name": name,
            "spaceId": space_id.get(),
            "visibility": "public",
            "agents": agents,
        })))
        .await;
    assert_eq!(created.status, 200, "create channel: {}", created.text);
    let room = RoomId::new(created.json()["room"].as_i64().unwrap());
    if let Some(lead_id) = lead {
        let patched = app
            .call(
                Call::patch(&paths::room(opensecond_api::ids::RoomId::new(room.get())))
                    .token(session)
                    .json(&json!({ "leadAgentId": lead_id.as_str() })),
            )
            .await;
        assert_eq!(patched.status, 200, "set lead: {}", patched.text);
    }
    room
}

#[tokio::test]
async fn post_events_and_talk_post_wake_channel_lead_with_scoped_token_and_specialist_prompt() {
    let (app, recorder) = app_with_recorder().await;
    let session = app.sign_in().await;
    let space_id = create_space(&app, "Workspace Alpha").await;
    let lead = create_specialist(
        &app,
        &session,
        "lead",
        "Lead Analyst",
        "Coordinates channel checks.",
        space_id,
    )
    .await;
    let peer = create_specialist(
        &app,
        &session,
        "peer",
        "Peer Reviewer",
        "Reviews flagged items.",
        space_id,
    )
    .await;
    let watcher = create_specialist(
        &app,
        &session,
        "watcher",
        "Quiet Watcher",
        "Observes when mentioned.",
        space_id,
    )
    .await;
    let channel = setup_channel_with_lead(
        &app,
        &session,
        space_id,
        "Release Checks",
        &[(&lead, "active"), (&peer, "mention"), (&watcher, "mention")],
        Some(&lead),
    )
    .await;

    recorder.queue_for(
        &lead,
        &[
            Some("Lead handled event."),
            Some("Lead handled direct post."),
        ],
    );

    let event_res = app
        .call(Call::post("/api/events").token(&session).json(&json!({
            "project": channel.get(),
            "kind": "important",
            "text": "Build alert detected",
        })))
        .await;
    assert_eq!(
        event_res.status, 200,
        "POST /api/events: {}",
        event_res.text
    );
    app.state.wake().tick().await.unwrap();
    app.settle().await;

    let turns: Vec<_> = recorder
        .turns()
        .into_iter()
        .filter(|t| t.room == channel)
        .collect();
    assert_eq!(turns.len(), 1, "expected exactly one lead turn: {turns:?}");
    let turn = &turns[0];
    assert_eq!(turn.room, channel);
    assert_eq!(turn.lane.agent(), &lead);
    assert_ne!(turn.lane.agent(), &AgentId::MAIN);
    assert!(turn.is_event);
    assert!(turn.prompt.contains("Event:"), "{}", turn.prompt);

    let token = turn.agent_token.as_ref().expect("scoped token present");
    let grant = app
        .state
        .execution_tokens()
        .resolve(token.as_str(), EndpointKind::Room)
        .expect("token resolves for Room endpoint");
    assert_eq!(grant.grant.identity.actor_agent_id, lead);
    assert_eq!(grant.grant.identity.space_id, space_id);
    assert!(!grant.grant.identity.is_guest);

    let db = Database::connect(&app.url).await.unwrap();
    let msgs = db
        .messages()
        .page(channel, opensecond_core::message::HistoryQuery::default())
        .await
        .unwrap();
    let assistant_msgs: Vec<_> = msgs
        .iter()
        .filter(|m| m.author == opensecond_core::message::Author::Assistant)
        .collect();
    assert_eq!(assistant_msgs.len(), 1);
    assert_eq!(assistant_msgs[0].author_agent_id.as_ref(), Some(&lead));
    assert_eq!(assistant_msgs[0].text, "Lead handled event.");

    // Verify specialist prompt generation for the channel lead.
    let data = app.dir().to_path_buf();
    let cli = FakeCli::new(|_, _| Vec::new());
    let claude = ClaudeAssistant::new(
        config(&[("acct-a", "/accounts/a")]),
        cli,
        db.settings(),
        db.rooms(),
        Arc::new(opensecond_core::SystemClock),
    )
    .with_agents(AgentRooms::new(db.agents(), data.join("secrets"), data));
    let prompt = claude
        .inline_prompt_for(channel, &lead, false)
        .await
        .unwrap()
        .expect("specialist prompt");
    assert!(
        prompt
            .starts_with("You are Lead Analyst, working for owner.\n\nCoordinates channel checks."),
        "{prompt}"
    );
    assert!(prompt.contains(SPECIALIST_CORE), "{prompt}");
    assert!(
        !prompt.contains("Your final text after a turn is shown to no one"),
        "{prompt}"
    );

    // Direct TalkService::post also wakes the lead.
    recorder.clear_turns();
    app.state
        .talk()
        .post(channel, "Direct server check".to_owned())
        .await
        .unwrap();
    app.settle().await;
    let direct_turns: Vec<_> = recorder
        .turns()
        .into_iter()
        .filter(|t| t.room == channel)
        .collect();
    assert_eq!(direct_turns.len(), 1);
    assert_eq!(direct_turns[0].lane.agent(), &lead);
    assert!(direct_turns[0].prompt.contains("Event:"));
}

#[tokio::test]
async fn lead_reply_mentioning_peer_wakes_only_mentioned_member() {
    let (app, recorder) = app_with_recorder().await;
    let session = app.sign_in().await;
    let space_id = create_space(&app, "Workspace Beta").await;
    let lead = create_specialist(
        &app,
        &session,
        "lead",
        "Lead Analyst",
        "Coordinates checks.",
        space_id,
    )
    .await;
    let peer = create_specialist(
        &app,
        &session,
        "peer",
        "Peer Reviewer",
        "Inspects failing steps.",
        space_id,
    )
    .await;
    let watcher = create_specialist(
        &app,
        &session,
        "watcher",
        "Quiet Watcher",
        "Only replies when tagged.",
        space_id,
    )
    .await;
    let channel = setup_channel_with_lead(
        &app,
        &session,
        space_id,
        "Triage Room",
        &[(&lead, "active"), (&peer, "mention"), (&watcher, "mention")],
        Some(&lead),
    )
    .await;

    recorder.queue_for(&lead, &[Some("@peer please inspect the failing step.")]);
    recorder.queue_for(&peer, &[Some("Peer finished the inspection.")]);
    recorder.queue_for(&watcher, &[Some("Watcher should not wake.")]);

    app.state
        .talk()
        .post(channel, "Step check failed".to_owned())
        .await
        .unwrap();
    app.settle().await;

    let db = Database::connect(&app.url).await.unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let count = db
            .messages()
            .page(channel, opensecond_core::message::HistoryQuery::default())
            .await
            .unwrap()
            .into_iter()
            .filter(|m| m.author == opensecond_core::message::Author::Assistant)
            .count();
        if count >= 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for peer reply; turns={:?}",
            recorder
                .turns()
                .iter()
                .map(|t| t.lane.agent().clone())
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // Give any unexpected extra routing a brief window to surface.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let agents_woken: Vec<_> = recorder
        .turns()
        .into_iter()
        .map(|t| t.lane.agent().clone())
        .collect();
    assert_eq!(agents_woken, vec![lead.clone(), peer.clone()]);

    let assistant_msgs: Vec<_> = db
        .messages()
        .page(channel, opensecond_core::message::HistoryQuery::default())
        .await
        .unwrap()
        .into_iter()
        .filter(|m| m.author == opensecond_core::message::Author::Assistant)
        .collect();
    assert_eq!(assistant_msgs.len(), 2);
    assert_eq!(assistant_msgs[0].author_agent_id.as_ref(), Some(&lead));
    assert_eq!(assistant_msgs[1].author_agent_id.as_ref(), Some(&peer));
    assert_eq!(assistant_msgs[1].text, "Peer finished the inspection.");
}

#[tokio::test]
async fn lead_no_reply_posts_nothing_and_wakes_no_peer() {
    let (app, recorder) = app_with_recorder().await;
    let session = app.sign_in().await;
    let space_id = create_space(&app, "Workspace Gamma").await;
    let lead = create_specialist(
        &app,
        &session,
        "lead",
        "Lead Analyst",
        "Coordinates checks.",
        space_id,
    )
    .await;
    let peer = create_specialist(
        &app,
        &session,
        "peer",
        "Peer Reviewer",
        "Inspects failing steps.",
        space_id,
    )
    .await;
    let channel = setup_channel_with_lead(
        &app,
        &session,
        space_id,
        "Quiet Channel",
        &[(&lead, "active"), (&peer, "mention")],
        Some(&lead),
    )
    .await;

    recorder.queue_for(&lead, &[Some("NO_REPLY")]);

    app.state
        .talk()
        .post(channel, "Minor notice".to_owned())
        .await
        .unwrap();
    app.settle().await;

    assert_eq!(recorder.turns().len(), 1);
    assert_eq!(recorder.turns()[0].lane.agent(), &lead);

    let db = Database::connect(&app.url).await.unwrap();
    let assistant_msgs: Vec<_> = db
        .messages()
        .page(channel, opensecond_core::message::HistoryQuery::default())
        .await
        .unwrap()
        .into_iter()
        .filter(|m| m.author == opensecond_core::message::Author::Assistant)
        .collect();
    assert!(assistant_msgs.is_empty(), "{assistant_msgs:?}");
}

#[tokio::test]
async fn channel_without_lead_keeps_main_behavior_and_lead_patch_invalidates_router() {
    let (app, recorder) = app_with_recorder().await;
    let session = app.sign_in().await;
    let lead = create_specialist(
        &app,
        &session,
        "lead",
        "Lead Analyst",
        "Coordinates checks.",
        SpaceId::PERSONAL,
    )
    .await;
    let channel = setup_channel_with_lead(
        &app,
        &session,
        SpaceId::PERSONAL,
        "Default Routing",
        &[(&AgentId::MAIN, "active"), (&lead, "mention")],
        None,
    )
    .await;
    recorder.set_default(Some("Acknowledged."));

    // Without lead_agent_id, Main answers.
    app.state
        .talk()
        .post(channel, "First check".to_owned())
        .await
        .unwrap();
    app.settle().await;
    let first_turns = recorder.turns();
    assert_eq!(first_turns.len(), 1);
    assert_eq!(first_turns[0].lane.agent(), &AgentId::MAIN);

    // Assign lead via PATCH /api/rooms/{id} -> next event wakes lead.
    let api_room = opensecond_api::ids::RoomId::new(channel.get());
    let set_lead = app
        .call(
            Call::patch(&paths::room(api_room))
                .token(&session)
                .json(&json!({ "leadAgentId": lead.as_str() })),
        )
        .await;
    assert_eq!(set_lead.status, 200, "{}", set_lead.text);
    recorder.clear_turns();
    app.state
        .talk()
        .post(channel, "Second check".to_owned())
        .await
        .unwrap();
    app.settle().await;
    let second_turns = recorder.turns();
    assert_eq!(second_turns.len(), 1);
    assert_eq!(second_turns[0].lane.agent(), &lead);

    // Clear lead via PATCH /api/rooms/{id} -> routing reverts to Main.
    let clear_lead = app
        .call(
            Call::patch(&paths::room(api_room))
                .token(&session)
                .json(&json!({ "leadAgentId": null })),
        )
        .await;
    assert_eq!(clear_lead.status, 200, "{}", clear_lead.text);
    recorder.clear_turns();
    app.state
        .talk()
        .post(channel, "Third check".to_owned())
        .await
        .unwrap();
    app.settle().await;
    let third_turns = recorder.turns();
    assert_eq!(third_turns.len(), 1);
    assert_eq!(third_turns[0].lane.agent(), &AgentId::MAIN);
}
