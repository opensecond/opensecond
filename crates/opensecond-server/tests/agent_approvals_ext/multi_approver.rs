#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests unwrap setup responses and run end-to-end approval scenarios"
)]

use opensecond_core::agents::AgentId;
use opensecond_core::approvals::{ActionKind, webhook};
use opensecond_server::services::approvals::StepAsk;
use serde_json::{Value, json};

use crate::approvals_common::{
    DM, Desk, FIRST_DM_TS, SIGNING, TEAM, USER, WEBHOOK_SECRET, WEBHOOK_URL, slack_click_on,
    slack_click_payload, slack_signature,
};
use crate::common::Call;

const PEER_USER: &str = "U0PEER";
const PEER_WEBHOOK_SECRET: &str = "example-peer-webhook-secret";
const PEER_WEBHOOK_URL: &str = "https://peer.example/hook";

async fn add_peer_approver(desk: &Desk) {
    std::fs::write(
        desk.app.dir().join("secrets").join("example-peer-webhook"),
        PEER_WEBHOOK_SECRET,
    )
    .unwrap();
    let created = desk
        .app
        .call(
            Call::post("/api/approvers")
                .token(&desk.session)
                .json(&json!({
                    "id": "example-peer",
                    "name": "Example peer",
                    "slackWorkspace": TEAM,
                    "slackUser": PEER_USER,
                    "webhookUrl": PEER_WEBHOOK_URL,
                    "webhookSecret": "example-peer-webhook",
                    "link": true,
                })),
        )
        .await;
    assert_eq!(created.status, 200, "{}", created.text);
}

async fn ask_deploy(desk: &Desk, summary: &str) -> Value {
    let agent = AgentId::parse("client-a").unwrap();
    let asked = desk
        .app
        .state
        .approvals()
        .request(
            &agent,
            &StepAsk {
                kind: ActionKind::Deploy,
                target: "example-repo".to_owned(),
                summary: summary.to_owned(),
                text: Some(format!("deploy {summary}")),
                files: Vec::new(),
                amount_cents: None,
                task: None,
                in_guest_room: false,
            },
        )
        .await
        .unwrap();
    assert!(
        matches!(
            asked,
            opensecond_server::services::approvals::Asked::Waiting(_)
        ),
        "expected Waiting, got {asked:?}"
    );
    let opensecond_server::services::approvals::Asked::Waiting(req) = asked else {
        return Value::Null;
    };
    let id = req.request.id;
    let fetched = desk
        .app
        .call(Call::get(&format!("/api/approvals/{id}")).token(&desk.session))
        .await;
    assert_eq!(fetched.status, 200, "{}", fetched.text);
    fetched.json()["approval"].clone()
}

fn signed_webhook(desk: &Desk, path: &str, secret: &str, body: &str) -> Call {
    let at = desk.app.clock_now().as_second();
    let signature = webhook::sign(secret.as_bytes(), at, "POST", path, body.as_bytes());
    Call::post(path)
        .header(webhook::TIMESTAMP_HEADER, &at.to_string())
        .header(webhook::SIGNATURE_HEADER, &signature)
        .raw(body)
}

