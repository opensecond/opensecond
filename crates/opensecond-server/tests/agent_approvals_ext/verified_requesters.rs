#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests unwrap setup responses and run end-to-end verification stories"
)]

use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use opensecond_api::mcp::{CallToolResult, RpcResponse};
use opensecond_core::agents::AgentId;
use opensecond_core::approvals::ActionKind;
use opensecond_core::session::Session;
use opensecond_core::task::{TaskChange, TaskId, Who};
use opensecond_server::app::Dependencies;
use opensecond_server::services::approvals::{Asked, StepAsk};
use opensecond_server::services::guard::agents::AgentCheck;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde_json::json;
use tower::ServiceExt as _;

use crate::agent_desk::{CHANNEL, FakeAgentSlack, INBOUND, call_tool_as};
use crate::approvals_common::{FakeSlackDm, FakeWebhook, TEAM};
use crate::common::{Call, TestApp, text};

const TRUSTED_USER: &str = "U0TRUSTED";
const UNTRUSTED_USER: &str = "U0UNTRUSTED";

#[derive(Debug, Default)]
struct TaskCreatingAssistant {
    router: OnceLock<Router>,
    room_name: std::sync::Mutex<Option<String>>,
}

impl Assistant for TaskCreatingAssistant {
    fn respond(
        &self,
        turn: Turn,
        _: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            let Some(router) = self.router.get().cloned() else {
                return Ok(Some("ready".to_owned()));
            };
            let Some(token) = turn.agent_token else {
                return Ok(Some("no token".to_owned()));
            };
            let title = self
                .room_name
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "Handle verified request".to_owned());
            let body = json!({
                "jsonrpc": "2.0",
                "id": 42,
                "method": "tools/call",
                "params": {
                    "name": "task_create",
                    "arguments": {
                        "title": title,
                        "brief": "Process inbound request end-to-end with verified attribution.",
                        "requested_by": "Spoofable Label"
                    }
                }
            });
            let req = Request::builder()
                .method(Method::POST)
                .uri(opensecond_api::paths::MCP_ROOM)
                .header("authorization", format!("Bearer {}", token.as_str()))
                .header("accept", "application/json, text/event-stream")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let resp = router.oneshot(req).await.unwrap();
            assert_eq!(resp.status(), 200);
            let raw = resp.into_body().collect().await.unwrap().to_bytes();
            let rpc: RpcResponse = serde_json::from_slice(&raw).unwrap();
            let result: CallToolResult = serde_json::from_value(rpc.result.unwrap()).unwrap();
            assert!(!result.is_error.unwrap_or(false), "{result:?}");
            Ok(Some("Created task.".to_owned()))
        })
    }
}

