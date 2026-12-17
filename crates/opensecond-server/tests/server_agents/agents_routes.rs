//! Agents, approvers and trusted requesters: written whole, checked by the rules, from a
//! signed-in device only, in either auth mode.

use opensecond_core::approvals::ActionKind;
use opensecond_server::config::AuthMode;
use opensecond_server::services::approvals::StepAsk;
use serde_json::json;

use crate::approvals_common::Desk;
use crate::common::{Call, TestApp};

/// An agent is made (in a room of its own), changed, given its lists and deleted; the default
/// agent keeps what makes it the default; an agent with approval history is kept.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "every route of an agent, with its refusals"
)]
pub(crate) async fn agents_are_made_changed_and_deleted() {
    let desk = Desk::new().await;
    let app = &desk.app;
    let session = &desk.session;
    let post =
        |body: serde_json::Value| app.call(Call::post("/api/agents").token(session).json(&body));

    let listed = app.call(Call::get("/api/agents").token(session)).await;
    assert_eq!(listed.status, 200);
    assert_eq!(listed.json()["agents"][0]["id"], "main");
    assert_eq!(listed.json()["agents"][1]["id"], "client-a");

    let blank = post(json!({ "id": "client-b", "name": " ", "principal": "Example" })).await;
    assert_eq!(blank.status, 400);
    let in_main =
        post(json!({ "id": "client-b", "name": "B", "principal": "Example", "room": 1 })).await;
    assert_eq!(in_main.status, 400, "Main is the default agent's room");
    let taken = post(json!({ "id": "client-a", "name": "B", "principal": "Example" })).await;
    assert_eq!(taken.status, 409);
    let main = post(json!({ "id": "main", "name": "B", "principal": "Example" })).await;
    assert_eq!(main.status, 409);
    let made =
        post(json!({ "id": "client-b", "name": "Example desk", "principal": "Example" })).await;
    assert_eq!(made.status, 200, "{}", made.text);
    assert_ne!(made.json()["agent"]["room"], 1);

    let page = app
        .call(Call::get("/api/agents/client-b").token(session))
        .await;
    assert_eq!(page.status, 200);
    assert_eq!(page.json()["agent"]["name"], "Example desk");
    assert_eq!(
        app.call(Call::get("/api/agents/nobody").token(session))
            .await
            .status,
        404
    );

    let patch = |path: &str, body: serde_json::Value| {
        app.call(Call::patch(path).token(session).json(&body))
    };
    let renamed = patch(
        "/api/agents/client-b",
        json!({ "name": "Renamed", "enabled": false }),
    )
    .await;
    assert_eq!(renamed.status, 200);
    assert_eq!(renamed.json()["agent"]["enabled"], false);
    assert_eq!(
        patch("/api/agents/main", json!({ "persona": "Be someone else" }))
            .await
            .status,
        400,
        "the default agent gets no persona"
    );
    assert_eq!(
        patch("/api/agents/nobody", json!({ "name": "X" }))
            .await
            .status,
        404
    );

    let put =
        |path: &str, body: serde_json::Value| app.call(Call::put(path).token(session).json(&body));
    let lists = [
        (
            "channels",
            json!({ "channels": [{ "kind": "whatsapp", "address": "120363000000000000@g.us" }] }),
            json!({ "channels": [{ "kind": "slack", "workspace": "T0EXAMPLE", "address": "C0EXAMPLE" }] }),
        ),
        (
            "tools",
            json!({ "tools": [{ "kind": "server", "name": "tasks" }, { "kind": "mcp", "name": "example-admin", "config": "/srv/example/mcp.json" }] }),
            json!({ "tools": [{ "kind": "server", "name": "slack_send" }] }),
        ),
        (
            "accounts",
            json!({ "accounts": [{ "label": "admin", "secret": "example-admin-token" }] }),
            json!({ "accounts": [{ "label": "Not A Label", "secret": "example-admin-token" }] }),
        ),
        (
            "policies",
            json!({ "policies": [{ "kind": "deploy", "approver": "example-lead" }] }),
            json!({ "policies": [{ "kind": "payment", "approver": "example-lead" }] }),
        ),
    ];
    for (list, good, refused) in lists {
        let list_path = format!("/api/agents/client-b/{list}");
        let written = put(&list_path, good.clone()).await;
        assert_eq!(written.status, 200, "{list}: {}", written.text);
        assert_eq!(written.json()[list], good[list], "{list}");
        assert_eq!(put(&list_path, refused).await.status, 400, "{list}");
        assert_eq!(
            put(&format!("/api/agents/nobody/{list}"), good)
                .await
                .status,
            404,
            "{list}"
        );
    }
    assert_eq!(
        put("/api/agents/main/tools", json!({ "tools": [] }))
            .await
            .status,
        400,
        "the default agent's tools are never narrowed"
    );

    let delete = |path: &str| app.call(Call::delete(path).token(session));
    assert_eq!(delete("/api/agents/main").await.status, 400);
    assert_eq!(delete("/api/agents/nobody").await.status, 404);
    desk.app
        .state
        .approvals()
        .request(
            &desk.agent,
            &StepAsk {
                kind: ActionKind::Post,
                target: "example blog".to_owned(),
                summary: "A post".to_owned(),
                text: Some("Hello".to_owned()),
                files: Vec::new(),
                amount_cents: None,
                task: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        delete("/api/agents/client-a").await.status,
        409,
        "approval history outlives nothing it names"
    );
    let deleted = delete("/api/agents/client-b").await;
    assert_eq!(deleted.status, 200);
    assert_eq!(deleted.json()["agents"].as_array().unwrap().len(), 2);
}

/// Approvers are added, changed and deleted (not while a policy names one); the trusted
/// requesters are replaced whole.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "every route of an approver and of the trusted requesters, with their refusals"
)]
pub(crate) async fn approvers_and_trusted_requesters_are_kept() {
    let desk = Desk::new().await;
    let app = &desk.app;
    let session = &desk.session;

    let listed = app.call(Call::get("/api/approvers").token(session)).await;
    assert_eq!(listed.status, 200);
    assert_eq!(listed.json()["approvers"][0]["id"], "example-lead");
    let post =
        |body: serde_json::Value| app.call(Call::post("/api/approvers").token(session).json(&body));
    assert_eq!(
        post(json!({ "id": "example-cto", "name": "Example CTO" }))
            .await
            .status,
        400,
        "an approver is reached somehow"
    );
    assert_eq!(
        post(json!({ "id": "example-lead", "name": "Again", "slackWorkspace": "T0EXAMPLE", "slackUser": "U0OTHER" }))
            .await
            .status,
        409
    );
    let made = post(json!({ "id": "example-cto", "name": "Example CTO", "slackWorkspace": "T0EXAMPLE", "slackUser": "U0CTO" })).await;
    assert_eq!(made.status, 200);

    let patch = |path: &str, body: serde_json::Value| {
        app.call(Call::patch(path).token(session).json(&body))
    };
    let changed = patch(
        "/api/approvers/example-cto",
        json!({ "name": "Example chief", "link": true }),
    )
    .await;
    assert_eq!(changed.status, 200);
    assert_eq!(changed.json()["name"], "Example chief");
    assert_eq!(changed.json()["slackUser"], "U0CTO");
    assert_eq!(
        patch(
            "/api/approvers/example-cto",
            json!({ "slackWorkspace": null, "slackUser": null })
        )
        .await
        .status,
        400,
        "a change that leaves no way to reach them"
    );
    assert_eq!(
        patch("/api/approvers/nobody", json!({ "name": "X" }))
            .await
            .status,
        404
    );

    let delete = |path: &str| app.call(Call::delete(path).token(session));
    assert_eq!(
        delete("/api/approvers/example-lead").await.status,
        409,
        "a policy names it"
    );
    desk.app
        .state
        .approvals()
        .request(
            &desk.agent,
            &StepAsk {
                kind: ActionKind::Post,
                target: "example blog".to_owned(),
                summary: "A post".to_owned(),
                text: Some("Hello".to_owned()),
                files: Vec::new(),
                amount_cents: None,
                task: None,
            },
        )
        .await
        .unwrap();
    desk.set_policies(&json!([])).await;
    assert_eq!(
        delete("/api/approvers/example-lead").await.status,
        409,
        "an open request still names it: a new approver with its id must not decide it"
    );
    assert_eq!(delete("/api/approvers/nobody").await.status, 404);
    let deleted = delete("/api/approvers/example-cto").await;
    assert_eq!(deleted.status, 200);
    assert_eq!(deleted.json()["approvers"].as_array().unwrap().len(), 1);

    let read = app
        .call(Call::get("/api/trusted-requesters").token(session))
        .await;
    assert_eq!(read.status, 200);
    assert_eq!(read.json()["requesters"], json!([]));
    let list = json!({ "requesters": [
        { "requester": "Example teammate", "agent": "client-a" },
        { "requester": "Example partner", "agent": null },
    ]});
    let written = app
        .call(
            Call::put("/api/trusted-requesters")
                .token(session)
                .json(&list),
        )
        .await;
    assert_eq!(written.status, 200, "{}", written.text);
    assert_eq!(written.json()["requesters"].as_array().unwrap().len(), 2);
    let unknown = app
        .call(
            Call::put("/api/trusted-requesters")
                .token(session)
                .json(&json!({ "requesters": [{ "requester": "Someone", "agent": "nobody" }] })),
        )
        .await;
    assert_eq!(unknown.status, 400);
}

