//! The phones' live activities against a real SQLite database: the `live_activity_start_tokens`
//! and `live_activities` tables.

use crate::common::{at, database, tokens};
use opensecond_core::live_activity::{ActivityKey, LiveActivityToken};
use opensecond_core::push::ApnsEnv;
use opensecond_core::task::TaskId;
use opensecond_core::{DeviceDetails, DeviceId, RoomId};
use opensecond_db::{Database, LiveActivityDevice};

const TASK: ActivityKey = ActivityKey::Task(TaskId::new(12));
const ROOM: ActivityKey = ActivityKey::Room(RoomId::new(3));

#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a bad fixture fails the test"
)]
fn token(digit: char) -> LiveActivityToken {
    LiveActivityToken::parse(&digit.to_string().repeat(160)).unwrap()
}

#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a bad fixture fails the test"
)]
async fn phone(db: &Database, name: &str) -> DeviceId {
    let details = DeviceDetails::new(Some(name), Some("Model 1"), None);
    db.sessions()
        .open(&details, &tokens(0), at(0))
        .await
        .unwrap()
}

/// Each phone's device and the first digit of its token.
fn seen(phones: &[LiveActivityDevice]) -> Vec<(DeviceId, char)> {
    phones
        .iter()
        .map(|phone| {
            (
                phone.device,
                phone.address.token.chars().next().unwrap_or('?'),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_token_given_again_replaces_the_one_before() {
    let (_dir, db) = database().await;
    let store = db.live_activities();
    let device = phone(&db, "Phone").await;
    assert!(!store.any().await.unwrap());
    for (digit, env) in [('a', ApnsEnv::Sandbox), ('b', ApnsEnv::Production)] {
        store
            .register_start(device, &token(digit), env, at(0))
            .await
            .unwrap();
        store
            .register(device, TASK, &token(digit), env, at(0))
            .await
            .unwrap();
    }
    assert!(store.any().await.unwrap());
    let showing = store.showing(TASK).await.unwrap();
    assert_eq!(seen(&showing), [(device, 'b')]);
    assert_eq!(showing[0].address.env, ApnsEnv::Production);
    assert_eq!(
        seen(&store.startable(ROOM, 3).await.unwrap()),
        [(device, 'b')]
    );
}

#[tokio::test]
async fn an_activity_is_started_once_until_it_is_forgotten() {
    let (_dir, db) = database().await;
    let store = db.live_activities();
    let device = phone(&db, "Phone").await;
    store
        .register_start(device, &token('a'), ApnsEnv::Sandbox, at(0))
        .await
        .unwrap();
    assert_eq!(
        seen(&store.startable(TASK, 1).await.unwrap()),
        [(device, 'a')]
    );
    store
        .started(device, TASK, ApnsEnv::Sandbox, at(0))
        .await
        .unwrap();
    assert_eq!(store.startable(TASK, 1).await.unwrap(), []);
    assert_eq!(store.showing(TASK).await.unwrap(), [], "no token yet");
    assert_eq!(store.startable(ROOM, 1).await.unwrap(), [], "one at most");

    store
        .register(device, TASK, &token('b'), ApnsEnv::Sandbox, at(1))
        .await
        .unwrap();
    store.close(device, TASK, at(2)).await.unwrap();
    assert_eq!(store.showing(TASK).await.unwrap(), []);
    assert_eq!(store.startable(TASK, 1).await.unwrap(), [], "closed");
    assert_eq!(
        seen(&store.startable(ROOM, 1).await.unwrap()),
        [(device, 'a')],
        "a closed one leaves its place"
    );
    assert_eq!(store.keys().await.unwrap(), [TASK]);
    store.forget_unreachable(TASK).await.unwrap();
    assert_eq!(store.keys().await.unwrap(), []);
    assert_eq!(store.startable(TASK, 1).await.unwrap().len(), 1);
}

#[tokio::test]
async fn old_rows_and_a_signed_out_phone_s_rows_go() {
    let (_dir, db) = database().await;
    let store = db.live_activities();
    let lost = phone(&db, "Lost").await;
    let kept = phone(&db, "Kept").await;
    for (device, digit) in [(lost, 'a'), (kept, 'b')] {
        store
            .register_start(device, &token(digit), ApnsEnv::Sandbox, at(0))
            .await
            .unwrap();
        store
            .register(device, TASK, &token(digit), ApnsEnv::Sandbox, at(10))
            .await
            .unwrap();
    }
    db.sessions().sign_out(lost, at(20)).await.unwrap();
    assert_eq!(seen(&store.showing(TASK).await.unwrap()), [(kept, 'b')]);
    assert_eq!(
        seen(&store.startable(ROOM, 3).await.unwrap()),
        [(kept, 'b')]
    );

    store.forget_before(at(10)).await.unwrap();
    assert_eq!(store.showing(TASK).await.unwrap().len(), 1);
    store.forget_before(at(11)).await.unwrap();
    assert_eq!(store.showing(TASK).await.unwrap(), []);

    store.forget_device(kept).await.unwrap();
    assert!(!store.any().await.unwrap());
    assert!(
        store
            .register(
                DeviceId::new(404),
                TASK,
                &token('a'),
                ApnsEnv::Sandbox,
                at(0)
            )
            .await
            .is_err(),
        "the foreign key refuses an id no device has"
    );
}
