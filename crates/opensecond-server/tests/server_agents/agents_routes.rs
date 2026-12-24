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
                in_guest_room: false,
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
                in_guest_room: false,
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

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end verification of supervision hierarchy, cycle rejection, rolled-up budgets, and actions"
)]
pub(crate) async fn supervision_hierarchy_budgets_and_actions_work_end_to_end() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;

    // 401 without a session on both routes.
    assert_eq!(
        app.call(
            Call::patch("/api/agents/main/supervision").json(&json!({ "budgetLimitCents": 1000 }))
        )
        .await
        .status,
        401
    );
    assert_eq!(
        app.call(
            Call::post("/api/agents/main/supervision/action").json(&json!({ "action": "resolve" }))
        )
        .await
        .status,
        401
    );

    // 404 on unknown agent.
    assert_eq!(
        app.call(
            Call::patch("/api/agents/nobody/supervision")
                .token(&session)
                .json(&json!({ "budgetLimitCents": 1000 }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post("/api/agents/nobody/supervision/action")
                .token(&session)
                .json(&json!({ "action": "pause" }))
        )
        .await
        .status,
        404
    );

    // Create a 3-agent branch: eng-lead -> qa-bot -> lint-bot.
    for body in [
        json!({
            "id": "eng-lead",
            "name": "Eng Lead",
            "principal": "owner",
            "budgetLimitCents": 1000
        }),
        json!({
            "id": "qa-bot",
            "name": "QA Bot",
            "principal": "owner",
            "reportsTo": "eng-lead",
            "budgetLimitCents": 500
        }),
        json!({
            "id": "lint-bot",
            "name": "Lint Bot",
            "principal": "owner",
            "reportsTo": "qa-bot",
            "budgetLimitCents": 200
        }),
    ] {
        let resp = app
            .call(Call::post("/api/agents").token(&session).json(&body))
            .await;
        assert_eq!(resp.status, 200, "{}", resp.text);
    }

    // Direct and transitive cycles, self-report, and unknown supervisor are 400.
    let cycle_direct = app
        .call(
            Call::patch("/api/agents/eng-lead/supervision")
                .token(&session)
                .json(&json!({ "reportsTo": "qa-bot" })),
        )
        .await;
    assert_eq!(cycle_direct.status, 400, "{}", cycle_direct.text);
    assert_eq!(cycle_direct.json()["code"], "supervision_cycle");

    let cycle_deep = app
        .call(
            Call::patch("/api/agents/eng-lead/supervision")
                .token(&session)
                .json(&json!({ "reportsTo": "lint-bot" })),
        )
        .await;
    assert_eq!(cycle_deep.status, 400, "{}", cycle_deep.text);
    assert_eq!(cycle_deep.json()["code"], "supervision_cycle");

    let self_report = app
        .call(
            Call::patch("/api/agents/qa-bot/supervision")
                .token(&session)
                .json(&json!({ "reportsTo": "qa-bot" })),
        )
        .await;
    assert_eq!(self_report.status, 400, "{}", self_report.text);

    let unknown_sup = app
        .call(
            Call::patch("/api/agents/qa-bot/supervision")
                .token(&session)
                .json(&json!({ "reportsTo": "ghost" })),
        )
        .await;
    assert_eq!(unknown_sup.status, 400, "{}", unknown_sup.text);
    assert_eq!(unknown_sup.json()["code"], "supervision_unknown_supervisor");

    // Pausing `main` is refused (400).
    let pause_main = app
        .call(
            Call::post("/api/agents/main/supervision/action")
                .token(&session)
                .json(&json!({ "action": "pause" })),
        )
        .await;
    assert_eq!(pause_main.status, 400, "{}", pause_main.text);

    // Deleting a manager that still has direct reports is refused (409).
    let delete_mgr = app
        .call(Call::delete("/api/agents/eng-lead").token(&session))
        .await;
    assert_eq!(delete_mgr.status, 409, "{}", delete_mgr.text);

    // Update spend so eng-lead hits 80% soft_warn via rolled-up child spend.
    assert_eq!(
        app.call(
            Call::patch("/api/agents/eng-lead/supervision")
                .token(&session)
                .json(&json!({ "budgetSpentCents": 200 }))
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::patch("/api/agents/qa-bot/supervision")
                .token(&session)
                .json(&json!({ "budgetSpentCents": 400 }))
        )
        .await
        .status,
        200
    );
    let lint_spend = app
        .call(
            Call::patch("/api/agents/lint-bot/supervision")
                .token(&session)
                .json(&json!({ "budgetSpentCents": 200 })),
        )
        .await;
    assert_eq!(lint_spend.status, 200, "{}", lint_spend.text);
    assert_eq!(lint_spend.json()["agent"]["budget"]["brake"], "hard_brake");

    // Verify rolled-up state in GET /api/state.
    let state = app.call(Call::get("/api/state").token(&session)).await;
    assert_eq!(state.status, 200, "{}", state.text);
    let rows = state.json()["agents"].as_array().unwrap().clone();
    let find = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap().clone();
    assert_eq!(find("eng-lead")["surface"], "home_direct");
    assert_eq!(find("eng-lead")["budget"]["subtreeSpentCents"], 800);
    assert_eq!(find("eng-lead")["budget"]["brake"], "soft_warn");
    assert_eq!(find("eng-lead")["workSummary"]["directReports"], 1);
    assert_eq!(find("eng-lead")["workSummary"]["descendants"], 2);
    // qa-bot subtree = 400 + 200 = 600 / 500 => hard_brake bubbles it to needs_you.
    assert_eq!(find("qa-bot")["budget"]["brake"], "hard_brake");
    assert_eq!(find("qa-bot")["surface"], "needs_you");

    // Lower qa-bot spend so escalation tests calm 1-hop vs blocked manager.
    assert_eq!(
        app.call(
            Call::patch("/api/agents/qa-bot/supervision")
                .token(&session)
                .json(&json!({ "budgetSpentCents": 50 }))
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::patch("/api/agents/lint-bot/supervision")
                .token(&session)
                .json(&json!({ "budgetSpentCents": 0 }))
        )
        .await
        .status,
        200
    );

    // Calm 1-hop escalation goes to healthy manager without waking owner.
    let calm_esc = app
        .call(
            Call::post("/api/agents/qa-bot/supervision/action")
                .token(&session)
                .json(&json!({ "action": "escalate", "reason": "Waiting on fixture" })),
        )
        .await;
    assert_eq!(calm_esc.status, 200, "{}", calm_esc.text);
    assert_eq!(calm_esc.json()["wakesHuman"], false);
    assert_eq!(calm_esc.json()["escalationTarget"], "agent:eng-lead");

    // Pause manager -> escalating qa-bot bubbles to owner and surfaces needs_you.
    assert_eq!(
        app.call(
            Call::post("/api/agents/eng-lead/supervision/action")
                .token(&session)
                .json(&json!({ "action": "pause" }))
        )
        .await
        .status,
        200
    );
    let bubble_esc = app
        .call(
            Call::post("/api/agents/qa-bot/supervision/action")
                .token(&session)
                .json(&json!({ "action": "escalate", "reason": "Manager paused" })),
        )
        .await;
    assert_eq!(bubble_esc.status, 200, "{}", bubble_esc.text);
    assert_eq!(bubble_esc.json()["wakesHuman"], true);
    assert_eq!(bubble_esc.json()["escalationTarget"], "human:owner");
    assert_eq!(
        bubble_esc.json()["agent"]["agent"]["escalationNote"],
        "Manager paused"
    );

    // Takeover promotes qa-bot directly to owner and clears escalation note.
    let takeover = app
        .call(
            Call::post("/api/agents/qa-bot/supervision/action")
                .token(&session)
                .json(&json!({ "action": "takeover" })),
        )
        .await;
    assert_eq!(takeover.status, 200, "{}", takeover.text);
    assert!(takeover.json()["agent"]["agent"].get("reportsTo").is_none());
    assert!(
        takeover.json()["agent"]["agent"]
            .get("escalationNote")
            .is_none()
    );

    // Resume manager and resolve clears state cleanly.
    assert_eq!(
        app.call(
            Call::post("/api/agents/eng-lead/supervision/action")
                .token(&session)
                .json(&json!({ "action": "resume" }))
        )
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(
            Call::post("/api/agents/eng-lead/supervision/action")
                .token(&session)
                .json(&json!({ "action": "resolve" }))
        )
        .await
        .status,
        200
    );
}

#[tokio::test]
pub(crate) async fn agent_dm_statuses() {
    use opensecond_api::ids::ConfiguredAgentId;
    use opensecond_api::paths;

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let dm_path = paths::agent_dm(&ConfiguredAgentId::new("dm-bot"));
    let missing_path = paths::agent_dm(&ConfiguredAgentId::new("missing-bot"));

    // 401 without session.
    assert_eq!(app.call(Call::get(&dm_path)).await.status, 401);
    assert_eq!(
        app.call(Call::post(&dm_path).json(&json!({}))).await.status,
        401
    );
    // 404 for unknown agent.
    assert_eq!(
        app.call(Call::get(&missing_path).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::post(&missing_path).token(&session).json(&json!({})))
            .await
            .status,
        404
    );
    // Create headless agent -> GET 200, invalid POST 400, valid POST 200.
    assert_eq!(
        app.call(Call::post(paths::AGENTS).token(&session).json(&json!({
            "id": "dm-bot",
            "name": "DM Bot",
            "principal": "owner",
            "createDmRoom": false
        })))
        .await
        .status,
        200
    );
    assert_eq!(
        app.call(Call::get(&dm_path).token(&session)).await.status,
        200
    );
    assert_eq!(
        app.call(Call::post(&dm_path).token(&session).raw("{not-json"))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(Call::post(&dm_path).token(&session).json(&json!({})))
            .await
            .status,
        200
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "end-to-end test covers all statuses and live availability transitions for Agent Info"
)]
#[tokio::test]
pub(crate) async fn agent_info_read_update_and_add_to_group() {
    use opensecond_api::agents::{AgentAvailabilityStatus, AgentInfoResponse};
    use opensecond_api::error::ErrorBody;
    use opensecond_api::ids::ConfiguredAgentId;
    use opensecond_api::paths;
    use opensecond_api::room_notifications::{NotificationMode, RoomNotificationPage};
    use opensecond_api::scopes::ScopeView;
    use opensecond_core::RoomId;

    let app = TestApp::new().await;
    let info_url = paths::agent_info(&ConfiguredAgentId::new("info-bot"));
    let groups_url = paths::agent_groups(&ConfiguredAgentId::new("info-bot"));
    let bad_url = paths::agent_info(&ConfiguredAgentId::new("INVALID_ID"));
    let missing_url = paths::agent_info(&ConfiguredAgentId::new("missing-bot"));
    let missing_groups = paths::agent_groups(&ConfiguredAgentId::new("missing-bot"));

    // 401 without session.
    assert_eq!(app.call(Call::get(&info_url)).await.status, 401);
    assert_eq!(
        app.call(Call::patch(&info_url).json(&json!({ "role": "Lead" })))
            .await
            .status,
        401
    );
    assert_eq!(
        app.call(Call::post(&groups_url).json(&json!({ "room": 1 })))
            .await
            .status,
        401
    );

    let session = app.sign_in().await;

    // 400 on invalid agent id.
    assert_eq!(
        app.call(Call::get(&bad_url).token(&session)).await.status,
        400
    );
    // 404 on unknown agent.
    assert_eq!(
        app.call(Call::get(&missing_url).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(
            Call::patch(&missing_url)
                .token(&session)
                .json(&json!({ "role": "Lead" }))
        )
        .await
        .status,
        404
    );
    assert_eq!(
        app.call(
            Call::post(&missing_groups)
                .token(&session)
                .json(&json!({ "room": 1 }))
        )
        .await
        .status,
        404
    );

    // Create agent and group channel.
    let created: opensecond_api::agents::AgentPage = app
        .call(Call::post(paths::AGENTS).token(&session).json(&json!({
            "id": "info-bot",
            "name": "Info Bot",
            "principal": "owner",
            "role": "Architect",
            "persona": "Design reliable systems."
        })))
        .await
        .read_as();
    let dm_room = created.agent.dm_room_id.unwrap();
    let group: ScopeView = app
        .call(Call::post(paths::CHANNELS).token(&session).json(&json!({
            "name": "Architecture",
            "visibility": "private",
            "agents": [{ "agent": "main", "mode": "active" }]
        })))
        .await
        .read_as();

    // 400 empty PATCH, 400 disabling main, 400 Direct DM on POST /groups.
    assert_eq!(
        app.call(Call::patch(&info_url).token(&session).json(&json!({})))
            .await
            .status,
        400
    );
    assert_eq!(
        app.call(
            Call::patch(&paths::agent_info(&ConfiguredAgentId::new("main")))
                .token(&session)
                .json(&json!({ "active": false }))
        )
        .await
        .status,
        400
    );
    assert_eq!(
        app.call(
            Call::post(&groups_url)
                .token(&session)
                .json(&json!({ "room": dm_room.get() }))
        )
        .await
        .status,
        400
    );

    // Initial GET /api/agents/{id}/info -> active, group is in availableGroups.
    let info: AgentInfoResponse = app
        .call(Call::get(&info_url).token(&session))
        .await
        .read_as();
    assert_eq!(info.id.as_str(), "info-bot");
    assert_eq!(info.role.as_deref(), Some("Architect"));
    assert_eq!(
        info.instructions.as_deref(),
        Some("Design reliable systems.")
    );
    assert_eq!(info.availability_status, AgentAvailabilityStatus::Active);
    assert!(info.active);
    assert_eq!(info.groups_in_common, []);
    assert!(
        info.available_groups
            .iter()
            .any(|g| g.room.get() == group.room.get())
    );

    // Live turn transitions availabilityStatus -> busy.
    let live_agent =
        opensecond_server::services::live::LiveAgent::new("info-bot", Some("Info Bot".to_owned()));
    let turn = app.state.live().begin_lane_turn(
        RoomId::new(group.room.get()),
        &live_agent,
        opensecond_api::time::Timestamp::from("2026-12-24T00:00:00.000Z".to_owned()),
        Some("Reviewing".to_owned()),
    );
    let busy: AgentInfoResponse = app
        .call(Call::get(&info_url).token(&session))
        .await
        .read_as();
    assert_eq!(busy.availability_status, AgentAvailabilityStatus::Busy);
    app.state.live().end_lane_turn(
        RoomId::new(group.room.get()),
        "info-bot",
        turn,
        opensecond_api::live::TurnEndReason::Replied,
        None,
    );

    // 403 when modelCompute references an ungranted Space target.
    let denied = app
        .call(Call::patch(&info_url).token(&session).json(&json!({
            "modelCompute": {
                "primary": {
                    "device": "build",
                    "instanceId": "acp-ungranted",
                    "driver": "acp",
                    "continuationFamily": "acp:build",
                    "model": "acp-default"
                }
            }
        })))
        .await;
    assert_eq!(denied.status, 403, "{}", denied.text);
    assert_eq!(
        denied.read_as::<ErrorBody>().code.as_deref(),
        Some("space_compute_denied")
    );

    // PATCH updates role, instructions, notifications (syncs DM room prefs), monthly limit, active.
    let patched: AgentInfoResponse = app
        .call(Call::patch(&info_url).token(&session).json(&json!({
            "role": "Staff Architect",
            "instructions": "Keep systems minimal.",
            "notifications": "important",
            "monthlyLimitCents": 2500,
            "modelCompute": null,
            "active": false
        })))
        .await
        .read_as();
    assert_eq!(patched.role.as_deref(), Some("Staff Architect"));
    assert_eq!(
        patched.instructions.as_deref(),
        Some("Keep systems minimal.")
    );
    assert_eq!(patched.notifications, NotificationMode::Important);
    assert_eq!(patched.monthly_limit.limit_cents, Some(2_500));
    assert_eq!(
        patched.availability_status,
        AgentAvailabilityStatus::Offline
    );
    assert!(!patched.active);

    let dm_notif: RoomNotificationPage = app
        .call(Call::get(&format!("/api/rooms/{}/notifications", dm_room.get())).token(&session))
        .await
        .read_as();
    assert_eq!(dm_notif.effective_mode, NotificationMode::Important);

    // Re-enable and add to group via POST /api/agents/{id}/groups.
    let reenabled: AgentInfoResponse = app
        .call(
            Call::patch(&info_url)
                .token(&session)
                .json(&json!({ "active": true })),
        )
        .await
        .read_as();
    assert_eq!(
        reenabled.availability_status,
        AgentAvailabilityStatus::Active
    );

    let with_group: AgentInfoResponse = app
        .call(Call::post(&groups_url).token(&session).json(&json!({
            "room": group.room.get(),
            "mode": "active",
            "isLead": true,
            "sharePastMessages": true
        })))
        .await
        .read_as();
    assert!(
        with_group
            .groups_in_common
            .iter()
            .any(|g| g.room.get() == group.room.get()
                && g.mode == opensecond_api::scopes::AgentMode::Active
                && g.is_lead
                && g.share_past_messages)
    );
    assert!(
        !with_group
            .available_groups
            .iter()
            .any(|g| g.room.get() == group.room.get())
    );

    // Owner-only spend/compute authorization: NonOwner caller is strictly rejected (403) and
    // leaves monthlyLimitCents / modelCompute unchanged.
    let non_owner_limit = app
        .state
        .agent_info()
        .update_info(
            opensecond_core::group_info::AgentInfoActor::NonOwner,
            "architect",
            opensecond_api::agents::AgentInfoUpdateRequest {
                monthly_limit_cents: opensecond_api::patch::Patch::Set(9_999),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(
        non_owner_limit,
        opensecond_server::services::agent_info::AgentInfoError::Forbidden {
            code: "owner_authorization_required",
            ..
        }
    ));
    let non_owner_compute = app
        .state
        .agent_info()
        .update_info(
            opensecond_core::group_info::AgentInfoActor::NonOwner,
            "architect",
            opensecond_api::agents::AgentInfoUpdateRequest {
                model_compute: opensecond_api::patch::Patch::Clear,
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(
        non_owner_compute,
        opensecond_server::services::agent_info::AgentInfoError::Forbidden {
            code: "owner_authorization_required",
            ..
        }
    ));
    let unchanged: AgentInfoResponse = app
        .call(Call::get(&info_url).token(&session))
        .await
        .read_as();
    assert_eq!(unchanged.monthly_limit.limit_cents, Some(2_500));

    // Agent execution token cannot mutate spend/compute over HTTP either (401).
    let agent_tok = app
        .state
        .execution_tokens()
        .issue_in_memory(
            opensecond_server::mcp::execution_tokens::ExecutionTokenRegistry::chat_identity(
                opensecond_core::agents::AgentId::parse("architect").unwrap(),
                opensecond_core::SpaceId::new(2),
                RoomId::new(group.room.get()),
                None,
                1,
                opensecond_core::execution::ExecutionLaneKey::Channel {
                    scope_id: RoomId::new(group.room.get()),
                    agent_id: opensecond_core::agents::AgentId::parse("architect").unwrap(),
                },
            ),
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let agent_bearer = format!("Bearer {}", agent_tok.as_str());
    let agent_http = app
        .call(
            Call::patch(&info_url)
                .header("authorization", &agent_bearer)
                .json(&json!({ "monthlyLimitCents": 1 })),
        )
        .await;
    assert_eq!(agent_http.status, 401);
}