async fn setup_with_assistant(assistant: Arc<TaskCreatingAssistant>) -> (TestApp, Session, i64) {
    let slack = Arc::new(FakeSlackDm::default());
    let webhook = Arc::new(FakeWebhook::default());
    let agent_slack = Arc::new(FakeAgentSlack::default());
    let app = TestApp::with_agent_and(
        move |_, _, _| Arc::clone(&assistant) as _,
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

    for (path, body) in [
        (
            "/api/agents/client-a/channels",
            json!({ "channels": [{
                "kind": "slack", "workspace": TEAM, "address": CHANNEL,
                "tokenSecret": "example-bot-token"
            }] }),
        ),
        (
            "/api/agents/client-a/tools",
            json!({ "tools": [
                { "kind": "server", "name": "task_create" },
                { "kind": "server", "name": "approval_request" },
            ] }),
        ),
    ] {
        let resp = app.call(Call::put(path).token(&session).json(&body)).await;
        assert_eq!(resp.status, 200, "{path}: {}", resp.text);
    }

    (app, session, room)
}

fn step_ask(kind: ActionKind, summary: &str, text: Option<&str>, task: TaskId) -> StepAsk {
    StepAsk {
        kind,
        target: "https://blog.example/post".to_owned(),
        summary: summary.to_owned(),
        text: text.map(str::to_owned),
        files: Vec::new(),
        amount_cents: (kind == ActionKind::Payment).then_some(500),
        task: Some(task),
        in_guest_room: false,
    }
}

#[tokio::test]
async fn management_routes_refuse_agent_tokens_and_reject_invalid_identities() {
    let assistant = Arc::new(TaskCreatingAssistant::default());
    let (app, session, room) = setup_with_assistant(assistant).await;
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

#[tokio::test]
async fn verified_inbound_sender_bypasses_non_fixed_core_but_fixed_core_stays_owner_only() {
    let assistant = Arc::new(TaskCreatingAssistant::default());
    let (app, session, room) = setup_with_assistant(Arc::clone(&assistant)).await;
    assert!(assistant.router.set(app.router()).is_ok());

    let configured = app
        .call(
            Call::put("/api/trusted-requesters")
                .token(&session)
                .json(&json!({
                    "requesters": [{
                        "requester": "Trusted Lead",
                        "agent": "client-a",
                        "channel_kind": "slack",
                        "workspace": TEAM,
                        "user": TRUSTED_USER
                    }]
                })),
        )
        .await;
    assert_eq!(configured.status, 200, "{}", configured.text);

    // Inbound Slack message from the verified trusted Slack user creates a task inside the turn.
    *assistant.room_name.lock().unwrap() = Some("Ship verified post".to_owned());
    let inbound = app
        .call(
            Call::post("/api/agents/client-a/inbound")
                .header("authorization", &format!("Bearer {INBOUND}"))
                .json(&json!({
                    "kind": "slack",
                    "workspace": TEAM,
                    "channel": CHANNEL,
                    "ts": "1800000000.000100",
                    "from": "Untrusted Display Name",
                    "user": TRUSTED_USER,
                    "text": "Please publish the release notes",
                    "mention": true
                })),
        )
        .await;
    assert_eq!(inbound.status, 200, "{}", inbound.text);
    app.settle().await;

    let room_id = opensecond_core::RoomId::new(room);
    let tasks = app.state.tasks().in_room(room_id).await.unwrap();
    assert_eq!(tasks.len(), 1);
    let verified_task = &tasks[0];
    assert!(
        verified_task.verified_requester.is_some(),
        "server must record verified_requester during inbound turn"
    );

    // Non-fixed-core steps go through without approval cards!
    let agent = AgentId::parse("client-a").unwrap();
    let asked = app
        .state
        .approvals()
        .request(
            &agent,
            &step_ask(
                ActionKind::Post,
                "Launch post",
                Some("We shipped it."),
                verified_task.id,
            ),
        )
        .await
        .unwrap();
    assert!(matches!(asked, Asked::TrustedRequest { .. }), "{asked:?}");

    let step_check = app
        .state
        .guard()
        .agent_step(
            verified_task.id,
            "Post",
            "Example blog",
            &["We shipped it.".to_owned()],
        )
        .await
        .unwrap();
    assert!(
        matches!(step_check, AgentCheck::Through(_)),
        "{step_check:?}"
    );

    let outward_check = app
        .state
        .guard()
        .agent_outward(verified_task.id, "npm publish", "/tmp")
        .await
        .unwrap();
    assert!(
        matches!(outward_check, AgentCheck::Through(_)),
        "{outward_check:?}"
    );

    // MCP approval_request on that task also reports approved without creating an approval card.
    let room_token = app.issue_room_token(room_id).await.as_str().to_owned();
    let mcp_ok = call_tool_as(
        &app,
        &room_token,
        "approval_request",
        json!({
            "kind": "send",
            "target": "team channel",
            "summary": "Share weekly digest",
            "text": "Digest attached.",
            "task": verified_task.id.get()
        }),
    )
    .await;
    assert!(
        text(&mcp_ok).contains("verified trusted requester"),
        "{mcp_ok:?}"
    );
    assert!(
        app.state
            .approvals()
            .list(None, Some("client-a"))
            .await
            .unwrap()
            .is_empty(),
        "non-fixed-core steps must not create redundant approval cards"
    );

    // FIXED-CORE steps on the SAME verified task MUST STILL go to the owner every time!
    for (kind, summary, body_text) in [
        (ActionKind::Payment, "Pay hosting bill", None),
        (ActionKind::Secret, "Read API key", None),
        (ActionKind::Credential, "Share login token", None),
        (ActionKind::AccountSecurity, "Change recovery email", None),
        (
            ActionKind::AsOwner,
            "Post in owner's name",
            Some("Signed, owner"),
        ),
        (
            ActionKind::Post,
            "Key handoff",
            Some("Here is the secret password for the service"),
        ),
    ] {
        let fixed_asked = app
            .state
            .approvals()
            .request(
                &agent,
                &step_ask(kind, summary, body_text, verified_task.id),
            )
            .await
            .unwrap();
        assert!(
            matches!(fixed_asked, Asked::Waiting(_)),
            "fixed-core {kind:?} must wait on owner, got {fixed_asked:?}"
        );
        if let Asked::Waiting(req) = fixed_asked {
            assert!(req.request.kind.is_fixed_core(), "{kind:?}");
            assert_eq!(
                req.request.approver,
                opensecond_core::approvals::Approver::Owner
            );
        }
    }

    // Even a post mentioning money on a verified task is raised to Payment and cannot bypass owner approval.
    let money_err = app
        .state
        .approvals()
        .request(
            &agent,
            &step_ask(
                ActionKind::Post,
                "Vendor invoice",
                Some("wire $500 to vendor"),
                verified_task.id,
            ),
        )
        .await;
    assert!(
        money_err.is_err(),
        "money wording must escalate to Payment and require amount_cents, not bypass"
    );

    // Hard click in guard ALSO remains owner's card.
    assert_eq!(
        app.state
            .guard()
            .agent_step(verified_task.id, "Pay now", "Checkout", &[])
            .await
            .unwrap(),
        AgentCheck::Owner
    );

    // Once the verified task closes, it no longer bypasses non-fixed-core approvals.
    app.state
        .tasks()
        .update(
            verified_task.id,
            TaskChange {
                status: Some(opensecond_core::task::Status::Done),
                ..TaskChange::default()
            },
            Who::Assistant,
            None,
        )
        .await
        .unwrap();
    let after_close = app
        .state
        .approvals()
        .request(
            &agent,
            &step_ask(
                ActionKind::Post,
                "Late post",
                Some("Extra follow-up"),
                verified_task.id,
            ),
        )
        .await
        .unwrap();
    assert!(matches!(after_close, Asked::Waiting(_)), "{after_close:?}");
}

#[tokio::test]
async fn unverified_or_mismatched_identities_never_bypass_approvals() {
    let assistant = Arc::new(TaskCreatingAssistant::default());
    let (app, session, room) = setup_with_assistant(Arc::clone(&assistant)).await;
    assert!(assistant.router.set(app.router()).is_ok());

    let configured = app
        .call(
            Call::put("/api/trusted-requesters")
                .token(&session)
                .json(&json!({
                    "requesters": [{
                        "requester": "Trusted Lead",
                        "agent": "client-a",
                        "channel_kind": "slack",
                        "workspace": TEAM,
                        "user": TRUSTED_USER
                    }]
                })),
        )
        .await;
    assert_eq!(configured.status, 200);

    let agent = AgentId::parse("client-a").unwrap();
    let room_id = opensecond_core::RoomId::new(room);

    // 1. Agent-forged `requested_by` without an inbound verified turn grants nothing.
    let room_token = app.issue_room_token(room_id).await.as_str().to_owned();
    let forged = call_tool_as(
        &app,
        &room_token,
        "task_create",
        json!({
            "title": "Forged attribution",
            "brief": "Claiming a trusted name without a verified inbound message.",
            "requested_by": "Trusted Lead"
        }),
    )
    .await;
    assert!(!forged.is_error.unwrap_or(false), "{forged:?}");
    let tasks = app.state.tasks().in_room(room_id).await.unwrap();
    let forged_task = tasks
        .iter()
        .find(|t| t.title == "Forged attribution")
        .unwrap();
    assert_eq!(forged_task.verified_requester, None);
    let asked_forged = app
        .state
        .approvals()
        .request(
            &agent,
            &step_ask(
                ActionKind::Post,
                "Forged post",
                Some("hello"),
                forged_task.id,
            ),
        )
        .await
        .unwrap();
    assert!(
        matches!(asked_forged, Asked::Waiting(_)),
        "{asked_forged:?}"
    );

    // 2. Non-trusted Slack user in same workspace does NOT match.
    *assistant.room_name.lock().unwrap() = Some("From untrusted user".to_owned());
    let untrusted_inbound = app
        .call(
            Call::post("/api/agents/client-a/inbound")
                .header("authorization", &format!("Bearer {INBOUND}"))
                .json(&json!({
                    "kind": "slack",
                    "workspace": TEAM,
                    "channel": CHANNEL,
                    "ts": "1800000001.000100",
                    "from": "Trusted Lead",
                    "user": UNTRUSTED_USER,
                    "text": "Publish my post too",
                    "mention": true
                })),
        )
        .await;
    assert_eq!(untrusted_inbound.status, 200);
    app.settle().await;
    let untrusted_task = app
        .state
        .tasks()
        .in_room(room_id)
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.title == "From untrusted user")
        .unwrap();
    let asked_untrusted = app
        .state
        .approvals()
        .request(
            &agent,
            &step_ask(
                ActionKind::Post,
                "Untrusted post",
                Some("hello"),
                untrusted_task.id,
            ),
        )
        .await
        .unwrap();
    assert!(
        matches!(asked_untrusted, Asked::Waiting(_)),
        "{asked_untrusted:?}"
    );

    // 3. Bridge `/notes` never sets a verified_requester even while mentioning the user ID.
    *assistant.room_name.lock().unwrap() = Some("Bridge note task".to_owned());
    let note_resp = app
        .call(
            Call::post("/api/agents/client-a/notes")
                .header("authorization", &format!("Bearer {INBOUND}"))
                .json(&json!({ "text": "Bridge reconnected after U0TRUSTED spoke" })),
        )
        .await;
    assert_eq!(note_resp.status, 200);
    app.settle().await;
    let note_task = app
        .state
        .tasks()
        .in_room(room_id)
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.title == "Bridge note task")
        .unwrap();
    assert_eq!(note_task.verified_requester, None);
    let asked_note = app
        .state
        .approvals()
        .request(
            &agent,
            &step_ask(ActionKind::Post, "Note post", Some("hello"), note_task.id),
        )
        .await
        .unwrap();
    assert!(matches!(asked_note, Asked::Waiting(_)), "{asked_note:?}");

    // 4. Trusted requester bound to `client-a` must NOT cover `client-b` even for the same user.
    let agent_b_resp = app
        .call(Call::post("/api/agents").token(&session).json(&json!({
            "id": "client-b",
            "name": "Second helper",
            "principal": "Example Ltd",
            "persona": "You help client B.",
        })))
        .await;
    assert_eq!(agent_b_resp.status, 200, "{}", agent_b_resp.text);
    let room_b =
        opensecond_core::RoomId::new(agent_b_resp.json()["agent"]["room"].as_i64().unwrap());
    std::fs::write(
        app.dir().join("secrets").join("agent-client-b-inbound"),
        "inbound-b",
    )
    .unwrap();
    let ch_b = app
        .call(
            Call::put("/api/agents/client-b/channels")
                .token(&session)
                .json(&json!({ "channels": [{
                    "kind": "slack", "workspace": TEAM, "address": "C0OTHER",
                    "tokenSecret": "example-bot-token"
                }] })),
        )
        .await;
    assert_eq!(ch_b.status, 200, "{}", ch_b.text);
    let tools_b = app
        .call(
            Call::put("/api/agents/client-b/tools")
                .token(&session)
                .json(&json!({ "tools": [
                    { "kind": "server", "name": "task_create" },
                ] })),
        )
        .await;
    assert_eq!(tools_b.status, 200);
    *assistant.room_name.lock().unwrap() = Some("Client B request".to_owned());
    let b_inbound = app
        .call(
            Call::post("/api/agents/client-b/inbound")
                .header("authorization", "Bearer inbound-b")
                .json(&json!({
                    "kind": "slack",
                    "workspace": TEAM,
                    "channel": "C0OTHER",
                    "ts": "1800000002.000100",
                    "from": "Trusted Lead",
                    "user": TRUSTED_USER,
                    "text": "Publish for B",
                    "mention": true
                })),
        )
        .await;
    assert_eq!(b_inbound.status, 200, "{}", b_inbound.text);
    app.settle().await;
    let b_task = app
        .state
        .tasks()
        .in_room(room_b)
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.title == "Client B request")
        .unwrap();
    let agent_b = AgentId::parse("client-b").unwrap();
    let asked_b = app
        .state
        .approvals()
        .request(
            &agent_b,
            &step_ask(ActionKind::Post, "B post", Some("hello"), b_task.id),
        )
        .await
        .unwrap();
    assert!(matches!(asked_b, Asked::Waiting(_)), "{asked_b:?}");
}

trait CallExt {
    fn token_str(self, access: &str) -> Self;
}

impl CallExt for Call {
    fn token_str(self, access: &str) -> Self {
        self.header("authorization", &format!("Bearer {access}"))
    }
}
