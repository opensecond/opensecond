//! Tasks owned by Spaces and Channels, and goal links, against SQLite: a task takes its
//! Channel's Space, a subtask its parent's, any other the Personal Space; a move carries its
//! subtree; a deleted Space hands its tasks to the Personal Space and drops its goals' links.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use opensecond_core::scope::Visibility;
use opensecond_core::task::compass::{GoalLink, LinkKind};
use opensecond_core::task::search::TaskSearch;
use opensecond_core::task::{GoalId, TaskChange, TaskRefusal, Who};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, NewChannel, NewSpace, NewTask, TaskStoreError};

use crate::common::{at, database};

async fn office(db: &Database) -> (SpaceId, RoomId) {
    let space = db
        .spaces()
        .create(
            &NewSpace {
                name: "Office".to_owned(),
                ..NewSpace::default()
            },
            at(0),
        )
        .await
        .unwrap();
    let channel = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "launch".to_owned(),
                space: space.id,
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            at(0),
        )
        .await
        .unwrap();
    (space.id, channel.id)
}

fn new(title: &str) -> NewTask {
    NewTask {
        title: title.to_owned(),
        ..NewTask::default()
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one task tree through every move, in order"
)]
async fn a_task_takes_its_channels_or_parents_space_and_moves_with_its_subtree() {
    let (_dir, db) = database().await;
    let (space, channel) = office(&db).await;
    let tasks = db.tasks();

    let loose = tasks
        .create(new("Loose"), Who::Person, at(1))
        .await
        .unwrap();
    assert_eq!(loose.space, Some(SpaceId::PERSONAL));
    assert_eq!(loose.room, None);

    let made = tasks
        .create(
            NewTask {
                room: Some(channel),
                ..new("Made in the Channel")
            },
            Who::Person,
            at(2),
        )
        .await
        .unwrap();
    assert_eq!((made.space, made.room), (Some(space), Some(channel)));

    let child = tasks
        .create(
            NewTask {
                parent: Some(made.id),
                ..new("Under it")
            },
            Who::Person,
            at(3),
        )
        .await
        .unwrap();
    let grandchild = tasks
        .create(
            NewTask {
                parent: Some(child.id),
                ..new("Under that")
            },
            Who::Person,
            at(4),
        )
        .await
        .unwrap();
    assert_eq!(
        child.space,
        Some(space),
        "a subtask takes its parent's Space"
    );
    assert_eq!(grandchild.space, Some(space), "at any depth");

    let refused = tasks
        .create(
            NewTask {
                space: Some(SpaceId::new(99)),
                ..new("Nowhere")
            },
            Who::Person,
            at(5),
        )
        .await;
    assert!(matches!(
        refused,
        Err(TaskStoreError::Refused(TaskRefusal::NoSpace(_)))
    ));

    // A Space move carries the whole subtree; the Channel in the old Space is left.
    let moved = tasks
        .update(
            made.id,
            TaskChange {
                space: Some(SpaceId::PERSONAL),
                ..TaskChange::default()
            },
            Who::Person,
            None,
            at(6),
        )
        .await
        .unwrap();
    assert_eq!((moved.space, moved.room), (Some(SpaceId::PERSONAL), None));
    let below = tasks.get(grandchild.id).await.unwrap().unwrap();
    assert_eq!(below.space, Some(SpaceId::PERSONAL));

    // A Channel given alone brings its Space along.
    let back = tasks
        .update(
            loose.id,
            TaskChange {
                room: Some(Some(channel)),
                ..TaskChange::default()
            },
            Who::Person,
            None,
            at(7),
        )
        .await
        .unwrap();
    assert_eq!((back.space, back.room), (Some(space), Some(channel)));

    // Putting a task under a parent takes the parent's Space.
    let adopted = tasks
        .update(
            made.id,
            TaskChange {
                parent: Some(Some(loose.id)),
                ..TaskChange::default()
            },
            Who::Person,
            None,
            at(8),
        )
        .await
        .unwrap();
    assert_eq!(adopted.space, Some(space));

    let mut search = TaskSearch::new("").limited(None);
    search.space = Some(space);
    let found: Vec<_> = tasks
        .search(&search)
        .await
        .unwrap()
        .iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(found.len(), 4, "{found:?}");
    let mut in_channel = TaskSearch::new("").limited(None);
    in_channel.room = Some(channel);
    let found: Vec<_> = tasks
        .search(&in_channel)
        .await
        .unwrap()
        .iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(found, [loose.id]);
}

#[tokio::test]
async fn goal_links_are_kept_replaced_and_dropped_with_their_space() {
    let (_dir, db) = database().await;
    let (space, channel) = office(&db).await;
    let links = db.goal_links();
    let goal = GoalId::new(1);
    let to_space = GoalLink {
        goal,
        kind: LinkKind::Space,
        target: space.get(),
    };
    assert!(links.add(to_space, at(1)).await.unwrap());
    assert!(!links.add(to_space, at(2)).await.unwrap(), "linked once");
    let to_channel = GoalLink {
        goal,
        kind: LinkKind::Channel,
        target: channel.get(),
    };
    links
        .replace(goal, &[to_space, to_channel], at(3))
        .await
        .unwrap();
    assert_eq!(links.of_goal(goal).await.unwrap(), [to_space, to_channel]);
    assert!(links.remove(to_channel).await.unwrap());
    assert!(!links.remove(to_channel).await.unwrap());

    // A Space with no rooms left: deleting it hands its tasks to the Personal Space and takes
    // its goals' links away.
    let garden = db
        .spaces()
        .create(
            &NewSpace {
                name: "Garden".to_owned(),
                ..NewSpace::default()
            },
            at(4),
        )
        .await
        .unwrap()
        .id;
    let to_garden = GoalLink {
        goal,
        kind: LinkKind::Space,
        target: garden.get(),
    };
    links.add(to_garden, at(5)).await.unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                space: Some(garden),
                ..new("Plant the beds")
            },
            Who::Person,
            at(6),
        )
        .await
        .unwrap();
    assert_eq!(task.space, Some(garden));
    assert!(db.spaces().delete(garden).await.unwrap());
    let after = db.tasks().get(task.id).await.unwrap().unwrap();
    assert_eq!(after.space, Some(SpaceId::PERSONAL));
    assert_eq!(links.all().await.unwrap(), [to_space]);
    assert_eq!(links.drop_goal(goal).await.unwrap(), 1);
    assert_eq!(links.all().await.unwrap(), []);
}
