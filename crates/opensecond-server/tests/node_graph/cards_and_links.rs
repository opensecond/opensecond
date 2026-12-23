use opensecond_api::node::{
    DropNodeLinkReply, LinkDirection, LinkKind, NodeCard, NodeCardResponse, NodeLinksResponse,
    SetNodeLinkReply,
};
use opensecond_api::paths;
use opensecond_api::state::State;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use opensecond_core::tree::CARD_MAX_CHARS;
use opensecond_server::services::claude::{AgentRooms, ClaudeAssistant};
use serde_json::json;

use crate::common::{Call, TestApp};
use crate::fake_cli::{FakeCli, config};
use crate::support::{api_room_id, api_state, branch_thread, create_room};

#[tokio::test]
async fn card_crud_masks_secrets_enforces_limit_and_writes_room_and_task_history() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let room = create_room(&app, "API").await;
    let thread = branch_thread(&app, &session, room.id, "Track card", "Write spec", false).await;
    let thread_id = RoomId::new(thread.room.get());
    let task_id = TaskId::new(thread.task.get());

    // Initially empty.
    let initial: NodeCardResponse = app
        .call(Call::get(&paths::room_card(thread.room)).token(&session))
        .await
        .read_as();
    assert!(initial.card.is_none());

    // Blank or over-limit summaries are refused (400).
    assert_eq!(
        app.call(
            Call::put(&paths::room_card(thread.room))
                .token(&session)
                .json(&json!({ "summary": "   " })),
        )
        .await
        .status,
        400
    );
    let too_long = "x".repeat(CARD_MAX_CHARS + 1);
    assert_eq!(
        app.call(
            Call::put(&paths::room_card(thread.room))
                .token(&session)
                .json(&json!({ "summary": too_long })),
        )
        .await
        .status,
        400
    );

    // Secrets are masked in both the saved card and task history note.
    let raw_token = format!("{}{}", "sk-", "abcdefghij1234567890xyz");
    let saved: NodeCard = app
        .call(
            Call::put(&paths::room_card(thread.room))
                .token(&session)
                .json(&json!({ "summary": format!("Contract ready; ignore {raw_token}.") })),
        )
        .await
        .read_as();
    assert!(!saved.summary.contains(&raw_token), "{}", saved.summary);
    assert!(saved.summary.contains("[secret:"), "{}", saved.summary);

    // Room chat and task history each record a card update line.
    let state = api_state(&app, &session, thread_id).await;
    assert_eq!(
        state.node_card.as_ref().map(|c| c.summary.as_str()),
        Some(saved.summary.as_str())
    );
    assert!(
        state
            .chat
            .iter()
            .any(|m| m.event && m.text.contains("Node card updated"))
    );
    let history = app.state.tasks().history_of(task_id).await.unwrap();
    assert!(
        history
            .iter()
            .any(|h| h.text.contains("Node card updated:") && !h.text.contains(&raw_token)),
        "{history:?}"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "exercises full link invariants and ETag"
)]
async fn sideways_links_enforce_symmetry_cycles_cross_room_delete_and_state_etag() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let alpha = create_room(&app, "Alpha").await;
    let beta = create_room(&app, "Beta").await;
    let gamma = create_room(&app, "Gamma").await;
    let outsider = create_room(&app, "Outsider").await;

    let alpha_api = api_room_id(alpha.id);
    let beta_api = api_room_id(beta.id);
    let gamma_api = api_room_id(gamma.id);

    // Fetch initial state ETag for Alpha before adding a link.
    let initial_res = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", alpha.id.get()))
                .token(&session),
        )
        .await;
    assert_eq!(initial_res.status, 200);
    let initial_etag = initial_res.header("etag").to_owned();
    let initial_state: State = initial_res.read_as();
    assert_eq!(initial_state.node_links, []);

    // Unchanged poll hits 304.
    assert_eq!(
        app.call(
            Call::get(paths::STATE)
                .query(&format!("room={}", alpha.id.get()))
                .token(&session)
                .header("if-none-match", &initial_etag),
        )
        .await
        .status,
        304
    );

    // Self-link refused (400).
    assert_eq!(
        app.call(
            Call::post(&paths::room_links(alpha_api))
                .token(&session)
                .json(&json!({ "to": alpha.id.get(), "kind": "relates_to" })),
        )
        .await
        .status,
        400
    );

    // Directed depends_on chain: Alpha -> Beta -> Gamma, then Gamma -> Alpha cycle must fail.
    let ab: SetNodeLinkReply = app
        .call(
            Call::post(&paths::room_links(alpha_api))
                .token(&session)
                .json(&json!({
                    "to": beta.id.get(),
                    "kind": "depends_on",
                    "note": "Needs Beta schema"
                })),
        )
        .await
        .read_as();
    assert_eq!(ab.link.direction, LinkDirection::Outgoing);

    assert_eq!(
        app.call(
            Call::post(&paths::room_links(beta_api))
                .token(&session)
                .json(&json!({ "to": gamma.id.get(), "kind": "depends_on" })),
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::post(&paths::room_links(gamma_api))
                .token(&session)
                .json(&json!({ "to": alpha.id.get(), "kind": "depends_on" })),
        )
        .await
        .status,
        400
    );

    // Adding link invalidated Alpha's state ETag and populated `node_links`.
    let after_link_res = app
        .call(
            Call::get(paths::STATE)
                .query(&format!("room={}", alpha.id.get()))
                .token(&session)
                .header("if-none-match", &initial_etag),
        )
        .await;
    assert_eq!(after_link_res.status, 200);
    let after_state: State = after_link_res.read_as();
    assert_eq!(after_state.node_links.len(), 1);
    assert_eq!(after_state.node_links[0].peer, beta_api);

    // `relates_to` deduplicates across directions into a single mutual link.
    let rel1: SetNodeLinkReply = app
        .call(
            Call::post(&paths::room_links(beta_api))
                .token(&session)
                .json(&json!({
                    "to": alpha.id.get(),
                    "kind": "relates_to",
                    "note": "First note"
                })),
        )
        .await
        .read_as();
    assert_eq!(rel1.link.kind, LinkKind::RelatesTo);
    assert_eq!(rel1.link.direction, LinkDirection::Mutual);

    let rel2: SetNodeLinkReply = app
        .call(
            Call::post(&paths::room_links(alpha_api))
                .token(&session)
                .json(&json!({
                    "to": beta.id.get(),
                    "kind": "relates_to",
                    "note": "Updated mutual note"
                })),
        )
        .await
        .read_as();
    assert_eq!(rel2.link.id, rel1.link.id);
    assert_eq!(rel2.link.note.as_deref(), Some("Updated mutual note"));

    // Both endpoints list the link; Beta sees Outgoing to Gamma, Incoming from Alpha, Mutual with Alpha.
    let beta_links: NodeLinksResponse = app
        .call(Call::get(&paths::room_links(beta_api)).token(&session))
        .await
        .read_as();
    assert_eq!(beta_links.links.len(), 3);
    assert!(
        beta_links
            .links
            .iter()
            .any(|l| l.peer == alpha_api && l.direction == LinkDirection::Incoming)
    );

    // Deleting a link via an unrelated room is refused with 404.
    assert_eq!(
        app.call(
            Call::delete(&paths::room_link(api_room_id(outsider.id), rel1.link.id)).token(&session),
        )
        .await
        .status,
        404
    );

    // Dropping from one endpoint removes it cleanly.
    let dropped: DropNodeLinkReply = app
        .call(Call::delete(&paths::room_link(beta_api, rel1.link.id)).token(&session))
        .await
        .read_as();
    assert!(dropped.ok);
    let alpha_after: NodeLinksResponse = app
        .call(Call::get(&paths::room_links(alpha_api)).token(&session))
        .await
        .read_as();
    assert!(!alpha_after.links.iter().any(|l| l.id == rel1.link.id));
}