#[tokio::test]
async fn multi_approver_policy_round_trips_blocks_fixed_core_and_guards_delete() {
    let desk = Desk::new().await;
    add_peer_approver(&desk).await;

    let updated = desk
        .put(
            "/api/agents/client-a/policies",
            &json!({
                "policies": [
                    { "kind": "post", "approver": "example-lead" },
                    { "kind": "deploy", "approvers": ["example-lead", "example-peer"] },
                ]
            }),
        )
        .await;
    let policies = updated["policies"].as_array().unwrap();
    let deploy = policies
        .iter()
        .find(|p| p["kind"] == "deploy")
        .unwrap()
        .clone();
    assert_eq!(deploy["approver"], "example-lead,example-peer");
    assert_eq!(deploy["approvers"], json!(["example-lead", "example-peer"]));

    // Reading via GET /api/agents/client-a matches, and re-PUTting it idempotently works.
    let agent_page = desk
        .app
        .call(Call::get("/api/agents/client-a").token(&desk.session))
        .await;
    assert_eq!(agent_page.status, 200);
    assert_eq!(
        agent_page.json()["policies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["kind"] == "deploy")
            .unwrap()["approvers"],
        json!(["example-lead", "example-peer"])
    );
    desk.set_policies(&agent_page.json()["policies"]).await;

    // Duplicate or conflicting approvers/approver are refused.
    for bad in [
        json!([{ "kind": "deploy", "approvers": ["example-lead", "example-lead"] }]),
        json!([{ "kind": "deploy", "approver": "owner", "approvers": ["example-lead", "example-peer"] }]),
        json!([{ "kind": "deploy", "approver": "" }]),
    ] {
        let refused = desk
            .app
            .call(
                Call::put("/api/agents/client-a/policies")
                    .token(&desk.session)
                    .json(&json!({ "policies": bad })),
            )
            .await;
        assert_eq!(refused.status, 400, "{}", refused.text);
    }

    // Fixed-core kinds reject multi-approver policies.
    for fixed in [
        "payment",
        "secret",
        "credential",
        "account_security",
        "as_owner",
        "install_agent",
    ] {
        let refused = desk
            .app
            .call(
                Call::put("/api/agents/client-a/policies")
                    .token(&desk.session)
                    .json(&json!({
                        "policies": [{
                            "kind": fixed,
                            "approvers": ["example-lead", "example-peer"]
                        }]
                    })),
            )
            .await;
        assert_eq!(refused.status, 400, "{fixed}: {}", refused.text);
    }

    // Neither named approver may be deleted while named in a multi-approver policy.
    for id in ["example-lead", "example-peer"] {
        let deleted = desk
            .app
            .call(Call::delete(&format!("/api/approvers/{id}")).token(&desk.session))
            .await;
        assert_eq!(deleted.status, 409, "{id}: {}", deleted.text);
    }

    desk.set_policies(&json!([])).await;
    let deleted = desk
        .app
        .call(Call::delete("/api/approvers/example-peer").token(&desk.session))
        .await;
    assert_eq!(deleted.status, 200, "{}", deleted.text);
}

#[tokio::test]
async fn multi_approver_delivers_to_all_first_decision_wins_and_updates_all_slack_cards() {
    let desk = Desk::new().await;
    add_peer_approver(&desk).await;
    desk.set_policies(&json!([
        { "kind": "deploy", "approvers": ["example-lead", "example-peer"] },
    ]))
    .await;

    let approval = ask_deploy(&desk, "release v1.2").await;
    assert_eq!(approval["approver"], "example-lead,example-peer");
    assert_eq!(
        approval["approvers"],
        json!(["example-lead", "example-peer"])
    );
    assert_eq!(
        approval["approverNames"],
        json!(["Example lead", "Example peer"])
    );
    assert_eq!(approval["approverName"], "Example lead, Example peer");
    assert_eq!(approval["waitsOnOwner"], false);

    // Delivered to BOTH approvers over Slack DM and webhooks.
    assert_eq!(desk.slack.posts.lock().unwrap().len(), 2);
    assert_eq!(desk.webhook.calls.lock().unwrap().len(), 2);

    let id = approval["id"].as_i64().unwrap();
    let hash = approval["payloadHash"].as_str().unwrap();
    let value = format!("{id}.{hash}");
    let peer_ts = "1800000000.000002";

    // Owner cannot approve a request waiting on external approvers directly.
    let owner_try = desk
        .app
        .call(
            Call::post(&format!("/api/approvals/{id}/decision"))
                .token(&desk.session)
                .json(&json!({ "decision": "approve", "payloadHash": hash })),
        )
        .await;
    assert_eq!(owner_try.status, 403, "{}", owner_try.text);

    // Lead clicking on Peer's Slack message container is refused (403).
    let at = desk.app.clock_now().as_second();
    let cross_body = slack_click_on(peer_ts, TEAM, USER, "approve", &value);
    let cross = desk
        .app
        .call(
            Call::post("/api/approvals/slack")
                .header("x-slack-request-timestamp", &at.to_string())
                .header(
                    "x-slack-signature",
                    &slack_signature(SIGNING, at, &cross_body),
                )
                .raw(&cross_body),
        )
        .await;
    assert_eq!(cross.status, 403, "{}", cross.text);

    // Peer decides first -> 200 Approved.
    let peer_body = slack_click_on(peer_ts, TEAM, PEER_USER, "approve", &value);
    let peer_click = desk
        .app
        .call(
            Call::post("/api/approvals/slack")
                .header("x-slack-request-timestamp", &at.to_string())
                .header(
                    "x-slack-signature",
                    &slack_signature(SIGNING, at, &peer_body),
                )
                .raw(&peer_body),
        )
        .await;
    assert_eq!(peer_click.status, 200, "{}", peer_click.text);
    let updated_one = desk
        .app
        .call(Call::get(&format!("/api/approvals/{id}")).token(&desk.session))
        .await;
    assert_eq!(updated_one.status, 200);
    assert_eq!(updated_one.json()["approval"]["state"], "approved");

    // Lead clicking later receives 409 (first decision won atomically).
    let lead_body = slack_click_on(FIRST_DM_TS, TEAM, USER, "reject", &value);
    let lead_click = desk
        .app
        .call(
            Call::post("/api/approvals/slack")
                .header("x-slack-request-timestamp", &at.to_string())
                .header(
                    "x-slack-signature",
                    &slack_signature(SIGNING, at, &lead_body),
                )
                .raw(&lead_body),
        )
        .await;
    assert_eq!(lead_click.status, 409, "{}", lead_click.text);

    // Both Slack DM cards received updated status text.
    desk.app.state.approvals().settled().await;
    let updates = desk.slack.updates.lock().unwrap().clone();
    let updated_ts: Vec<String> = updates.iter().map(|(post, _)| post.ts.clone()).collect();
    assert!(updated_ts.contains(&FIRST_DM_TS.to_owned()), "{updates:?}");
    assert!(updated_ts.contains(&peer_ts.to_owned()), "{updates:?}");
    assert!(
        updates.iter().all(|(_, text)| text.contains("Approved")),
        "{updates:?}"
    );

    // Withdrawal on another pending multi-approver request also updates BOTH Slack cards.
    desk.slack.posts.lock().unwrap().clear();
    desk.slack.updates.lock().unwrap().clear();
    let second = ask_deploy(&desk, "release v1.3").await;
    let id2 = second["id"].as_i64().unwrap();
    let withdrawn = desk
        .app
        .call(
            Call::post(&format!("/api/approvals/{id2}/withdraw"))
                .token(&desk.session)
                .json(&json!({ "reason": "rolled back" })),
        )
        .await;
    assert_eq!(withdrawn.status, 200, "{}", withdrawn.text);
    desk.app.state.approvals().settled().await;
    let w_updates = desk.slack.updates.lock().unwrap().clone();
    assert_eq!(w_updates.len(), 2, "{w_updates:?}");
    assert!(
        w_updates.iter().all(|(_, text)| text.contains("Withdrawn")),
        "{w_updates:?}"
    );

    // Check channel containers were DMs.
    assert!(w_updates.iter().all(|(p, _)| p.channel == DM));
    // Also exercise Socket Mode bridged action on a third request.
    let inbound = "example-inbound-token";
    std::fs::write(
        desk.app
            .dir()
            .join("secrets")
            .join("agent-client-a-inbound"),
        inbound,
    )
    .unwrap();
    desk.slack.posts.lock().unwrap().clear();
    let third = ask_deploy(&desk, "release v1.4").await;
    let id3 = third["id"].as_i64().unwrap();
    let hash3 = third["payloadHash"].as_str().unwrap();
    let bridged = desk
        .app
        .call(
            Call::post("/api/agents/client-a/slack-actions")
                .header("authorization", &format!("Bearer {inbound}"))
                .json(&slack_click_payload(
                    "1800000000.000002",
                    TEAM,
                    PEER_USER,
                    "reject",
                    &format!("{id3}.{hash3}"),
                )),
        )
        .await;
    assert_eq!(bridged.status, 200, "{}", bridged.text);
    let updated_three = desk
        .app
        .call(Call::get(&format!("/api/approvals/{id3}")).token(&desk.session))
        .await;
    assert_eq!(updated_three.status, 200);
    assert_eq!(updated_three.json()["approval"]["state"], "rejected");
    let _ = (WEBHOOK_URL, WEBHOOK_SECRET);
}

#[tokio::test]
async fn multi_approver_signed_links_and_webhooks_invalidate_atomically() {
    let desk = Desk::new().await;
    add_peer_approver(&desk).await;
    desk.set_policies(&json!([
        { "kind": "deploy", "approvers": ["example-lead", "example-peer"] },
    ]))
    .await;

    let first = ask_deploy(&desk, "link release").await;
    let first_hash = first["payloadHash"].as_str().unwrap();
    let calls = desk.webhook.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    let link_for = |call: &opensecond_server::services::approvals::channels::SignedCall| -> String {
        let body: Value = serde_json::from_slice(&call.body).unwrap();
        let full = body["link"].as_str().unwrap();
        full.trim_start_matches("https://opensecond.example")
            .to_owned()
    };
    let path_lead = link_for(&calls[0]);
    let path_peer = link_for(&calls[1]);
    assert_ne!(path_lead, path_peer);

    // Both links open while request is pending.
    assert_eq!(desk.app.call(Call::get(&path_lead)).await.status, 200);
    assert_eq!(desk.app.call(Call::get(&path_peer)).await.status, 200);

    // Deciding through Lead's link works and invalidates Peer's link atomically.
    let form = form_urlencoded::Serializer::new(String::new())
        .append_pair("decision", "approve")
        .append_pair("payload_hash", first_hash)
        .finish();
    let decided = desk.app.call(Call::post(&path_lead).raw(&form)).await;
    assert_eq!(decided.status, 200, "{}", decided.text);
    assert_eq!(desk.app.call(Call::get(&path_peer)).await.status, 410);
    assert_eq!(
        desk.app
            .call(Call::post(&path_peer).raw(&form))
            .await
            .status,
        410
    );

    // Second request: either approver's webhook HMAC succeeds once; wrong secret fails 401.
    let second = ask_deploy(&desk, "webhook release").await;
    let id2 = second["id"].as_i64().unwrap();
    let hash2 = second["payloadHash"].as_str().unwrap();
    let path2 = format!("/api/approvals/{id2}/webhook");
    let body2 = json!({
        "decision": "approve",
        "payloadHash": hash2,
        "by": "peer@example"
    })
    .to_string();

    let bad = desk
        .app
        .call(signed_webhook(&desk, &path2, "wrong-secret", &body2))
        .await;
    assert_eq!(bad.status, 401, "{}", bad.text);

    let ok_peer = desk
        .app
        .call(signed_webhook(&desk, &path2, PEER_WEBHOOK_SECRET, &body2))
        .await;
    assert_eq!(ok_peer.status, 200, "{}", ok_peer.text);
    assert_eq!(ok_peer.json()["approval"]["state"], "approved");

    let late_lead = desk
        .app
        .call(signed_webhook(&desk, &path2, WEBHOOK_SECRET, &body2))
        .await;
    assert_eq!(late_lead.status, 409, "{}", late_lead.text);
}
