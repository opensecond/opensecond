//! End-to-end integration tests verifying `opensecond-route` wired into `News::tick`:
//! hard Stage 0 privacy blocking (`LocalOnly` -> `SilentIndex`), direct Space/Channel and
//! connector-rule room routing (skipping `RoomId::MAIN`), and zero cross-room leakage on mixed
//! batches.
#![expect(
    clippy::unwrap_used,
    reason = "test assertions and setup helpers panic on unexpected failures"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jiff::SignedDuration;
use opensecond_core::RoomId;
use opensecond_core::messaging::mail::MailMessage;
use opensecond_core::messaging::slack::SlackMessage;
use opensecond_core::scope::Visibility;
use opensecond_db::{Database, NewChannel, NewSpace, SettingKey, StoredConnectorRouting};
use opensecond_plugin_messaging::router::IntakePrivacyConfig;
use opensecond_plugin_messaging::{
    MESSAGING_PLUGIN_ID, MailStorage as _, PluginMailStorage, PluginSlackStorage, SlackStorage as _,
};
use opensecond_plugin_sdk::PluginStoreHandle;
use opensecond_server::plugins::DbPluginStorage;
use opensecond_server::services::connections::catalog::Source;
use serde_json::{Value, json};

const INTAKE_PRIVACY: SettingKey<IntakePrivacyConfig> =
    SettingKey::new(opensecond_plugin_sdk::intake_privacy::INTAKE_PRIVACY_SETTING_KEY);

fn msg_handle(db: &Database) -> PluginStoreHandle {
    PluginStoreHandle::new(Arc::new(DbPluginStorage::new(
        db.plugin_store(MESSAGING_PLUGIN_ID).unwrap(),
    )))
}

use crate::common::text;
use crate::messaging_fakes::Kit;

async fn room_events(db: &Database, room: RoomId) -> Vec<(String, String)> {
    db.events()
        .waiting(room, 100)
        .await
        .unwrap()
        .into_iter()
        .map(|event| (event.kind, event.text))
        .collect()
}