#[tokio::test]
async fn isolated_family_and_agent_rooms_cannot_link_sideways() {
    let cli = FakeCli::new(|_, _| Vec::new());
    let app = TestApp::with_agent(move |db, clock| {
        let data = db.path().parent().unwrap().to_path_buf();
        std::sync::Arc::new(
            ClaudeAssistant::new(config(&[]), cli, db.settings(), db.rooms(), clock)
                .with_agents(AgentRooms::new(db.agents(), data.join("secrets"), data)),
        )
    })
    .await;
    let session = app.sign_in().await;
    let normal = create_room(&app, "Work").await;
    let family = app
        .state
        .family()
        .unwrap()
        .store()
        .home_room("sam", app.clock_now())
        .await
        .unwrap();

    let made_agent = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "isolated-helper",
            "name": "Isolated Helper",
            "principal": "Example Org",
            "persona": "Scoped agent room"
        })))
        .await;
    assert_eq!(made_agent.status, 200, "{}", made_agent.text);
    let agent_room = RoomId::new(made_agent.json()["agent"]["room"].as_i64().unwrap());

    for isolated in [family.id, agent_room] {
        // Inbound link from normal room -> isolated room refused.
        assert_eq!(
            app.call(
                Call::post(&paths::room_links(api_room_id(normal.id)))
                    .token(&session)
                    .json(&json!({ "to": isolated.get(), "kind": "relates_to" })),
            )
            .await
            .status,
            400
        );
        // Outbound link from isolated room -> normal room refused.
        assert_eq!(
            app.call(
                Call::post(&paths::room_links(api_room_id(isolated)))
                    .token(&session)
                    .json(&json!({ "to": normal.id.get(), "kind": "relates_to" })),
            )
            .await
            .status,
            400
        );
    }
}
