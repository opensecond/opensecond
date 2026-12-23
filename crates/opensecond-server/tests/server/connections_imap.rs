//! `IMAP`/`SMTP` connections (`POST /api/connections/imap`), vault sealing, upstream discovery,
//! folder `scope` enforcement, `ConnectionGate` admission (`read`/`change`/`send` fixed-core),
//! cross-Space denial, `dependency_links`, `action_ledger`, and clean disconnect.

use std::sync::Arc;

use opensecond_api::connection_catalog::CatalogPage;
use opensecond_api::connections::{
    ConnectionActivityPage, ConnectionDependenciesPage, ConnectionView, ConnectionsPage,
};
use opensecond_api::paths;
use opensecond_api::spaces::SpaceView;
use opensecond_connector_core::ConnectorError;
use opensecond_connector_imap::{DEFAULT_PASSWORD_SECRET_KEY, MockMailTransport};
use opensecond_core::RoomId;
use opensecond_core::scope::Visibility;
use opensecond_core::task::{Owner, Who};
use opensecond_db::{Database, NewChannel, NewTask};
use serde_json::json;

use crate::common::{Call, TestApp};

fn said(result: &opensecond_api::mcp::CallToolResult) -> (String, bool) {
    let text = result
        .content
        .iter()
        .filter_map(|c| c.as_text())
        .collect::<Vec<_>>()
        .join("\n");
    (text, result.is_error == Some(true))
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end IMAP lifecycle: validation, vault, discovery, gate, ledger, disconnect"
)]
pub(crate) async fn imap_connections_seal_passwords_discover_folders_and_gate_mail_tools() {
    let mock = MockMailTransport::new().with_account("alice@example.com", "app-pass-1234");
    mock.add_folder("Receipts", 2);
    mock.add_folder("Sent", 3);
    mock.add_folder("Drafts", 4);
    mock.deliver(
        "INBOX",
        b"From: sender@example.com\r\nTo: alice@example.com\r\nSubject: Monthly Statement\r\nMessage-ID: <m1@example.com>\r\n\r\nStatement enclosed.\r\n".to_vec(),
    );
    mock.deliver(
        "Receipts",
        b"From: billing@example.com\r\nTo: alice@example.com\r\nSubject: Flight Receipt\r\nMessage-ID: <r1@example.com>\r\n\r\nTicket total: 350 USD.\r\n".to_vec(),
    );
    mock.deliver(
        "Sent",
        b"From: alice@example.com\r\nTo: peer@example.com\r\nSubject: Off-scope note\r\nMessage-ID: <s1@example.com>\r\n\r\nShould not be read.\r\n".to_vec(),
    );

    let transport = Arc::new(mock.clone());
    let app = TestApp::with_dependencies(
        opensecond_server::config::AuthMode::Enforce,
        move |mut deps, _| {
            deps.connections.mail_transport = Some(Arc::clone(&transport) as _);
            deps
        },
    )
    .await;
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
                name: "office-inbox".to_owned(),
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

    // 401 without session.
    assert_eq!(
        app.call(Call::post(paths::CONNECTION_IMAP).json(&json!({
            "preset": "fastmail",
            "username": "alice@example.com",
            "appPassword": "app-pass-1234",
        })))
        .await
        .status,
        401
    );

    // 400 validation errors: bad preset, missing custom host, wrong credentials, unknown Space.
    for bad in [
        json!({ "preset": "unknown", "username": "alice@example.com", "appPassword": "x" }),
        json!({ "preset": "custom", "username": "alice@example.com", "appPassword": "x" }),
        json!({
            "preset": "fastmail",
            "username": "alice@example.com",
            "appPassword": "wrong-password"
        }),
        json!({
            "preset": "fastmail",
            "username": "alice@example.com",
            "appPassword": "app-pass-1234",
            "spaces": [9999]
        }),
    ] {
        let answer = app
            .call(
                Call::post(paths::CONNECTION_IMAP)
                    .token(&session)
                    .json(&bad),
            )
            .await;
        assert_eq!(answer.status, 400, "{bad}: {}", answer.text);
    }

    // 502 when upstream mail server is transiently unreachable.
    mock.fail_next_connect(ConnectorError::transient("mail host unreachable"));
    let upstream_down = app
        .call(
            Call::post(paths::CONNECTION_IMAP)
                .token(&session)
                .json(&json!({
                    "preset": "fastmail",
                    "username": "alice@example.com",
                    "appPassword": "app-pass-1234",
                })),
        )
        .await;
    assert_eq!(upstream_down.status, 502, "{}", upstream_down.text);

    // 201 connect with preset, label, initial Space, and folder scope.
    let created = app
        .call(
            Call::post(paths::CONNECTION_IMAP)
                .token(&session)
                .json(&json!({
                    "preset": "fastmail",
                    "username": "alice@example.com",
                    "appPassword": "app-pass-1234",
                    "name": "alice",
                    "label": "Work Mail",
                    "spaces": [office.id],
                    "scope": { "folders": ["INBOX", "Receipts"] },
                })),
        )
        .await;
    assert_eq!(created.status, 201, "{}", created.text);
    let view: ConnectionView = created.read_as();
    assert_eq!(view.id, "imap:alice");
    assert_eq!(view.connector, "imap");
    assert_eq!(view.spaces, [office.id]);
    assert_eq!(view.label, "Work Mail");
    let discovery = view.discovery.expect("IMAP discovery present on connect");
    assert!(
        discovery.items.iter().any(|item| item.title == "INBOX"),
        "{discovery:?}"
    );

    // App password lives only in the encrypted vault, never plaintext in DB config or HTTP views.
    let stored = db.connectors().get("imap:alice").await.unwrap().unwrap();
    assert!(!stored.config.contains("app-pass-1234"));
    assert!(!created.text.contains("app-pass-1234"));
    let sealed = app
        .state
        .connections()
        .unwrap()
        .broker()
        .vault()
        .get("imap:alice", DEFAULT_PASSWORD_SECRET_KEY)
        .await
        .unwrap();
    assert_eq!(sealed.as_deref(), Some("app-pass-1234"));

    // Composite list, detail discovery, and Browse catalog entry.
    let listed: ConnectionsPage = app
        .call(Call::get(paths::CONNECTIONS).token(&session))
        .await
        .read_as();
    assert!(listed.connections.iter().any(|c| c.id == "imap:alice"));
    let detail: ConnectionView = app
        .call(Call::get(&paths::connection("imap:alice")).token(&session))
        .await
        .read_as();
    assert!(detail.discovery.is_some());
    let catalog: CatalogPage = app
        .call(
            Call::get(opensecond_api::connection_catalog::CATALOG)
                .query(&format!("space={}", office.id))
                .token(&session),
        )
        .await
        .read_as();
    let imap_catalog = catalog.entries.iter().find(|e| e.id == "imap").unwrap();
    assert!(imap_catalog.connected);
    assert_eq!(imap_catalog.connection_ids, ["imap:alice"]);

    // Fixed-core send group cannot be set to Allow (409 Conflict).
    let fixed_core = app
        .call(
            Call::patch(&paths::connection("imap:alice"))
                .token(&session)
                .json(&json!({ "groups": { "send": "allow" } })),
        )
        .await;
    assert_eq!(fixed_core.status, 409, "{}", fixed_core.text);

    // Create a task so gated IMAP read records a dependency link.
    let task = app
        .state
        .tasks()
        .create(
            NewTask {
                title: "Check receipts".to_owned(),
                owner: Some(Owner::Assistant),
                ..NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap()
        .id;

    // Scoped read in bound Space works and records dependency link.
    let (list_text, list_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_list_folders",
            json!({ "connection": "imap:alice" }),
        )
        .await,
    );
    assert!(!list_err && list_text.contains("Receipts"), "{list_text}");

    let (read_text, read_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_read",
            json!({
                "connection": "imap:alice",
                "folder": "Receipts",
                "task_id": task.get(),
            }),
        )
        .await,
    );
    assert!(
        !read_err && read_text.contains("Flight Receipt"),
        "{read_text}"
    );

    let deps_page: ConnectionDependenciesPage = app
        .call(Call::get(&paths::connection_dependencies("imap:alice")).token(&session))
        .await
        .read_as();
    let task_str = task.get().to_string();
    assert!(
        deps_page.links.iter().any(|l| l.subject_id == task_str),
        "{deps_page:?}"
    );

    // Reading an out-of-scope folder is rejected.
    let (oob_text, oob_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_read",
            json!({ "connection": "imap:alice", "folder": "Sent" }),
        )
        .await,
    );
    assert!(oob_err && oob_text.contains("outside"), "{oob_text}");

    // Search works in scoped folder.
    let (search_text, search_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_search",
            json!({ "connection": "imap:alice", "folder": "Receipts", "query": "Flight" }),
        )
        .await,
    );
    assert!(
        !search_err && search_text.contains("Flight"),
        "{search_text}"
    );

    // Cross-Space call from Personal room is denied cleanly.
    let (cross_text, cross_err) = said(
        &app.call_tool_in(
            RoomId::MAIN,
            "imap_read",
            json!({ "connection": "imap:alice", "folder": "INBOX" }),
        )
        .await,
    );
    assert!(
        cross_err && cross_text.contains("connection_space_denied"),
        "{cross_text}"
    );

    // Draft is Ask by default; allowing `change` permits saving drafts without sending.
    let (draft_ask, draft_ask_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_draft",
            json!({
                "connection": "imap:alice",
                "to": ["peer@example.com"],
                "subject": "Draft check",
                "body": "Saved only."
            }),
        )
        .await,
    );
    assert!(
        draft_ask_err && draft_ask.contains("connection_needs_ok"),
        "{draft_ask}"
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::connection("imap:alice"))
                .token(&session)
                .json(&json!({
                    "groups": { "change": "allow" },
                    "scope": { "folders": ["Receipts"] },
                })),
        )
        .await
        .status,
        200
    );
    let (draft_ok, draft_ok_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_draft",
            json!({
                "connection": "imap:alice",
                "to": ["peer@example.com"],
                "subject": "Draft check",
                "body": "Saved only."
            }),
        )
        .await,
    );
    assert!(!draft_ok_err && draft_ok.contains("Drafts"), "{draft_ok}");
    assert_eq!(mock.messages("Drafts").len(), 1);

    // After PATCH narrowed scope to Receipts, INBOX is now out of scope.
    let (narrowed_text, narrowed_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_read",
            json!({ "connection": "imap:alice", "folder": "INBOX" }),
        )
        .await,
    );
    assert!(
        narrowed_err && narrowed_text.contains("outside"),
        "{narrowed_text}"
    );

    // Send is fixed-core Ask -> Never, never dispatches over SMTP without approval.
    let (send_ask, send_ask_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_send",
            json!({
                "connection": "imap:alice",
                "to": ["peer@example.com"],
                "subject": "Should ask",
                "body": "Needs owner approval."
            }),
        )
        .await,
    );
    assert!(
        send_ask_err && send_ask.contains("connection_needs_ok"),
        "{send_ask}"
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::connection("imap:alice"))
                .token(&session)
                .json(&json!({ "groups": { "send": "never" } })),
        )
        .await
        .status,
        200
    );
    let (send_never, send_never_err) = said(
        &app.call_tool_in(
            office_room,
            "imap_send",
            json!({
                "connection": "imap:alice",
                "to": ["peer@example.com"],
                "subject": "Blocked",
                "body": "Never sent."
            }),
        )
        .await,
    );
    assert!(
        send_never_err && send_never.contains("connection_never"),
        "{send_never}"
    );
    assert_eq!(mock.sent().len(), 0);

    // Ledger rows reflect all gate decisions.
    let activity: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("imap:alice")).token(&session))
        .await
        .read_as();
    let decisions: Vec<&str> = activity.rows.iter().map(|r| r.decision.as_str()).collect();
    for expected in ["allowed", "space_denied", "asked", "never"] {
        assert!(decisions.contains(&expected), "{expected}: {decisions:?}");
    }
    assert!(
        activity
            .rows
            .iter()
            .any(|r| r.tool == "imap_send" && r.as_owner),
        "send decisions must be marked as_owner"
    );

    // Delete purges vault secret and ReBAC bindings while preserving ledger history.
    assert_eq!(
        app.call(Call::delete(&paths::connection("imap:alice")).token(&session))
            .await
            .status,
        204
    );
    assert_eq!(
        app.call(Call::get(&paths::connection("imap:alice")).token(&session))
            .await
            .status,
        404
    );
    let purged = app
        .state
        .connections()
        .unwrap()
        .broker()
        .vault()
        .get("imap:alice", DEFAULT_PASSWORD_SECRET_KEY)
        .await
        .unwrap();
    assert_eq!(purged, None);

    let preserved: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("imap:alice")).token(&session))
        .await
        .read_as();
    assert_ne!(preserved.rows.len(), 0);
}
