//! `/api/spaces` and `/api/connections` (ADR 0046): Spaces made, changed and deleted (never the
//! Personal one); one list of connections with their state, Spaces, policies and the week's
//! numbers; and the gate every connection-bound tool call goes through: pause, Space isolation,
//! `ask` and `never`, each leaving an append-only ledger row.

use std::time::Duration;

use http_body_util::BodyExt as _;
use opensecond_api::connections::{
    ConnectionActivityPage, ConnectionStatus, ConnectionView, ConnectionsPage, GroupPolicy,
};
use opensecond_api::paths;
use opensecond_api::spaces::{SpaceView, SpacesPage};
use opensecond_core::RoomId;
use opensecond_core::scope::Visibility;
use opensecond_db::{Database, NewChannel};
use serde_json::json;

use crate::common::{Call, TestApp};

/// The one text of a tool's result, and whether it was an error.
fn said(result: &opensecond_api::mcp::CallToolResult) -> (String, bool) {
    let text = result
        .content
        .iter()
        .filter_map(|c| c.as_text())
        .collect::<Vec<_>>()
        .join("\n");
    (text, result.is_error == Some(true))
}

fn group(view: &ConnectionView, id: &str) -> GroupPolicy {
    let found = view.groups.iter().find(|g| g.id == id);
    assert!(found.is_some(), "{} has no {id} group", view.id);
    found.map_or(GroupPolicy::Never, |g| g.policy.clone())
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "every Space route and status, in order"
)]
pub(crate) async fn spaces_are_listed_made_changed_and_deleted_but_never_the_personal_one() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    assert_eq!(app.call(Call::get(paths::SPACES)).await.status, 401);
    let page: SpacesPage = app
        .call(Call::get(paths::SPACES).token(&session))
        .await
        .read_as();
    assert_eq!(page.spaces.len(), 1);
    assert!(page.spaces[0].personal);
    assert_eq!(page.spaces[0].home, Some(RoomId::MAIN.get()));

    // Made.
    let unsigned = Call::post(paths::SPACES).json(&json!({ "name": "Office" }));
    assert_eq!(app.call(unsigned).await.status, 401);
    for bad in [
        json!({ "name": "  " }),
        json!({ "name": "Office", "slug": "Not A Slug" }),
        json!({ "name": "Office", "accent": "blue" }),
    ] {
        let answer = app
            .call(Call::post(paths::SPACES).token(&session).json(&bad))
            .await;
        assert_eq!(answer.status, 400, "{bad}: {}", answer.text);
    }
    let made = app
        .call(Call::post(paths::SPACES).token(&session).json(&json!({
            "name": "Office",
            "slug": "office",
            "accent": "#336699",
            "description": "The day job"
        })))
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    let office: SpaceView = made.read_as();
    assert_eq!(office.kind, "shared");
    assert!(!office.personal);

    // Changed.
    let path = paths::space(office.id);
    assert_eq!(
        app.call(Call::patch(&path).json(&json!({ "name": "x" })))
            .await
            .status,
        401
    );
    let changed = app
        .call(
            Call::patch(&path)
                .token(&session)
                .json(&json!({ "name": "Office AI", "description": "", "defaultModel": "opus" })),
        )
        .await;
    assert_eq!(changed.status, 200, "{}", changed.text);
    let changed: SpaceView = changed.read_as();
    assert_eq!(changed.name, "Office AI");
    assert_eq!(changed.description, None, "an empty string clears it");
    assert_eq!(changed.accent.as_deref(), Some("#336699"), "left out: kept");
    assert_eq!(changed.default_model.as_deref(), Some("opus"));
    assert_eq!(
        app.call(
            Call::patch(&path)
                .token(&session)
                .json(&json!({ "accent": "red" }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::space(99))
                .token(&session)
                .json(&json!({ "name": "x" }))
        )
        .await
        .status,
        404
    );

    // Deleted: never the Personal Space, nor one rooms still belong to.
    assert_eq!(app.call(Call::delete(&path)).await.status, 401);
    let personal = app
        .call(Call::delete(&paths::space(1)).token(&session))
        .await;
    assert_eq!(personal.status, 409, "{}", personal.text);
    let db = Database::connect(&app.url).await.unwrap();
    let other: SpaceView = app
        .call(
            Call::post(paths::SPACES)
                .token(&session)
                .json(&json!({ "name": "Other" })),
        )
        .await
        .read_as();
    db.scopes()
        .create_channel(
            NewChannel {
                name: "standup".to_owned(),
                space: opensecond_core::SpaceId::new(other.id),
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    assert_eq!(
        app.call(Call::delete(&paths::space(other.id)).token(&session))
            .await
            .status,
        409
    );
    assert_eq!(
        app.call(Call::delete(&path).token(&session)).await.status,
        204
    );
    assert_eq!(
        app.call(Call::delete(&path).token(&session)).await.status,
        404
    );
    let page: SpacesPage = app
        .call(Call::get(paths::SPACES).token(&session))
        .await
        .read_as();
    assert_eq!(
        page.spaces
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["Personal", "Other"]
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one connection's whole life: list, Spaces, policies, pause, ledger, disconnect"
)]
pub(crate) async fn connections_are_one_list_and_every_call_goes_through_the_gate() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let chrome_store = opensecond_plugin_hands::PluginChromeProfileStore::new(
        opensecond_plugin_sdk::PluginStoreHandle::new(std::sync::Arc::new(
            opensecond_server::plugins::DbPluginStorage::new(
                db.plugin_store(opensecond_plugin_hands::HANDS_PLUGIN_ID)
                    .unwrap(),
            ),
        )),
    );
    let profile = opensecond_plugin_hands::ChromeProfileStore::insert(
        &chrome_store,
        "work",
        "Work",
        "hash-1",
        app.clock_now(),
    )
    .await
    .unwrap();
    let chrome_id = format!("chrome:{}", profile.id);
    let office: SpaceView = app
        .call(
            Call::post(paths::SPACES)
                .token(&session)
                .json(&json!({ "name": "Office" })),
        )
        .await
        .read_as();
    let office_room = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "office-standup".to_owned(),
                space: opensecond_core::SpaceId::new(office.id),
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap()
        .id;

    // The list: every source in one shape.
    assert_eq!(app.call(Call::get(paths::CONNECTIONS)).await.status, 401);
    assert_eq!(
        app.call(
            Call::get(paths::CONNECTIONS)
                .token(&session)
                .query("space=abc")
        )
        .await
        .status,
        400
    );
    let page: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    let chrome = page
        .connections
        .iter()
        .find(|c| c.id == chrome_id)
        .expect("the paired profile is listed");
    assert_eq!(chrome.kind.as_str(), "device");
    assert_eq!(chrome.spaces, [1], "unbound: the Personal Space only");
    assert_eq!(chrome.state, ConnectionStatus::Asleep, "paired, not online");
    assert_eq!(group(chrome, "change"), GroupPolicy::Allow);
    assert!(chrome.groups.iter().any(|g| g.id == "pay" && g.fixed_core));
    assert!(page.connections.iter().any(|c| c.id == "hands"));
    assert!(
        page.connections
            .iter()
            .any(|c| c.id == "whatsapp:owner" && c.legacy)
    );
    let office_only: ConnectionsPage = app
        .call(
            Call::get(paths::CONNECTIONS)
                .token(&session)
                .query(&format!("space={}", office.id)),
        )
        .await
        .read_as();
    assert!(
        office_only.connections.is_empty(),
        "nothing is bound to a new Space"
    );

    // One connection.
    let one = paths::connection(&chrome_id);
    assert_eq!(app.call(Call::get(&one)).await.status, 401);
    assert_eq!(
        app.call(Call::get(&paths::connection("chrome:999")).token(&session))
            .await
            .status,
        404
    );
    let got: ConnectionView = app.call(Call::get(&one).token(&session)).await.read_as();
    assert_eq!(got.label, "Work");

    // Space isolation: a Office room is refused the Personal profile, and Main is not.
    let browse = json!({ "browser": "chrome:work" });
    let (text, error) = said(
        &app.call_tool_in(office_room, "browser_snapshot", browse.clone())
            .await,
    );
    assert!(error && text.contains("connection_space_denied"), "{text}");
    let (text, _) = said(
        &app.call_tool_in(RoomId::MAIN, "browser_snapshot", browse.clone())
            .await,
    );
    assert!(!text.contains("connection_"), "{text}");

    // The live stream hears every change.
    let unsigned = app
        .send(Call::get(paths::CONNECTION_EVENTS).request())
        .await;
    assert_eq!(unsigned.status(), 401);
    let mut events = app
        .send(
            Call::get(paths::CONNECTION_EVENTS)
                .token(&session)
                .request(),
        )
        .await;
    assert_eq!(events.status(), 200);

    // Bound to both Spaces, the Office room reaches it.
    assert_eq!(
        app.call(Call::patch(&one).json(&json!({ "paused": true })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::connection("chrome:999"))
                .token(&session)
                .json(&json!({ "paused": true }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::patch(&one)
                .token(&session)
                .json(&json!({ "spaces": [1, 999] }))
        )
        .await
        .status,
        400,
        "an unknown Space"
    );
    let bound: ConnectionView = app
        .call(
            Call::patch(&one)
                .token(&session)
                .json(&json!({ "allSpaces": true })),
        )
        .await
        .read_as();
    assert!(bound.all_spaces);
    assert_eq!(bound.spaces, [1, office.id]);
    let (text, _) = said(
        &app.call_tool_in(office_room, "browser_snapshot", browse.clone())
            .await,
    );
    assert!(!text.contains("connection_space_denied"), "{text}");
    let frame = tokio::time::timeout(Duration::from_secs(5), events.body_mut().frame())
        .await
        .expect("an event")
        .unwrap()
        .unwrap();
    let chunk = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(chunk.contains("event: connection.changed"), "{chunk}");
    assert!(chunk.contains(&chrome_id), "{chunk}");

    // Policies: a fixed-core group is never allowed, an unknown group is refused, never and
    // ask are kept apart from the credentials (a re-pair keeps them).
    let fixed = app
        .call(
            Call::patch(&one)
                .token(&session)
                .json(&json!({ "groups": { "pay": "allow" } })),
        )
        .await;
    assert_eq!(fixed.status, 409, "{}", fixed.text);
    assert_eq!(
        app.call(
            Call::patch(&one)
                .token(&session)
                .json(&json!({ "groups": { "fly": "ask" } }))
        )
        .await
        .status,
        422
    );
    let tightened: ConnectionView = app
        .call(
            Call::patch(&one)
                .token(&session)
                .json(&json!({ "groups": { "pay": "never", "change": "ask" } })),
        )
        .await
        .read_as();
    assert_eq!(group(&tightened, "pay"), GroupPolicy::Never);
    assert_eq!(group(&tightened, "change"), GroupPolicy::Ask);
    opensecond_plugin_hands::ChromeProfileStore::set_token(&chrome_store, profile.id, "hash-2")
        .await
        .unwrap();
    let after: ConnectionView = app.call(Call::get(&one).token(&session)).await.read_as();
    assert_eq!(
        group(&after, "change"),
        GroupPolicy::Ask,
        "a re-pair keeps the policy"
    );
    let (text, error) = said(
        &app.call_tool_in(
            RoomId::MAIN,
            "browser_click",
            json!({ "browser": "chrome:work", "ref": "e1" }),
        )
        .await,
    );
    assert!(error && text.contains("connection_needs_ok"), "{text}");
    let (text, _) = said(
        &app.call_tool_in(RoomId::MAIN, "browser_snapshot", browse.clone())
            .await,
    );
    assert!(
        !text.contains("connection_"),
        "reading is still allowed: {text}"
    );

    // Pause blocks every call until resume; never is final.
    let paused: ConnectionView = app
        .call(
            Call::patch(&paths::connection("hands"))
                .token(&session)
                .json(&json!({ "paused": true })),
        )
        .await
        .read_as();
    assert_eq!(paused.state, ConnectionStatus::Paused);
    let (text, error) = said(&app.call_tool("mac_apps", json!({})).await);
    assert!(error && text.contains("connection_paused"), "{text}");
    let resumed: ConnectionView = app
        .call(
            Call::patch(&paths::connection("hands"))
                .token(&session)
                .json(&json!({ "paused": false })),
        )
        .await
        .read_as();
    assert_ne!(resumed.state, ConnectionStatus::Paused);
    let (text, _) = said(&app.call_tool("mac_apps", json!({})).await);
    assert!(!text.contains("connection_paused"), "{text}");
    let read_only: ConnectionView = app
        .call(
            Call::patch(&paths::connection("hands"))
                .token(&session)
                .json(&json!({ "groups": { "change": "never" } })),
        )
        .await
        .read_as();
    assert_eq!(read_only.state, ConnectionStatus::ReadOnly);
    let (text, error) = said(
        &app.call_tool("mac_app_click", json!({ "app": "Notes", "target": "New" }))
            .await,
    );
    assert!(error && text.contains("connection_never"), "{text}");

    // The ledger: every decision, refusals included, newest first; the week's numbers count
    // only the actions that went through.
    assert_eq!(
        app.call(Call::get(&paths::connection_activity("hands")))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::get(&paths::connection_activity("nothing")).token(&session))
            .await
            .status,
        404
    );
    let hands: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("hands")).token(&session))
        .await
        .read_as();
    assert_eq!(
        hands
            .rows
            .iter()
            .map(|r| r.decision.as_str())
            .collect::<Vec<_>>(),
        ["never", "allowed", "paused"]
    );
    let chrome_rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity(&chrome_id)).token(&session))
        .await
        .read_as();
    let decisions: Vec<&str> = chrome_rows
        .rows
        .iter()
        .map(|r| r.decision.as_str())
        .collect();
    assert_eq!(
        decisions,
        ["allowed", "asked", "allowed", "allowed", "space_denied"]
    );
    assert_eq!(chrome_rows.rows[4].space, office.id.to_string());
    let page: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    assert_eq!(page.kpis.actions_this_week, 4);
    assert_eq!(page.kpis.sent_without_ok, 0);
    assert_eq!(
        page.connections
            .iter()
            .find(|c| c.id == chrome_id)
            .map(|c| c.actions_this_week),
        Some(3)
    );
    app.advance_minutes(8 * 24 * 60);
    // A week on, the session's access token has run out: sign in again.
    let session = app.sign_in().await;
    let later: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    assert_eq!(later.kpis.actions_this_week, 0, "a week later");

    // Disconnected where it lives; the ledger stays.
    assert_eq!(app.call(Call::delete(&one)).await.status, 401);
    let hands_delete = app
        .call(Call::delete(&paths::connection("hands")).token(&session))
        .await;
    assert_eq!(hands_delete.status, 409, "{}", hands_delete.text);
    assert_eq!(
        app.call(Call::delete(&one).token(&session)).await.status,
        204
    );
    assert_eq!(
        app.call(Call::delete(&one).token(&session)).await.status,
        404
    );
    let kept: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity(&chrome_id)).token(&session))
        .await
        .read_as();
    assert_eq!(kept.rows.len(), 5);
}
