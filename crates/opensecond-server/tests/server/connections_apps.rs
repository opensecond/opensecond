//! Apps signed in through the auth broker (ADR 0046, PR 2): Google Calendar with the owner's
//! own OAuth client and its Space selected before the sign-in, the flow and its callback, its
//! calendar taking the place of the Mac's in that Space, signing in again, and disconnecting
//! (revoked at Google, nothing left in the vault); and the owner's WhatsApp reading
//! `read_only` where there is no browser to send through.

use opensecond_api::connections::{
    ConnectionActivityPage, ConnectionFlow, ConnectionStatus, ConnectionView, ConnectionsPage,
    FlowState,
};
use opensecond_api::paths;
use opensecond_api::spaces::SpaceView;
use opensecond_core::scope::Visibility;
use opensecond_db::{Database, NewChannel};
use serde_json::json;

use crate::common::Call;
use crate::messaging_fakes::Kit;

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one app's whole way: refusals, the flow, the callback, its Space, reauth, disconnect"
)]
pub(crate) async fn apps_sign_in_through_the_broker_with_their_spaces_picked_first() {
    let kit = Kit::new().await;
    let app = &kit.app;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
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
                name: "office-plans".to_owned(),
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

    let start = |body: serde_json::Value| Call::post(paths::CONNECTION_OAUTH_START).json(&body);
    assert_eq!(
        app.call(start(json!({ "connector": "google-calendar" })))
            .await
            .status,
        401
    );
    for bad in [
        json!({ "connector": "dropbox" }),
        json!({ "connector": "google-calendar", "spaces": [999] }),
        json!({ "connector": "google-calendar", "name": "--" }),
        json!({ "connector": "google-calendar" }),
    ] {
        let answer = app.call(start(bad.clone()).token(&session)).await;
        assert_eq!(answer.status, 400, "{bad}: {}", answer.text);
    }

    let started = app
        .call(
            start(json!({
                "connector": "google-calendar",
                "name": "work",
                "label": "Work calendar",
                "spaces": [office.id],
                "client": { "clientId": "own-1", "clientSecret": "own-secret" }
            }))
            .token(&session),
        )
        .await;
    assert_eq!(started.status, 202, "{}", started.text);
    let flow: ConnectionFlow = started.read_as();
    assert_eq!(flow.connection_id, "google-calendar:work");
    let to = url::Url::parse(&flow.authorize_url).unwrap();
    let query: std::collections::BTreeMap<String, String> = to.query_pairs().into_owned().collect();
    assert_eq!(query["client_id"], "own-1", "the owner's own client");
    assert_eq!(
        query["redirect_uri"],
        "https://box.example/api/connections/oauth/callback"
    );
    assert!(query["scope"].contains("calendar.events"), "{query:?}");
    assert_eq!(query["code_challenge_method"], "S256");

    // Its Space is bound before the sign-in.
    let waiting: ConnectionView = app
        .call(Call::get(&paths::connection("google-calendar:work")).token(&session))
        .await
        .read_as();
    assert_eq!(waiting.spaces, [office.id]);
    assert_eq!(waiting.auth, "needs_setup");
    assert_eq!(waiting.label, "Work calendar");

    kit.google.token(
        200,
        json!({ "access_token": "cal-access", "refresh_token": "cal-refresh", "expires_in": 3600 }),
    );
    let back = app
        .call(
            Call::get(paths::CONNECTION_OAUTH_CALLBACK)
                .query(&format!("state={}&code=cal-code", query["state"])),
        )
        .await;
    assert_eq!(back.status, 200, "{}", back.text);
    let exchange = kit.google.forms().pop().unwrap();
    assert!(exchange.contains(&("client_id".to_owned(), "own-1".to_owned())));
    assert!(exchange.contains(&("client_secret".to_owned(), "own-secret".to_owned())));
    let done: ConnectionFlow = app
        .call(Call::get(&paths::connection_flow(&flow.flow_id)).token(&session))
        .await
        .read_as();
    assert_eq!(done.state, FlowState::Completed);
    let connected: ConnectionView = app
        .call(Call::get(&paths::connection("google-calendar:work")).token(&session))
        .await
        .read_as();
    assert_eq!(connected.auth, "connected");
    assert_eq!(connected.state, ConnectionStatus::Connected);

    // In the Office Space, the calendar is this one; adding an event asks first.
    let (text, error) = {
        let result = app
            .call_tool_in(
                office_room,
                "add_event",
                json!({
                    "title": "Focus",
                    "start": "2026-12-17T09:00:00+00:00",
                    "end": "2026-12-17T10:00:00+00:00"
                }),
            )
            .await;
        let text: String = result.content.iter().filter_map(|c| c.as_text()).collect();
        (text, result.is_error == Some(true))
    };
    assert!(error && text.contains("connection_needs_ok"), "{text}");
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("google-calendar:work")).token(&session))
        .await
        .read_as();
    assert!(
        rows.rows
            .iter()
            .any(|r| r.decision == "asked" && r.tool == "add_event")
    );

    // Signing in again: a refusal and a code the provider won't take save nothing.
    let state_of = |flow: &ConnectionFlow| {
        url::Url::parse(&flow.authorize_url)
            .unwrap()
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.into_owned())
            .unwrap()
    };
    let reauth = app
        .call(Call::post(&paths::connection_reauth("google-calendar:work")).token(&session))
        .await;
    assert_eq!(reauth.status, 200, "{}", reauth.text);
    let again: ConnectionFlow = reauth.read_as();
    let refused = app
        .call(
            Call::get(paths::CONNECTION_OAUTH_CALLBACK)
                .query(&format!("state={}&error=access_denied", state_of(&again))),
        )
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text);
    let again: ConnectionFlow = app
        .call(Call::post(&paths::connection_reauth("google-calendar:work")).token(&session))
        .await
        .read_as();
    kit.google.clear_tokens();
    kit.google.token(400, json!({ "error": "invalid_grant" }));
    let bad_code = app
        .call(
            Call::get(paths::CONNECTION_OAUTH_CALLBACK)
                .query(&format!("state={}&code=stale", state_of(&again))),
        )
        .await;
    assert_eq!(bad_code.status, 502, "{}", bad_code.text);
    assert!(
        app.state
            .connections()
            .unwrap()
            .broker()
            .signed_in("google-calendar:work")
            .await,
        "the earlier sign-in stays"
    );

    // A Gmail account on the server's own client, whose client is gone since: no sign-in
    // can start.
    kit.secret("gmail-client-id", "client-1");
    kit.secret("gmail-client-secret", "shh");
    let gmail = app
        .call(start(json!({ "connector": "gmail", "name": "home" })).token(&session))
        .await;
    assert_eq!(gmail.status, 202, "{}", gmail.text);
    std::fs::remove_file(kit.secrets.join("gmail-client-id")).unwrap();
    let no_client = app
        .call(Call::post(&paths::connection_reauth("gmail:home")).token(&session))
        .await;
    assert_eq!(no_client.status, 400, "{}", no_client.text);

    assert_eq!(
        app.call(Call::delete(&paths::connection("google-calendar:work")).token(&session))
            .await
            .status,
        204
    );
    let revoked = kit.google.revoked();
    assert!(
        revoked
            .iter()
            .any(|form| form.contains(&("token".to_owned(), "cal-refresh".to_owned()))),
        "{revoked:?}"
    );
    assert!(
        !app.state
            .connections()
            .unwrap()
            .broker()
            .signed_in("google-calendar:work")
            .await
    );
    let page: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    assert!(
        !page
            .connections
            .iter()
            .any(|c| c.id == "google-calendar:work")
    );
}

#[tokio::test]
pub(crate) async fn the_owner_s_whatsapp_is_read_only_without_a_browser_to_send_through() {
    // The test app's own browser: WhatsApp Web is driven through it.
    let with_browser = Kit::with_default_guard().await;
    let session = with_browser.app.sign_in().await;
    let page: ConnectionsPage = with_browser
        .app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    let owner = page
        .connections
        .iter()
        .find(|c| c.id == "whatsapp:owner")
        .unwrap();
    assert_ne!(owner.state, ConnectionStatus::ReadOnly);

    // No browser at all: nothing can be sent as the owner.
    let without = crate::common::TestApp::with_dependencies(
        opensecond_server::config::AuthMode::Enforce,
        |mut deps, _| {
            deps.browser =
                std::sync::Arc::new(opensecond_server::services::browser::engine::NoBrowser);
            deps
        },
    )
    .await;
    let session = without.sign_in().await;
    let page: ConnectionsPage = without
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    let owner = page
        .connections
        .iter()
        .find(|c| c.id == "whatsapp:owner")
        .unwrap();
    assert_eq!(owner.state, ConnectionStatus::ReadOnly);
}
