//! Audience containment (ADR 0045 Section 3): a Scope's session reads another Scope's Card only
//! when everyone who can view the reader can view the source; a Scope with a guest reads no
//! ancestor and no Space memory.

use opensecond_core::agents::{Agent, AgentId, AgentPrincipalKind};
use opensecond_core::scope::{
    AgentMode, LanePolicy, MemoryPartition, RosterEntry, ScopeRole, Visibility,
};
use opensecond_core::task::ThreadAssignee;
use opensecond_core::tree::Budget;
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewBoundedThread, NewChannel, NewExternal, NewSpace};

use crate::common::TestApp;

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one story: a private Channel, then a Task before and after its guest"
)]
async fn private_and_guest_scopes_never_leak_into_wider_audiences() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let nodes = app.state.nodes();
    let now = app.clock_now();
    db.agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("scribe").unwrap(),
                name: "Scribe".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();
    let public = db.rooms().create("api", now).await.unwrap();
    let private = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "war room".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: Visibility::Private,
                agents: vec![
                    (AgentId::MAIN, AgentMode::Active),
                    (AgentId::parse("scribe").unwrap(), AgentMode::Mention),
                ],
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    for (room, card) in [
        (RoomId::MAIN, "Main card: the owner's plans"),
        (public.id, "Public card: the API"),
        (private.id, "Private card: the war room"),
    ] {
        nodes.set_card(room, card, "test").await.unwrap();
    }
    nodes
        .set_link(
            private.id,
            public.id,
            opensecond_api::node::LinkKind::RelatesTo,
            None,
            "test",
        )
        .await
        .unwrap();

    // The public room (the owner and the assistant) reads Main's Card, as before.
    let public_context = nodes
        .assemble_start_context(public.id, Budget::default())
        .await
        .unwrap();
    assert!(
        public_context.text.contains("Main card"),
        "{}",
        public_context.text
    );

    // The private Channel has the scribe in it, who can't view Main or the public room: neither
    // Card goes into its sessions.
    let private_context = nodes
        .assemble_start_context(private.id, Budget::default())
        .await
        .unwrap();
    assert!(private_context.text.contains("Private card"));
    assert!(
        !private_context.text.contains("Main card"),
        "{}",
        private_context.text
    );
    assert!(
        !private_context.text.contains("Public card"),
        "{}",
        private_context.text
    );
    assert!(
        nodes
            .node_read(private.id, public.id, None, 10)
            .await
            .is_err()
    );

    // A bounded thread under the public room reads its parent until a guest joins it.
    let scope = db
        .rooms()
        .create_bounded_thread(
            NewBoundedThread {
                parent: public.id,
                anchor: None,
                name: "Fix the API".to_owned(),
                assignee: ThreadAssignee::Agent(AgentId::MAIN),
                root_thread_id: None,
            },
            now,
        )
        .await
        .unwrap()
        .id;
    let before = nodes
        .assemble_start_context(scope, Budget::default())
        .await
        .unwrap();
    assert!(before.text.contains("Public card"), "{}", before.text);
    assert!(
        nodes
            .memory_partitions(scope, &AgentId::MAIN)
            .await
            .unwrap()
            .contains(&MemoryPartition::Space(SpaceId::PERSONAL))
    );
    db.scopes()
        .invite(
            NewExternal {
                scope,
                address: "dana@example.com".to_owned(),
                name: None,
                role: ScopeRole::ThreadGuest,
                invited_by: None,
            },
            now,
        )
        .await
        .unwrap();
    let after = nodes
        .assemble_start_context(scope, Budget::default())
        .await
        .unwrap();
    assert!(!after.text.contains("Public card"), "{}", after.text);
    assert!(!after.text.contains("Main card"), "{}", after.text);
    assert!(nodes.node_read(scope, public.id, None, 10).await.is_err());
    assert_eq!(
        nodes
            .memory_partitions(scope, &AgentId::MAIN)
            .await
            .unwrap(),
        [
            MemoryPartition::Agent(AgentId::MAIN),
            MemoryPartition::Scope(scope)
        ],
        "no ancestor and no Space memory with a guest"
    );
    // The parent still sees its Task (roll-ups go up).
    assert!(nodes.contains(public.id, scope).await.unwrap());
}

