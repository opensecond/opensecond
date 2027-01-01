//! `GET`/`PUT /api/privacy/intake`: changes persist, and the very next routing decision runs
//! under them, so a chat made local-only is blocked from Main and every cloud room at Stage 0.
#![expect(
    clippy::unwrap_used,
    reason = "test assertions and setup helpers panic on unexpected failures"
)]

use opensecond_api::intake_privacy::IntakePrivacyView;
use opensecond_api::paths;
use opensecond_core::RoomId;
use opensecond_db::{Database, SettingKey};
use opensecond_plugin_messaging::router::{
    IntakeAction, IntakeEvent, IntakePrivacyConfig, resolved_action,
};
use opensecond_route::PruneReason;
use opensecond_server::app::intake_router;
use serde_json::json;

use crate::common::{Call, TestApp};

const INTAKE_PRIVACY: SettingKey<IntakePrivacyConfig> =
    SettingKey::new(opensecond_plugin_sdk::intake_privacy::INTAKE_PRIVACY_SETTING_KEY);

async fn decide(db: &Database, chat: &str) -> opensecond_route::DecisionTrace<IntakeAction> {
    let engine = intake_router(db).load_engine().await.unwrap();
    let event = IntakeEvent::from_chat(chat, "Family", "WhatsApp", true, None, None);
    engine.decide(&event, 1_000)
}

#[tokio::test]
pub(crate) async fn intake_privacy_changes_persist_and_block_cloud_routing_at_once() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let ops = db
        .rooms()
        .create_owner("Ops", None, jiff::Timestamp::now())
        .await
        .unwrap();

    let empty = app
        .call(Call::get(paths::INTAKE_PRIVACY).token(&session))
        .await;
    assert_eq!(empty.status, 200);
    assert_eq!(
        empty.read_as::<IntakePrivacyView>(),
        IntakePrivacyView::default()
    );

    // Every WhatsApp chat goes to the Ops room (a cloud room).
    let routed = app
        .call(
            Call::put(paths::INTAKE_PRIVACY)
                .token(&session)
                .json(&json!({ "sourceRoomOverrides": { "WhatsApp": ops.id.get() } })),
        )
        .await;
    assert_eq!(routed.status, 200);
    let cloud_ops = IntakeAction::RouteRoom {
        room_id: ops.id,
        cloud_allowed: true,
    };
    assert_eq!(
        resolved_action(&decide(&db, "wa:family").await.outcome),
        cloud_ops
    );

    // Making one chat local-only keeps the override and blocks that chat at once.
    let local = app
        .call(
            Call::put(paths::INTAKE_PRIVACY)
                .token(&session)
                .json(&json!({ "localOnlyChats": ["  WA:Family "] })),
        )
        .await;
    assert_eq!(local.status, 200);
    let view: IntakePrivacyView = local.read_as();
    assert_eq!(view.local_only_chats, vec!["wa:family".to_owned()]);
    assert_eq!(
        view.source_room_overrides.get("whatsapp"),
        Some(&ops.id.get())
    );

    let blocked = decide(&db, "wa:family").await;
    assert_eq!(resolved_action(&blocked.outcome), IntakeAction::SilentIndex);
    for cloud in [IntakeAction::RouteMain, cloud_ops] {
        assert!(
            blocked
                .pruned_by_privacy
                .iter()
                .any(|p| p.action == cloud && p.reason == PruneReason::CloudEgressForbidden),
            "{cloud:?} must be pruned at Stage 0"
        );
    }
    assert!(
        blocked
            .blocked_rules
            .iter()
            .any(|rule| rule == "source_override:whatsapp")
    );
    // Other chats from the same source still follow the override.
    assert_eq!(
        resolved_action(&decide(&db, "wa:work").await.outcome),
        cloud_ops
    );

    // Clearing Ops as a local-only room lets the local-only chat land there.
    let cleared = app
        .call(
            Call::put(paths::INTAKE_PRIVACY)
                .token(&session)
                .json(&json!({ "localOnlyRooms": [ops.id.get()] })),
        )
        .await;
    assert_eq!(cleared.status, 200);
    assert_eq!(
        resolved_action(&decide(&db, "wa:family").await.outcome),
        IntakeAction::RouteRoom {
            room_id: ops.id,
            cloud_allowed: false,
        }
    );

    // The policy persists: a second connection and the API read the same thing.
    let second = Database::connect(&app.url).await.unwrap();
    let saved = second
        .settings()
        .get(&INTAKE_PRIVACY)
        .await
        .unwrap()
        .unwrap();
    assert!(saved.local_only_chats.contains("wa:family"));
    assert!(saved.local_only_rooms.contains(&ops.id.get()));
    let read = app
        .call(Call::get(paths::INTAKE_PRIVACY).token(&session))
        .await;
    assert_eq!(
        read.read_as::<IntakePrivacyView>().local_only_rooms,
        vec![ops.id.get()]
    );
}

#[tokio::test]
pub(crate) async fn intake_privacy_refuses_bad_changes_and_needs_a_session() {
    let app = TestApp::new().await;
    assert_eq!(app.call(Call::get(paths::INTAKE_PRIVACY)).await.status, 401);
    assert_eq!(
        app.call(Call::put(paths::INTAKE_PRIVACY).json(&json!({ "localOnlyChats": ["wa:1"] })))
            .await
            .status,
        401
    );

    let session = app.sign_in().await;
    let too_many: Vec<String> = (0..1_001).map(|n| format!("wa:{n}")).collect();
    for body in [
        json!({ "localOnlyChats": ["   "] }),
        json!({ "localOnlySources": ["x".repeat(300)] }),
        json!({ "localOnlyChats": too_many }),
        json!({ "localOnlyRooms": [RoomId::MAIN.get()] }),
        json!({ "localOnlyRooms": [0] }),
        json!({ "chatRoomOverrides": { "wa:1": 9_999 } }),
        json!({ "sourceRoomOverrides": { "Slack": 2, "slack": 3 } }),
        json!({ "localOnlyEverything": true }),
        json!(["not", "an", "object"]),
    ] {
        let refused = app
            .call(Call::put(paths::INTAKE_PRIVACY).token(&session).json(&body))
            .await;
        assert_eq!(refused.status, 400, "{body}");
    }

    // Nothing refused was saved.
    let read = app
        .call(Call::get(paths::INTAKE_PRIVACY).token(&session))
        .await;
    assert_eq!(
        read.read_as::<IntakePrivacyView>(),
        IntakePrivacyView::default()
    );
}