/// Every owner route needs a signed-in device, in either auth mode: report mode's pass is for
/// reading the app, never for configuring agents or deciding approvals.
#[tokio::test]
pub(crate) async fn every_owner_route_needs_a_signed_in_device() {
    let routes = [
        Call::get("/api/agents"),
        Call::post("/api/agents").json(&json!({ "id": "client-b", "name": "B", "principal": "P" })),
        Call::get("/api/agents/main"),
        Call::patch("/api/agents/main").json(&json!({})),
        Call::delete("/api/agents/client-b"),
        Call::put("/api/agents/client-b/channels").json(&json!({ "channels": [] })),
        Call::put("/api/agents/client-b/tools").json(&json!({ "tools": [] })),
        Call::put("/api/agents/client-b/accounts").json(&json!({ "accounts": [] })),
        Call::put("/api/agents/client-b/policies").json(&json!({ "policies": [] })),
        Call::get("/api/agents/client-b/exemptions"),
        Call::put("/api/agents/client-b/exemptions").json(&json!({ "exemptions": [] })),
        Call::get("/api/approvers"),
        Call::post("/api/approvers")
            .json(&json!({ "id": "x", "name": "X", "slackWorkspace": "T0X", "slackUser": "U0X" })),
        Call::patch("/api/approvers/x").json(&json!({})),
        Call::delete("/api/approvers/x"),
        Call::get("/api/trusted-requesters"),
        Call::put("/api/trusted-requesters").json(&json!({ "requesters": [] })),
        Call::get("/api/approvals"),
        Call::get("/api/approvals/1"),
        Call::post("/api/approvals/1/decision")
            .json(&json!({ "decision": "approve", "payloadHash": "00".repeat(32) })),
        Call::post("/api/approvals/1/withdraw").json(&json!({})),
        Call::post("/api/approvals/1/use").json(&json!({})),
    ];
    for mode in [AuthMode::Enforce, AuthMode::Report] {
        let app = TestApp::with_mode(mode).await;
        for call in routes.clone() {
            let answer = app.call(call.clone()).await;
            assert_eq!(answer.status, 401, "{mode:?} {call:?}: {}", answer.text);
        }
    }
}

