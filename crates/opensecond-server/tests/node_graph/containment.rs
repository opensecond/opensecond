//! Audience containment (ADR 0045 Section 3): a Scope's session reads another Scope's Card only
//! when everyone who can view the reader can view the source; a Scope with a guest reads no
//! ancestor and no Space memory.

use opensecond_core::RoomId;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::scope::{AgentMode, MemoryPartition, ScopeRole, Visibility};
use opensecond_core::task::Who;
use opensecond_core::tree::Budget;
use opensecond_db::{Database, NewChannel, NewExternal, NewTask};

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
                room: RoomId::MAIN,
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
                space: opensecond_core::SpaceId::PERSONAL,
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

    // A Task under the public room reads its parent until a guest joins it.
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Fix the API".to_owned(),
                room: Some(public.id),
                ..NewTask::default()
            },
            Who::Person,
            now,
        )
        .await
        .unwrap();
    let scope = db.rooms().of_task(task.id).await.unwrap().unwrap().id;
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
            .contains(&MemoryPartition::Space(opensecond_core::SpaceId::PERSONAL))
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
