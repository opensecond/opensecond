#![expect(
    clippy::unwrap_used,
    reason = "integration tests unwrap setup responses concisely"
)]

use std::sync::Arc;

use opensecond_core::session::Session;
use opensecond_server::app::Dependencies;
use serde_json::json;

use crate::agent_desk::{CHANNEL, FakeAgentSlack, INBOUND};
use crate::approvals_common::{FakeSlackDm, FakeWebhook, TEAM};
use crate::common::{Call, TestApp};

async fn setup_agent() -> (TestApp, Session, i64) {
    let slack = Arc::new(FakeSlackDm::default());
    let webhook = Arc::new(FakeWebhook::default());
    let agent_slack = Arc::new(FakeAgentSlack::default());
    let app = TestApp::with_dependencies(
        opensecond_server::config::AuthMode::Enforce,
        move |deps, _| Dependencies {
            approvals: opensecond_server::services::approvals::channels::ApprovalDeps {
                slack,
                webhook,
                public_url: Some("https://opensecond.example".to_owned()),
            },
            agent_slack,
            ..deps
        },
    )
    .await;

    let secrets = app.dir().join("secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    std::fs::write(secrets.join("example-bot-token"), "xoxb-example").unwrap();
    std::fs::write(secrets.join("agent-client-a-inbound"), INBOUND).unwrap();

    let session = app.sign_in().await;
    let made = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "client-a",
            "name": "Example helper",
            "principal": "Example Ltd",
            "persona": "You help the example team.",
            "spendCap": { "cents": 10_000, "currency": "EUR" },
        })))
        .await;
    assert_eq!(made.status, 200, "{}", made.text);
    let room = made.json()["agent"]["room"].as_i64().unwrap();

    let resp = app
        .call(
            Call::put("/api/agents/client-a/channels")
                .token(&session)
                .json(&json!({ "channels": [{
                    "kind": "slack", "workspace": TEAM, "address": CHANNEL,
                    "tokenSecret": "example-bot-token"
                }] })),
        )
        .await;
    assert_eq!(resp.status, 200, "{}", resp.text);

    (app, session, room)
}

#[tokio::test]
async fn management_routes_refuse_agent_tokens_and_reject_invalid_identities() {
    let (app, session, room) = setup_agent().await;
    let room_token = app
        .issue_room_token(opensecond_core::RoomId::new(room))
        .await
        .as_str()
        .to_owned();

    // Agent token is refused on every agent/approver/trusted-requester management route.
    for call in [
        Call::get("/api/trusted-requesters").token_str(&room_token),
        Call::put("/api/trusted-requesters")
            .token_str(&room_token)
            .json(&json!({ "requesters": [] })),
        Call::put("/api/agents/client-a/policies")
            .token_str(&room_token)
            .json(&json!({ "policies": [] })),
        Call::post("/api/approvers")
            .token_str(&room_token)
            .json(&json!({
                "id": "rogue",
                "name": "Rogue",
                "slackWorkspace": TEAM,
                "slackUser": "U0ROGUE"
            })),
        Call::post("/api/agents")
            .token_str(&room_token)
            .json(&json!({
                "id": "client-rogue",
                "name": "Rogue",
                "principal": "Rogue"
            })),
    ] {
        let resp = app.call(call).await;
        assert_eq!(resp.status, 401, "{}", resp.text);
    }

    // Invalid verified trusted requester specs are refused with 400.
    for bad in [
        json!({
            "requester": "Bad Slack",
            "agent": "client-a",
            "channel_kind": "slack",
            "user": "U0TRUSTED"
        }),
        json!({
            "requester": "Bad User",
            "agent": "client-a",
            "channel_kind": "slack",
            "workspace": TEAM,
            "user": "lowercase"
        }),
        json!({
            "requester": "Main Verified",
            "agent": "main",
            "channel_kind": "slack",
            "workspace": TEAM,
            "user": "U0TRUSTED"
        }),
        json!({
            "requester": "Missing User",
            "agent": "client-a",
            "channel_kind": "slack",
            "workspace": TEAM
        }),
    ] {
        let refused = app
            .call(
                Call::put("/api/trusted-requesters")
                    .token(&session)
                    .json(&json!({ "requesters": [bad] })),
            )
            .await;
        assert_eq!(refused.status, 400, "{}", refused.text);
    }
}

trait CallExt {
    fn token_str(self, access: &str) -> Self;
}

impl CallExt for Call {
    fn token_str(self, access: &str) -> Self {
        self.header("authorization", &format!("Bearer {access}"))
    }
}