/// An agent's exemptions are written whole, read back, and refused for the fixed core, the
/// default agent, a pattern that is only `*` and an agent that isn't there.
#[tokio::test]
pub(crate) async fn exemptions_are_kept_and_the_fixed_core_is_refused() {
    let desk = Desk::new().await;
    let app = &desk.app;
    let session = &desk.session;
    let put =
        |path: &str, body: serde_json::Value| app.call(Call::put(path).token(session).json(&body));
    let good = json!({ "exemptions": [
        { "kind": "merge", "target": "example/*:staging" },
        { "kind": "deploy", "target": "POST api.example.com/v1/items*" },
    ] });
    let written = put("/api/agents/client-a/exemptions", good.clone()).await;
    assert_eq!(written.status, 200, "{}", written.text);
    assert_eq!(written.json()["exemptions"], good["exemptions"]);
    let read = app
        .call(Call::get("/api/agents/client-a/exemptions").token(session))
        .await;
    assert_eq!(read.json()["exemptions"], good["exemptions"]);
    for refused in [
        json!({ "exemptions": [{ "kind": "payment", "target": "shop.example.com/*" }] }),
        json!({ "exemptions": [{ "kind": "merge", "target": "*" }] }),
    ] {
        assert_eq!(
            put("/api/agents/client-a/exemptions", refused).await.status,
            400
        );
    }
    assert_eq!(
        put("/api/agents/main/exemptions", good.clone())
            .await
            .status,
        400,
        "the default agent has none"
    );
    assert_eq!(put("/api/agents/nobody/exemptions", good).await.status, 404);
    assert_eq!(
        app.call(Call::get("/api/agents/nobody/exemptions").token(session))
            .await
            .status,
        404
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end verification of space-scoped agents, validation errors, and guest visibility"
)]
pub(crate) async fn space_scoped_agent_filtering_and_validation() {
    use opensecond_core::SpaceId;
    use opensecond_db::{Database, NewChannel, NewSpace};

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let eng = db
        .spaces()
        .create(
            &NewSpace {
                name: "Engineering".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();
    let northwind = db
        .spaces()
        .create(
            &NewSpace {
                name: "Client Northwind".to_owned(),
                ..NewSpace::default()
            },
            now,
        )
        .await
        .unwrap();

    // 422: External-principal agent cannot target Personal Space (explicitly or by default).
    for body in [
        json!({
            "id": "ext-personal-default",
            "name": "External Default",
            "principal": "Northwind Corp",
            "principalKind": "external_principal"
        }),
        json!({
            "id": "ext-personal-explicit",
            "name": "External Explicit",
            "principal": "Northwind Corp",
            "homeSpace": 1,
            "principalKind": "external_principal"
        }),
    ] {
        let resp = app
            .call(Call::post("/api/agents").token(&session).json(&body))
            .await;
        assert_eq!(resp.status, 422, "{}", resp.text);
        assert_eq!(
            resp.json()["code"],
            "external_principal_personal_space_forbidden"
        );
    }

    // 403: Initial brain target lacking grant in homeSpace is denied cleanly without creating agent.
    let denied_brain = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "eng-denied-brain",
            "name": "Denied Brain",
            "principal": "owner",
            "homeSpace": eng.id.get(),
            "principalKind": "internal_specialist",
            "brain": {
                "primary": {
                    "device": "missing-box",
                    "instanceId": "ungranted",
                    "driver": "claude",
                    "continuationFamily": "claude",
                    "model": "claude-sonnet-4-6"
                }
            }
        })))
        .await;
    assert_eq!(denied_brain.status, 403, "{}", denied_brain.text);
    assert_eq!(denied_brain.json()["code"], "space_compute_denied");
    assert_eq!(
        app.call(Call::get("/api/agents/eng-denied-brain").token(&session))
            .await
            .status,
        404
    );

    // Create internal specialist & disabled specialist in Engineering, plus external principal in Client Northwind.
    let eng_lead = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "eng-lead",
            "name": "Engineering Lead",
            "principal": "owner",
            "homeSpace": eng.id.get(),
            "principalKind": "internal_specialist"
        })))
        .await;
    assert_eq!(eng_lead.status, 200, "{}", eng_lead.text);
    assert_eq!(eng_lead.json()["agent"]["homeSpace"], eng.id.get());
    assert_eq!(
        eng_lead.json()["agent"]["principalKind"],
        "internal_specialist"
    );

    let eng_disabled = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "eng-disabled",
            "name": "Disabled Specialist",
            "principal": "owner",
            "homeSpace": eng.id.get(),
            "enabled": false
        })))
        .await;
    assert_eq!(eng_disabled.status, 200, "{}", eng_disabled.text);

    let liaison = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "northwind-liaison",
            "name": "Northwind Liaison",
            "principal": "Northwind Corp",
            "homeSpace": northwind.id.get(),
            "principalKind": "external_principal"
        })))
        .await;
    assert_eq!(liaison.status, 200, "{}", liaison.text);
    assert_eq!(liaison.json()["agent"]["homeSpace"], northwind.id.get());
    assert_eq!(
        liaison.json()["agent"]["principalKind"],
        "external_principal"
    );

    // Create personal helper, then attempt PATCH to external_principal -> 422.
    let helper = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "personal-helper",
            "name": "Personal Helper",
            "principal": "owner"
        })))
        .await;
    assert_eq!(helper.status, 200, "{}", helper.text);
    let patch_ext = app
        .call(
            Call::patch("/api/agents/personal-helper")
                .token(&session)
                .json(&json!({ "principalKind": "external_principal" })),
        )
        .await;
    assert_eq!(patch_ext.status, 422, "{}", patch_ext.text);
    assert_eq!(
        patch_ext.json()["code"],
        "external_principal_personal_space_forbidden"
    );

    // GET /api/agents?space=<eng> isolates Engineering (no main, no northwind-liaison, no disabled unless requested).
    let eng_list = app
        .call(
            Call::get("/api/agents")
                .query(&format!("space={}", eng.id.get()))
                .token(&session),
        )
        .await;
    assert_eq!(eng_list.status, 200, "{}", eng_list.text);
    let eng_body = eng_list.json();
    let eng_ids: Vec<&str> = eng_body["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(eng_ids, ["eng-lead"]);
    assert_eq!(eng_body["agents"][0]["relation"], "home");

    let eng_with_disabled = app
        .call(
            Call::get("/api/agents")
                .query(&format!("space={}&includeDisabled=true", eng.id.get()))
                .token(&session),
        )
        .await;
    assert_eq!(eng_with_disabled.status, 200);
    let eng_disabled_body = eng_with_disabled.json();
    let all_eng_ids: Vec<&str> = eng_disabled_body["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(all_eng_ids, ["eng-disabled", "eng-lead"]);

    // Filter by principalKind.
    let ext_only = app
        .call(
            Call::get("/api/agents")
                .query("principalKind=external_principal")
                .token(&session),
        )
        .await;
    assert_eq!(ext_only.status, 200);
    let ext_body = ext_only.json();
    let ext_ids: Vec<&str> = ext_body["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(ext_ids, ["northwind-liaison"]);

    // Invite northwind-liaison to a bounded Thread in Personal Space -> only appears when includeGuests=true.
    let personal_ch = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "personal-ops".to_owned(),
                space: SpaceId::PERSONAL,
                visibility: opensecond_core::scope::Visibility::Private,
                agents: vec![],
                by: None,
            },
            now,
        )
        .await
        .unwrap();
    let thread = db
        .scopes()
        .create_thread(personal_ch.id, "Northwind Check-In", now)
        .await
        .unwrap();
    let invite = app
        .call(
            Call::post(&format!("/api/rooms/{}/guests", thread.id.get()))
                .token(&session)
                .json(&json!({ "agent": "northwind-liaison" })),
        )
        .await;
    assert_eq!(invite.status, 200, "{}", invite.text);

    let personal_no_guests = app
        .call(Call::get("/api/agents").query("space=1").token(&session))
        .await;
    assert_eq!(personal_no_guests.status, 200);
    assert!(
        !personal_no_guests.json()["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "northwind-liaison")
    );

    let personal_with_guests = app
        .call(
            Call::get("/api/agents")
                .query("space=1&includeGuests=true")
                .token(&session),
        )
        .await;
    assert_eq!(personal_with_guests.status, 200);
    let guest_entry = personal_with_guests.json()["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "northwind-liaison")
        .unwrap()
        .clone();
    assert_eq!(guest_entry["relation"], "guest");

    // 400 validation on bad query params.
    for bad in ["space=0", "principalKind=bogus"] {
        let resp = app
            .call(Call::get("/api/agents").query(bad).token(&session))
            .await;
        assert_eq!(resp.status, 400, "{bad}: {}", resp.text);
    }
}