async fn seed_acme_eng_channel(db: &Database, now: jiff::Timestamp) -> RoomId {
    let acme = db
        .spaces()
        .create(
            &NewSpace {
                name: "Acme".to_owned(),
                slug: Some("acme".to_owned()),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let eng_room = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "eng".to_owned(),
                space: acme.id,
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    db.connections()
        .set_bindings(&Source::Slack("acme".to_owned()).object(), &[acme.id], now)
        .await
        .unwrap();
    eng_room.id
}

#[tokio::test]
async fn local_only_chat_never_emits_to_main_or_cloud_room_even_with_override_and_urgent_text() {
    let kit = Kit::new().await;
    let db = Database::connect(&kit.app.url).await.unwrap();
    let now = kit.now();

    let work_room = db.rooms().create_owner("Work", None, now).await.unwrap();

    let mut local_only_chats = BTreeSet::new();
    local_only_chats.insert("wa:private".to_owned());
    let mut chat_room_overrides = BTreeMap::new();
    chat_room_overrides.insert("wa:private".to_owned(), RoomId::MAIN.get());
    let mut source_room_overrides = BTreeMap::new();
    source_room_overrides.insert("whatsapp".to_owned(), work_room.id.get());

    db.settings()
        .set(
            &INTAKE_PRIVACY,
            &IntakePrivacyConfig {
                local_only_chats,
                chat_room_overrides,
                source_room_overrides,
                ..IntakePrivacyConfig::default()
            },
        )
        .await
        .unwrap();

    kit.mac.answers(
        "/changes",
        &json!([{
            "id": "wa:private",
            "name": "PrivateHome",
            "source": "WhatsApp",
            "group": false,
            "incoming": 1,
            "outgoing": 0
        }]),
    );
    kit.mac.answers(
        "/read",
        &json!([{
            "at": (now - SignedDuration::from_mins(2)).to_string(),
            "fromMe": false,
            "sender": "PrivateHome",
            "text": "TOP_SECRET_HOME_MSG call me asap"
        }]),
    );

    let news = kit.app.state.messaging().unwrap().news().clone();
    news.tick().await;

    assert_eq!(db.events().waiting_rooms().await.unwrap().len(), 0);
    assert_eq!(room_events(&db, RoomId::MAIN).await.len(), 0);
    assert_eq!(room_events(&db, work_room.id).await.len(), 0);

    let paths = kit.mac.paths();
    assert!(
        paths.iter().all(|path| !path.contains("wa%3Aprivate")),
        "local-only chat must never be fetched via /read: {paths:?}"
    );

    let logs = db.log().recent(50).await.unwrap();
    for entry in &logs {
        assert!(!entry.text.contains("TOP_SECRET_HOME_MSG"));
        assert!(!entry.text.contains("PrivateHome"));
        assert!(!entry.text.contains("wa:private"));
    }

    let mark = kit.app.call_tool("context", json!({})).await;
    let mark: Value = serde_json::from_str(text(&mark)).unwrap();
    assert!(
        mark["at"].as_str().is_some_and(|at| !at.is_empty()),
        "watermark must advance for local-only rounds: {mark}"
    );

    // Subsequent tick sees no new messages and emits nothing.
    kit.later(120);
    kit.mac.answers("/changes", &json!([]));
    news.tick().await;
    assert_eq!(db.events().waiting_rooms().await.unwrap().len(), 0);
}

#[tokio::test]
async fn space_bound_slack_and_connector_routed_gmail_skip_main() {
    let kit = Kit::new().await;
    let db = Database::connect(&kit.app.url).await.unwrap();
    let now = kit.now();

    let eng_room = seed_acme_eng_channel(&db, now).await;

    let q1_room = db.rooms().create_owner("Q1 Ops", None, now).await.unwrap();
    let mut project_defaults = BTreeMap::new();
    project_defaults.insert("Q1 Ops".to_owned(), "gmail:work".to_owned());
    db.connections()
        .put_connector_routing(
            &StoredConnectorRouting {
                connector: "gmail".to_owned(),
                project_defaults,
                ..StoredConnectorRouting::default()
            },
            now,
        )
        .await
        .unwrap();

    let msg_at = now - SignedDuration::from_mins(5);
    let msg_store = msg_handle(&db);
    PluginSlackStorage::new(msg_store.clone())
        .add(&SlackMessage {
            id: "acme:C1:1.0".to_owned(),
            workspace: "acme".to_owned(),
            who: "#eng".to_owned(),
            body: "SLACK_ENG_DEPLOY_OK".to_owned(),
            at: msg_at,
            from_me: false,
            sender: Some("Dev".to_owned()),
            channel: Some("C1".to_owned()),
        })
        .await
        .unwrap();
    PluginMailStorage::new(msg_store)
        .add(&MailMessage {
            id: "work:m1".to_owned(),
            account: "work".to_owned(),
            chat: "email:work:ops@example.com".to_owned(),
            who: "Ops".to_owned(),
            sender: "Ops <ops@example.com>".to_owned(),
            from_me: false,
            subject: "Q1 Report".to_owned(),
            body: "GMAIL_Q1_NUMBERS".to_owned(),
            at: msg_at,
            got: msg_at,
            loud: true,
            thread: None,
        })
        .await
        .unwrap();

    kit.mac.answers("/changes", &json!([]));
    let news = kit.app.state.messaging().unwrap().news().clone();
    news.tick().await;

    assert_eq!(room_events(&db, RoomId::MAIN).await.len(), 0);

    let eng_events = room_events(&db, eng_room).await;
    assert_eq!(eng_events.len(), 1);
    assert!(eng_events[0].1.contains("SLACK_ENG_DEPLOY_OK"));
    assert!(!eng_events[0].1.contains("GMAIL_Q1_NUMBERS"));

    let q1_events = room_events(&db, q1_room.id).await;
    assert_eq!(q1_events.len(), 1);
    assert!(q1_events[0].1.contains("GMAIL_Q1_NUMBERS"));
    assert!(!q1_events[0].1.contains("SLACK_ENG_DEPLOY_OK"));
}

#[tokio::test]
async fn mixed_batch_isolates_local_only_space_bound_and_unassigned_chats() {
    let kit = Kit::new().await;
    let db = Database::connect(&kit.app.url).await.unwrap();
    let now = kit.now();

    let eng_room = seed_acme_eng_channel(&db, now).await;

    let mut local_only_sources = BTreeSet::new();
    local_only_sources.insert("whatsapp".to_owned());
    db.settings()
        .set(
            &INTAKE_PRIVACY,
            &IntakePrivacyConfig {
                local_only_sources,
                ..IntakePrivacyConfig::default()
            },
        )
        .await
        .unwrap();

    let msg_at = now - SignedDuration::from_mins(4);
    kit.mac.answers(
        "/changes",
        &json!([
            {
                "id": "wa:family",
                "name": "HomeGroup",
                "source": "WhatsApp",
                "group": true,
                "incoming": 1,
                "outgoing": 0
            },
            {
                "id": "imessage:sam",
                "name": "Sam",
                "source": "iMessage",
                "group": false,
                "incoming": 1,
                "outgoing": 0
            }
        ]),
    );
    kit.mac.answers(
        "/read?chat=imessage%3Asam&limit=4",
        &json!([{
            "at": msg_at.to_string(),
            "fromMe": false,
            "sender": "Sam",
            "text": "UNASSIGNED_LUNCH_NOTE"
        }]),
    );
    PluginSlackStorage::new(msg_handle(&db))
        .add(&SlackMessage {
            id: "acme:C1:2.0".to_owned(),
            workspace: "acme".to_owned(),
            who: "#eng".to_owned(),
            body: "WORK_DEPLOY_TOKEN".to_owned(),
            at: msg_at,
            from_me: false,
            sender: Some("Dev".to_owned()),
            channel: Some("C1".to_owned()),
        })
        .await
        .unwrap();

    let news = kit.app.state.messaging().unwrap().news().clone();
    news.tick().await;

    let rooms_waiting: BTreeSet<RoomId> = db
        .events()
        .waiting_rooms()
        .await
        .unwrap()
        .into_iter()
        .map(|(room_id, _)| room_id)
        .collect();
    let expected_rooms: BTreeSet<RoomId> = [RoomId::MAIN, eng_room].into_iter().collect();
    assert_eq!(rooms_waiting, expected_rooms);

    let main_events = room_events(&db, RoomId::MAIN).await;
    assert_eq!(main_events.len(), 1);
    assert!(main_events[0].1.contains("UNASSIGNED_LUNCH_NOTE"));
    assert!(!main_events[0].1.contains("WORK_DEPLOY_TOKEN"));
    assert!(!main_events[0].1.contains("PRIVATE_FAMILY_SECRET"));
    assert!(!main_events[0].1.contains("HomeGroup"));

    let eng_events = room_events(&db, eng_room).await;
    assert_eq!(eng_events.len(), 1);
    assert!(eng_events[0].1.contains("WORK_DEPLOY_TOKEN"));
    assert!(!eng_events[0].1.contains("UNASSIGNED_LUNCH_NOTE"));
    assert!(!eng_events[0].1.contains("PRIVATE_FAMILY_SECRET"));
    assert!(!eng_events[0].1.contains("HomeGroup"));

    let paths = kit.mac.paths();
    assert!(paths.iter().all(|path| !path.contains("wa%3Afamily")));

    let logs = db.log().recent(50).await.unwrap();
    for entry in &logs {
        assert!(!entry.text.contains("PRIVATE_FAMILY_SECRET"));
        assert!(!entry.text.contains("wa:family"));
        assert!(!entry.text.contains("HomeGroup"));
    }
}
