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
