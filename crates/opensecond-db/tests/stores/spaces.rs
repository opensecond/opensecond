//! `spaces` against SQLite: the Personal Space and Main as its home Channel (ADR 0045).

use opensecond_core::space::{PERSONAL_SPACE_NAME, SpaceKind};
use opensecond_core::tree::RoomTree;
use opensecond_core::{RoomId, SpaceId};

use crate::common::{at, database, reopen};

#[tokio::test]
async fn every_database_has_the_personal_space_with_main_as_its_home() {
    let (dir, db) = database().await;
    let spaces = db.spaces();

    let personal = spaces.personal().await.unwrap();
    assert_eq!(personal.id, SpaceId::PERSONAL);
    assert_eq!(personal.name, PERSONAL_SPACE_NAME);
    assert_eq!(personal.kind, SpaceKind::Personal);
    assert_eq!(personal.home, Some(RoomId::MAIN));
    assert!(personal.is_personal());

    assert_eq!(spaces.list().await.unwrap(), vec![personal.clone()]);
    assert_eq!(spaces.get(SpaceId::new(2)).await.unwrap(), None);

    // Opening the database again neither seeds a second Personal Space nor moves its home.
    drop(db);
    let db = reopen(&dir).await;
    assert_eq!(db.spaces().list().await.unwrap(), vec![personal]);
}

#[tokio::test]
async fn the_room_tree_is_rooted_at_the_stored_personal_space() {
    let (_dir, db) = database().await;
    let launch = db.rooms().create("Launch", at(1)).await.unwrap();
    let rooms = db.rooms().list().await.unwrap();
    let tree = RoomTree::from_rooms(&rooms);
    let personal = db.spaces().personal().await.unwrap();

    // The adapter's home Channel is the one the database stores for the Personal Space.
    assert_eq!(tree.scopes().home_of(&personal.id), personal.home.as_ref());
    assert_eq!(tree.scopes().space_of(&launch.id), Some(&SpaceId::PERSONAL));
    assert_eq!(
        tree.scopes().channels(&SpaceId::PERSONAL),
        vec![RoomId::MAIN, launch.id]
    );
    assert_eq!(tree.ancestors(launch.id), vec![RoomId::MAIN]);
    assert_eq!(
        tree.rollup_targets(launch.id, &[]).parent,
        Some(RoomId::MAIN)
    );
}

#[tokio::test]
async fn spaces_are_made_changed_and_deleted_but_never_the_personal_one() {
    use opensecond_core::scope::Visibility;
    use opensecond_db::{NewSpace, SpaceChange, SpaceRemoval};

    let (_dir, db) = database().await;
    let spaces = db.spaces();
    let work = spaces
        .create(
            &NewSpace {
                name: "Office".to_owned(),
                slug: Some("office".to_owned()),
                description: Some("The day job".to_owned()),
                accent: Some("#336699".to_owned()),
                default_model: None,
            },
            at(1),
        )
        .await
        .unwrap();
    assert_eq!(work.kind, SpaceKind::Shared);
    assert_eq!(work.home, None);
    assert_eq!(work.slug.as_deref(), Some("office"));
    assert_eq!(spaces.list().await.unwrap().len(), 2);

    let changed = spaces
        .update(
            work.id,
            &SpaceChange {
                name: Some("Office AI".to_owned()),
                description: Some(None),
                default_model: Some(Some("opus".to_owned())),
                ..SpaceChange::default()
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(changed.name, "Office AI");
    assert_eq!(changed.description, None);
    assert_eq!(changed.accent.as_deref(), Some("#336699"), "left out: kept");
    assert_eq!(changed.default_model.as_deref(), Some("opus"));
    assert_eq!(
        spaces
            .update(SpaceId::new(99), &SpaceChange::default())
            .await
            .unwrap(),
        None
    );

    // Bindings to it go with it.
    db.connections()
        .set_bindings("connection:chrome:1", &[SpaceId::PERSONAL, work.id], at(2))
        .await
        .unwrap();

    assert!(matches!(
        spaces.delete(SpaceId::PERSONAL).await,
        Err(SpaceRemoval::Personal)
    ));
    // A Space rooms still belong to stays.
    let other = spaces
        .create(
            &NewSpace {
                name: "Other".to_owned(),
                ..NewSpace::default()
            },
            at(3),
        )
        .await
        .unwrap();
    db.scopes()
        .create_channel(
            opensecond_db::NewChannel {
                name: "standup".to_owned(),
                space: other.id,
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            at(4),
        )
        .await
        .unwrap();
    assert!(matches!(
        spaces.delete(other.id).await,
        Err(SpaceRemoval::HasRooms(1))
    ));

    assert!(spaces.delete(work.id).await.unwrap());
    assert!(!spaces.delete(work.id).await.unwrap(), "gone already");
    assert_eq!(
        db.connections().bindings().await.unwrap(),
        vec![("connection:chrome:1".to_owned(), SpaceId::PERSONAL)]
    );
}

#[tokio::test]
async fn spaces_with_configured_agents_cannot_be_deleted() {
    use opensecond_core::agents::{Agent, AgentId};
    use opensecond_core::compute::PrincipalKind;
    use opensecond_db::{NewSpace, SpaceRemoval};

    let (_dir, db) = database().await;
    let spaces = db.spaces();
    let agent_space = spaces
        .create(
            &NewSpace {
                name: "Client Space".to_owned(),
                ..NewSpace::default()
            },
            at(5),
        )
        .await
        .unwrap();
    let liaison = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("client-liaison").unwrap(),
                name: "Client Liaison".to_owned(),
                persona: None,
                principal: "Northwind".to_owned(),
                dm_room_id: None,
                home_space: agent_space.id,
                principal_kind: PrincipalKind::ExternalPrincipal,
                project: None,
                spend_cap: None,
                enabled: true,
                worker_shell: false,
                reports_to: None,
                budget_limit_cents: None,
                budget_spent_cents: 0,
                visibility_mode: opensecond_core::agents::VisibilityMode::Auto,
                escalation_policy: opensecond_core::agents::EscalationPolicy::OneHop,
                escalation_note: None,
                max_concurrent_threads: 4,
                role: None,
                avatar: None,
                accent: None,
                notification_mode: opensecond_core::room_notifications::NotificationMode::All,
            },
            at(6),
        )
        .await
        .unwrap();
    assert!(matches!(
        spaces.delete(agent_space.id).await,
        Err(SpaceRemoval::HasAgents(1))
    ));
    assert!(db.agents().delete(&liaison.id).await.unwrap());
    // Decoupled `direct` DM room stays in `agent_space` and blocks deleting the Space.
    assert!(matches!(
        spaces.delete(agent_space.id).await,
        Err(SpaceRemoval::HasRooms(1))
    ));
}
