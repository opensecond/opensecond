//! Result rounds (`artifacts.round` and `position`) and history-line kinds (`issue_events.kind`
//! and `round`) against a real SQLite database.
#![expect(
    clippy::too_many_lines,
    reason = "each test walks one story of a task's rounds from start to end"
)]

use opensecond_core::task::{TaskChange, Who};
use opensecond_db::{LineKind, NewArtifact, NewTask};

use crate::common::{at, database};

fn image(path: &str) -> NewArtifact {
    NewArtifact {
        reference: path.to_owned(),
        kind: "image".to_owned(),
        caption: None,
    }
}

#[tokio::test]
async fn each_batch_of_pictures_is_the_next_round_in_its_own_order() {
    let (_dir, db) = database().await;
    let t = db
        .tasks()
        .create(
            NewTask {
                title: "Grouped pill".to_owned(),
                ..NewTask::default()
            },
            Who::Assistant,
            at(1),
        )
        .await
        .unwrap();
    let artifacts = db.artifacts();

    let first = artifacts
        .attach_batch(
            t.id,
            &[image("/tmp/r1/01-a.png"), image("/tmp/r1/02-b.png")],
            None,
            Some("Stacked rows"),
            at(2),
        )
        .await
        .unwrap();
    assert_eq!(first.round, Some(1));
    assert_eq!(
        first.added.iter().map(|a| a.position).collect::<Vec<_>>(),
        [0, 1]
    );
    assert!(
        first
            .added
            .iter()
            .all(|a| a.round_label.as_deref() == Some("Stacked rows"))
    );

    // A batch the task has whole already makes no round.
    let again = artifacts
        .attach_batch(t.id, &[image("/tmp/r1/01-a.png")], None, None, at(3))
        .await
        .unwrap();
    assert_eq!(again.round, None);
    assert_eq!(again.added, Vec::new());

    // The next batch: round 2, in the caller's order; a file already attached is not a second
    // row, and a reference named twice is attached once.
    let second = artifacts
        .attach_batch(
            t.id,
            &[
                image("/tmp/r2/03-c.png"),
                image("/tmp/r2/01-a.png"),
                image("/tmp/r1/02-b.png"),
                image("/tmp/r2/02-b.png"),
                image("/tmp/r2/03-c.png"),
            ],
            None,
            None,
            at(4),
        )
        .await
        .unwrap();
    assert_eq!(second.round, Some(2));
    assert_eq!(
        second
            .added
            .iter()
            .map(|a| (a.reference.as_str(), a.position))
            .collect::<Vec<_>>(),
        [
            ("/tmp/r2/03-c.png", 0),
            ("/tmp/r2/01-a.png", 1),
            ("/tmp/r2/02-b.png", 2)
        ]
    );

    // A link alone is no round.
    let link = artifacts
        .attach_batch(
            t.id,
            &[NewArtifact {
                reference: "https://example.com/pr/1".to_owned(),
                kind: "link".to_owned(),
                caption: None,
            }],
            None,
            None,
            at(5),
        )
        .await
        .unwrap();
    assert_eq!(link.round, None);

    // An explicit round adds after what it holds.
    let more = artifacts
        .attach_batch(t.id, &[image("/tmp/r2/04-d.png")], Some(2), None, at(6))
        .await
        .unwrap();
    assert_eq!(more.round, Some(2));
    assert_eq!(more.added[0].position, 3);

    // The latest round first, each round 01 to n, results outside rounds last.
    let of = artifacts.of(&[t.id]).await.unwrap();
    assert_eq!(
        of[&t.id]
            .iter()
            .map(|a| (a.round, a.reference.as_str()))
            .collect::<Vec<_>>(),
        [
            (Some(2), "/tmp/r2/03-c.png"),
            (Some(2), "/tmp/r2/01-a.png"),
            (Some(2), "/tmp/r2/02-b.png"),
            (Some(2), "/tmp/r2/04-d.png"),
            (Some(1), "/tmp/r1/01-a.png"),
            (Some(1), "/tmp/r1/02-b.png"),
            (None, "https://example.com/pr/1"),
        ]
    );
}

#[tokio::test]
async fn history_lines_keep_their_kind_and_round() {
    let (_dir, db) = database().await;
    let tasks = db.tasks();
    let t = tasks
        .create(
            NewTask {
                title: "Ship".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
            at(1),
        )
        .await
        .unwrap();
    tasks
        .update(
            t.id,
            TaskChange {
                title: Some("Ship it".to_owned()),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
            at(2),
        )
        .await
        .unwrap();
    assert!(
        tasks
            .note_as(
                t.id,
                Who::Assistant,
                "Ready for a first look",
                LineKind::Checkpoint,
                Some(1),
                at(3)
            )
            .await
            .unwrap()
    );
    assert!(
        tasks
            .note_as(
                t.id,
                Who::Person,
                "Group them",
                LineKind::Message,
                None,
                at(4)
            )
            .await
            .unwrap()
    );
    assert!(
        tasks
            .note(t.id, Who::Worker, "Ran the tests", at(5))
            .await
            .unwrap()
    );
    let history = tasks.history(t.id).await.unwrap();
    let kinds: Vec<_> = history
        .iter()
        .map(|h| (h.text.as_str(), h.kind, h.round))
        .collect();
    assert_eq!(kinds[0], ("Created", Some(LineKind::Trace), None));
    assert!(kinds.contains(&(
        "Ready for a first look",
        Some(LineKind::Checkpoint),
        Some(1)
    )));
    assert!(kinds.contains(&("Group them", Some(LineKind::Message), None)));
    assert_eq!(
        kinds.last().copied(),
        Some(("Ran the tests", Some(LineKind::Trace), None))
    );
    assert!(
        !tasks
            .note_as(
                opensecond_core::task::TaskId::new(999),
                Who::Assistant,
                "x",
                LineKind::Trace,
                None,
                at(6)
            )
            .await
            .unwrap()
    );
    assert_eq!(LineKind::parse("checkpoint"), Some(LineKind::Checkpoint));
    assert_eq!(LineKind::parse("nope"), None);
}