async fn seed_cross_space_guest_thread(app: &TestApp, db: &Database) -> (RoomId, RoomId, Agent) {
    let nodes = app.state.nodes();
    let now = app.clock_now();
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
    let liaison = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("northwind-liaison").unwrap(),
                name: "Northwind Liaison".to_owned(),
                principal: "Northwind Corp".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                home_space: northwind.id,
                principal_kind: AgentPrincipalKind::ExternalPrincipal,
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();

    let parent = db.rooms().create("personal-ops", now).await.unwrap();
    let thread = db
        .scopes()
        .create_thread(parent.id, "Northwind Briefing", now)
        .await
        .unwrap();
    for (room, card) in [
        (RoomId::MAIN, "Main secret card"),
        (parent.id, "Parent Channel confidential card"),
        (thread.id, "Thread briefing card"),
    ] {
        nodes.set_card(room, card, "test").await.unwrap();
    }
    (parent.id, thread.id, liaison)
}

#[tokio::test]
async fn bounded_thread_cross_space_and_external_guest_containment() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let nodes = app.state.nodes();
    let now = app.clock_now();
    let (parent_id, thread_id, liaison) = seed_cross_space_guest_thread(&app, &db).await;

    // Before inviting the cross-Space external guest, Main and parent Channel Cards + Space memory flow in.
    let before = nodes
        .assemble_start_context(thread_id, Budget::default())
        .await
        .unwrap();
    assert!(
        before.text.contains("Parent Channel confidential card"),
        "{}",
        before.text
    );
    assert!(
        nodes
            .memory_partitions(thread_id, &AgentId::MAIN)
            .await
            .unwrap()
            .contains(&MemoryPartition::Space(SpaceId::PERSONAL))
    );

    // Explicitly invite the external-principal agent as a bounded-Thread guest.
    db.scopes()
        .put_agent(
            thread_id,
            &RosterEntry {
                agent: liaison.id.clone(),
                mode: AgentMode::Mention,
                lane_policy: LanePolicy::PerChannel,
                role: ScopeRole::ThreadGuest,
                share_past_messages: false,
                history_cutoff_message_id: None,
                added_by: Some("owner".to_owned()),
                added_at: now,
            },
        )
        .await
        .unwrap();

    // Audience containment strictly blocks ancestor Cards, node_read, and Personal Space memory.
    let after = nodes
        .assemble_start_context(thread_id, Budget::default())
        .await
        .unwrap();
    assert!(
        after.text.contains("Thread briefing card"),
        "{}",
        after.text
    );
    assert!(
        !after.text.contains("Parent Channel confidential card"),
        "{}",
        after.text
    );
    assert!(!after.text.contains("Main secret card"), "{}", after.text);
    assert!(
        nodes
            .node_read(thread_id, parent_id, None, 10)
            .await
            .is_err()
    );
    assert!(
        nodes
            .node_read(thread_id, RoomId::MAIN, None, 10)
            .await
            .is_err()
    );
    for actor in [&AgentId::MAIN, &liaison.id] {
        let partitions = nodes.memory_partitions(thread_id, actor).await.unwrap();
        assert_eq!(
            partitions,
            [
                MemoryPartition::Agent(actor.clone()),
                MemoryPartition::Scope(thread_id)
            ],
            "guest-present Thread never leaks Space memory for {actor}"
        );
    }

    // Removing the guest restores parent Channel containment.
    assert!(
        db.scopes()
            .remove_agent(thread_id, &liaison.id)
            .await
            .unwrap()
    );
    let restored = nodes
        .assemble_start_context(thread_id, Budget::default())
        .await
        .unwrap();
    assert!(
        restored.text.contains("Parent Channel confidential card"),
        "{}",
        restored.text
    );
}
