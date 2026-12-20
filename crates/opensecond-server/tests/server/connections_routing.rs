//! Multi-account connector routing rules: `GET/PUT/PATCH /api/connections/connectors/{connector}/routing`,
//! starter rules on adding a second account, and pruning on disconnect.
#![expect(
    clippy::unwrap_used,
    reason = "tests panic on unexpected status or malformed payloads"
)]

use std::collections::BTreeMap;

use opensecond_api::connections::{
    ConnectorRoutingPatch, ConnectorRoutingView, ConnectorRoutingWrite, StarterRulePreset,
    WhenUnsurePolicy,
};
use opensecond_api::paths;
use opensecond_db::{Database, StoredConnector, StoredPolicy};
use serde_json::{Value, json};

use crate::common::{Call, TestApp};

fn routing_path(connector: &str) -> String {
    paths::connector_routing(connector)
}

async fn seed_connector(
    db: &Database,
    now: jiff::Timestamp,
    id: &str,
    connector: &str,
    label: &str,
    account: &str,
) {
    db.connectors()
        .put(
            &StoredConnector {
                id: id.to_owned(),
                connector: connector.to_owned(),
                label: Some(label.to_owned()),
                account: Some(account.to_owned()),
                auth: "connected".to_owned(),
                created_at: Some(now),
                ..StoredConnector::default()
            },
            now,
        )
        .await
        .unwrap();
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "covers GET/PUT/PATCH routing statuses, persistence, and delete pruning in one flow"
)]
pub(crate) async fn routing_endpoints_persist_validate_and_cover_openapi_statuses() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let gmail_path = routing_path("gmail");
    let bad_slug_path = routing_path("Bad_Slug!");

    // 401 without bearer token across GET / PUT / PATCH.
    for call in [
        Call::get(&gmail_path),
        Call::put(&gmail_path).json(&json!({})),
        Call::patch(&gmail_path).json(&json!({})),
    ] {
        let reply = app.call(call).await;
        assert_eq!(reply.status, 401);
    }

    // 400 for malformed connector slug across GET / PUT / PATCH.
    for call in [
        Call::get(&bad_slug_path).token(&session),
        Call::put(&bad_slug_path).token(&session).json(&json!({})),
        Call::patch(&bad_slug_path).token(&session).json(&json!({})),
    ] {
        let reply = app.call(call).await;
        assert_eq!(reply.status, 400);
    }

    // Seed two Gmail accounts so live hydration is exercised.
    seed_connector(
        &db,
        now,
        "gmail:personal",
        "gmail",
        "Personal",
        "personal@example.com",
    )
    .await;
    seed_connector(&db, now, "gmail:work", "gmail", "Work", "work@example.com").await;

    // GET returns defaults hydrated with live accounts (sorted).
    let reply = app.call(Call::get(&gmail_path).token(&session)).await;
    assert_eq!(reply.status, 200);
    let initial: ConnectorRoutingView = reply.read_as();
    assert_eq!(initial.connector, "gmail");
    assert_eq!(initial.priority_order, vec!["gmail:personal", "gmail:work"]);
    assert!(initial.reply_uses_original);
    assert!(initial.project_defaults.is_empty());
    assert_eq!(initial.when_unsure, WhenUnsurePolicy::Ask);

    // PUT rejects a connection belonging to another connector (400).
    let bad_put = app
        .call(
            Call::put(&gmail_path).token(&session).json(
                &serde_json::to_value(ConnectorRoutingWrite {
                    priority_order: vec!["slack:acme".to_owned()],
                    reply_uses_original: true,
                    project_defaults: BTreeMap::new(),
                    when_unsure: WhenUnsurePolicy::Ask,
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(bad_put.status, 400);

    // PUT persists priority reorder, reply rule, project defaults, and when_unsure.
    let mut projects = BTreeMap::new();
    projects.insert("lisbon".to_owned(), "gmail:personal".to_owned());
    projects.insert("q1-plan".to_owned(), "gmail:work".to_owned());
    let put_reply = app
        .call(
            Call::put(&gmail_path).token(&session).json(
                &serde_json::to_value(ConnectorRoutingWrite {
                    priority_order: vec!["gmail:work".to_owned(), "gmail:personal".to_owned()],
                    reply_uses_original: false,
                    project_defaults: projects.clone(),
                    when_unsure: WhenUnsurePolicy::Default,
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(put_reply.status, 200);
    let saved: ConnectorRoutingView = put_reply.read_as();
    assert_eq!(saved.priority_order, vec!["gmail:work", "gmail:personal"]);
    assert!(!saved.reply_uses_original);
    assert_eq!(saved.project_defaults, projects);
    assert_eq!(saved.when_unsure, WhenUnsurePolicy::Default);
    assert!(saved.updated_at.is_some());

    // PATCH atomically sets and clears project defaults (simulating in-chat "Always use this account").
    let mut set_defaults = BTreeMap::new();
    set_defaults.insert("kitchen".to_owned(), "gmail:personal".to_owned());
    let patch_reply = app
        .call(
            Call::patch(&gmail_path).token(&session).json(
                &serde_json::to_value(ConnectorRoutingPatch {
                    set_project_defaults: Some(set_defaults),
                    clear_project_defaults: Some(vec!["q1-plan".to_owned()]),
                    when_unsure: Some(WhenUnsurePolicy::Ask),
                    ..ConnectorRoutingPatch::default()
                })
                .unwrap(),
            ),
        )
        .await;
    assert_eq!(patch_reply.status, 200);
    let patched: ConnectorRoutingView = patch_reply.read_as();
    assert_eq!(patched.priority_order, vec!["gmail:work", "gmail:personal"]);
    assert_eq!(
        patched.project_defaults.get("kitchen").map(String::as_str),
        Some("gmail:personal")
    );
    assert_eq!(
        patched.project_defaults.get("lisbon").map(String::as_str),
        Some("gmail:personal")
    );
    assert!(!patched.project_defaults.contains_key("q1-plan"));
    assert_eq!(patched.when_unsure, WhenUnsurePolicy::Ask);

    // Deleting a connection prunes it from persisted routing order and project defaults.
    let del_reply = app
        .call(Call::delete(&paths::connection("gmail:personal")).token(&session))
        .await;
    assert_eq!(del_reply.status, 204);
    let after_delete: ConnectorRoutingView = app
        .call(Call::get(&gmail_path).token(&session))
        .await
        .read_as();
    assert_eq!(after_delete.priority_order, vec!["gmail:work"]);
    assert!(after_delete.project_defaults.is_empty());
}

async fn seed_gmail_send_ask(db: &Database, now: jiff::Timestamp, id: &str, name: &str) {
    let source = opensecond_server::services::connections::catalog::Source::Gmail(name.to_owned());
    let send_spec = source.group("send").unwrap();
    let rule = opensecond_server::services::connections::gate::scoped_rule(
        &source,
        send_spec,
        opensecond_server::services::connections::catalog::Policy::Ask,
    )
    .unwrap();
    db.connections()
        .set_policy(&StoredPolicy {
            connection_id: id.to_owned(),
            action_group: "send".to_owned(),
            policy: "ask".to_owned(),
            rule: serde_json::to_string(&rule).unwrap(),
            updated_at: now,
        })
        .await
        .unwrap();
}

#[tokio::test]
pub(crate) async fn starter_rules_and_projects_apply_on_second_account_start() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    seed_connector(
        &db,
        now,
        "gmail:personal",
        "gmail",
        "Personal",
        "personal@example.com",
    )
    .await;
    seed_gmail_send_ask(&db, now, "gmail:personal", "personal").await;
    seed_connector(&db, now, "slack:acme", "slack", "Acme", "acme").await;

    let client = json!({ "clientId": "test-cid", "clientSecret": "test-csec" });

    // Reject copy_from pointing at wrong connector.
    let bad = app
        .call(
            Call::post(paths::CONNECTION_OAUTH_START)
                .token(&session)
                .json(&json!({
                    "connector": "gmail",
                    "name": "bad",
                    "client": client,
                    "starterRules": StarterRulePreset::CopyFrom,
                    "copyRulesFrom": "slack:acme"
                })),
        )
        .await;
    assert_eq!(bad.status, 400);

    // Add second account with read_only starter rules + assigned projects.
    let ok_ro = app
        .call(
            Call::post(paths::CONNECTION_OAUTH_START)
                .token(&session)
                .json(&json!({
                    "connector": "gmail",
                    "name": "work",
                    "label": "Work",
                    "client": client,
                    "starterRules": StarterRulePreset::ReadOnly,
                    "projects": ["kitchen", "q1-plan"]
                })),
        )
        .await;
    assert_eq!(ok_ro.status, 202, "{}", ok_ro.text);
    let ro_body: Value = ok_ro.read_as();
    assert_eq!(ro_body["connectionId"], "gmail:work");

    let work_detail: Value = app
        .call(Call::get(&paths::connection("gmail:work")).token(&session))
        .await
        .read_as();
    let groups = work_detail["groups"].as_array().unwrap();
    assert_eq!(
        groups.iter().find(|g| g["id"] == "read").unwrap()["policy"],
        "allow"
    );
    assert_eq!(
        groups.iter().find(|g| g["id"] == "send").unwrap()["policy"],
        "never"
    );

    // Existing default (gmail:personal) remains index 0; projects mapped to gmail:work.
    let routing: ConnectorRoutingView = app
        .call(Call::get(&routing_path("gmail")).token(&session))
        .await
        .read_as();
    assert_eq!(routing.priority_order[0], "gmail:personal");
    assert_eq!(routing.priority_order[1], "gmail:work");
    assert_eq!(
        routing.project_defaults.get("kitchen").map(String::as_str),
        Some("gmail:work")
    );
    assert_eq!(
        routing.project_defaults.get("q1-plan").map(String::as_str),
        Some("gmail:work")
    );

    // Add third account copying rules from gmail:personal.
    let ok_copy = app
        .call(
            Call::post(paths::CONNECTION_OAUTH_START)
                .token(&session)
                .json(&json!({
                    "connector": "gmail",
                    "name": "side",
                    "label": "Side project",
                    "client": client,
                    "starterRules": StarterRulePreset::CopyFrom,
                    "copyRulesFrom": "gmail:personal"
                })),
        )
        .await;
    assert_eq!(ok_copy.status, 202, "{}", ok_copy.text);
    let side_detail: Value = app
        .call(Call::get(&paths::connection("gmail:side")).token(&session))
        .await
        .read_as();
    let side_groups = side_detail["groups"].as_array().unwrap();
    assert_eq!(
        side_groups.iter().find(|g| g["id"] == "send").unwrap()["policy"],
        "ask"
    );
}
