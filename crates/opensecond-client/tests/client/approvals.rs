//! Agents and approvals: what the client sends and how it reads the answers.

use opensecond_api::agents::{
    AgentChange, AgentSupervisionAction, AgentSupervisionActionRequest, AgentSupervisionChange,
    AgentVisibilityMode, Approver, ApproverChange, ChannelKind, NewAgent, PoliciesRequest, Policy,
    TrustedRequester, TrustedRequestersPage,
};
use opensecond_api::approvals::{
    ActionKind, ApprovalState, ApprovalsQuery, Decision, DecisionRequest, WithdrawRequest,
};
use opensecond_api::ids::{ApprovalId, ApproverId, ConfiguredAgentId};
use opensecond_api::patch::Patch;
use serde_json::json;

use crate::support::{Reply, TestServer, fresh};

fn approval(state: &str) -> serde_json::Value {
    json!({
        "id": 7, "agent": "client-a", "kind": "post", "target": "example blog",
        "summary": "The launch post", "text": "We shipped it.", "files": [],
        "payloadHash": "cd".repeat(32), "approver": "owner", "waitsOnOwner": true,
        "state": state, "createdAt": "2026-11-27T10:00:00.000Z"
    })
}

#[test]
fn reads_the_agents_and_the_approvals() {
    let server = TestServer::start(|request| match request.path.as_str() {
        "/api/agents" => Reply::Json(
            200,
            json!({ "agents": [{
                "id": "main", "name": "Main", "persona": null, "principal": "the owner",
                "room": 1, "project": null, "spendCapCents": null, "spendCurrency": null,
                "enabled": true, "pendingApprovals": 1
            }] }),
        ),
        _ => Reply::Json(200, json!({ "approvals": [approval("pending")] })),
    });
    let client = server.client(fresh("r1"));
    let agents = client.agents().unwrap().agents;
    assert!(agents[0].is_main());
    assert_eq!(agents[0].pending_approvals, 1);

    let query = ApprovalsQuery {
        state: Some(ApprovalState::Pending),
        agent: Some(ConfiguredAgentId::new("client-a")),
    };
    let approvals = client.approvals(&query).unwrap().approvals;
    assert_eq!(approvals[0].id, ApprovalId::new(7));
    assert!(approvals[0].waits_on_owner);
    let asked = &server.requests_to("/api/approvals")[0];
    assert_eq!(asked.query, "state=pending&agent=client-a");
}

#[test]
fn decides_and_withdraws_on_the_exact_payload() {
    let server = TestServer::start(|request| {
        let state = if request.path.ends_with("/decision") {
            "approved"
        } else {
            "withdrawn"
        };
        Reply::Json(200, json!({ "approval": approval(state) }))
    });
    let client = server.client(fresh("r1"));
    let decision = DecisionRequest {
        decision: Decision::Approve,
        payload_hash: "cd".repeat(32),
        reason: None,
    };
    let reply = client.decide(ApprovalId::new(7), &decision).unwrap();
    assert_eq!(reply.approval.state, ApprovalState::Approved);
    let sent = &server.requests_to("/api/approvals/7/decision")[0];
    assert_eq!(sent.method, "POST");
    assert_eq!(
        sent.json(),
        json!({ "decision": "approve", "payloadHash": "cd".repeat(32) })
    );

    let reply = client
        .withdraw(ApprovalId::new(7), &WithdrawRequest::default())
        .unwrap();
    assert_eq!(reply.approval.state, ApprovalState::Withdrawn);
    assert_eq!(
        server.requests_to("/api/approvals/7/withdraw")[0].json(),
        json!({})
    );
}

#[test]
fn reads_one_request_and_a_changed_one_is_a_conflict() {
    let server = TestServer::start(|request| {
        if request.path.ends_with("/decision") {
            Reply::Json(409, json!({ "error": "This request changed." }))
        } else {
            Reply::Json(200, json!({ "approval": approval("pending") }))
        }
    });
    let client = server.client(fresh("r1"));
    let reply = client.approval(ApprovalId::new(7)).unwrap();
    assert_eq!(reply.approval.text.as_deref(), Some("We shipped it."));
    assert_eq!(server.requests_to("/api/approvals/7")[0].method, "GET");

    let decision = DecisionRequest {
        decision: Decision::Reject,
        payload_hash: "ab".repeat(32),
        reason: None,
    };
    let error = client.decide(ApprovalId::new(7), &decision).unwrap_err();
    assert!(
        matches!(error, opensecond_client::Error::Status { status: 409, .. }),
        "{error:?}"
    );
}

fn agent_json(id: &str) -> serde_json::Value {
    json!({
        "id": id, "name": "Example helper", "persona": "You help customers.",
        "principal": "Example Ltd", "room": 9, "project": null,
        "spendCapCents": null, "spendCurrency": null,
        "enabled": true, "pendingApprovals": 0
    })
}

fn approver_json(id: &str, name: &str) -> serde_json::Value {
    json!({
        "id": id, "name": name, "slackWorkspace": "T0EXAMPLE", "slackUser": "U0APPROVER",
        "webhookUrl": null, "webhookSecret": null, "link": true
    })
}

#[test]
fn owner_manages_agents_and_multi_approver_policies() {
    let server = TestServer::start(|request| {
        match (request.method.as_str(), request.path.as_str()) {
            ("GET" | "PATCH", "/api/agents/client-a")
            | ("PUT", "/api/agents/client-a/policies") => Reply::Json(
                200,
                json!({
                    "agent": agent_json("client-a"),
                    "channels": [],
                    "tools": [],
                    "accounts": [],
                    "policies": [
                        { "kind": "post", "approver": "lead-a,lead-b", "approvers": ["lead-a", "lead-b"] }
                    ]
                }),
            ),
            ("POST", "/api/agents") => Reply::Json(
                200,
                json!({
                    "agent": agent_json("client-b"),
                    "channels": [], "tools": [], "accounts": [], "policies": []
                }),
            ),
            ("DELETE", "/api/agents/client-b") => {
                Reply::Json(200, json!({ "agents": [agent_json("client-a")] }))
            }
            _ => Reply::Json(404, json!({ "error": "unexpected route" })),
        }
    });
    let client = server.client(fresh("r1"));
    let agent_id = ConfiguredAgentId::new("client-a");
    let created_id = ConfiguredAgentId::new("client-b");

    let page = client.agent(&agent_id).unwrap();
    assert_eq!(page.policies[0].approvers, vec!["lead-a", "lead-b"]);

    let created = client
        .create_agent(&NewAgent {
            id: created_id.clone(),
            name: "Second".to_owned(),
            persona: None,
            principal: "Example Ltd".to_owned(),
            room: None,
            dm_room_id: None,
            create_dm_room: None,
            home_space: None,
            principal_kind: None,
            brain: None,
            project: None,
            spend_cap: None,
            enabled: true,
            worker_shell: false,
            reports_to: None,
            budget_limit_cents: None,
            visibility_mode: None,
            escalation_policy: None,
            max_concurrent_threads: None,
            role: None,
            notification_mode: None,
        })
        .unwrap();
    assert_eq!(created.agent.id, created_id);

    let updated = client
        .update_agent(
            &agent_id,
            &AgentChange {
                persona: Patch::Set("Updated persona".to_owned()),
                ..AgentChange::default()
            },
        )
        .unwrap();
    assert_eq!(updated.agent.id, agent_id);

    let policies = client
        .replace_agent_policies(
            &agent_id,
            &PoliciesRequest {
                policies: vec![Policy {
                    kind: ActionKind::Post,
                    approver: String::new(),
                    approvers: vec!["lead-a".to_owned(), "lead-b".to_owned()],
                }],
            },
        )
        .unwrap();
    assert_eq!(policies.policies[0].approvers.len(), 2);
    assert_eq!(client.delete_agent(&created_id).unwrap().agents.len(), 1);
    assert_eq!(
        server.requests_to("/api/agents/client-a/policies")[0].json(),
        json!({ "policies": [{ "kind": "post", "approver": "", "approvers": ["lead-a", "lead-b"] }] })
    );
}

#[test]
fn owner_updates_agent_supervision_and_actions() {
    let server =
        TestServer::start(
            |request| match (request.method.as_str(), request.path.as_str()) {
                ("PATCH", "/api/agents/client-a/supervision") => Reply::Json(
                    200,
                    json!({
                        "agent": agent_json("client-a"),
                        "channels": [],
                        "tools": [],
                        "accounts": [],
                        "policies": []
                    }),
                ),
                ("POST", "/api/agents/client-a/supervision/action") => Reply::Json(
                    200,
                    json!({
                        "agent": {
                            "agent": agent_json("client-a"),
                            "channels": [],
                            "tools": [],
                            "accounts": [],
                            "policies": []
                        },
                        "escalationTarget": "human:owner",
                        "wakesHuman": true,
                        "lineage": ["agent:client-a", "human:owner"]
                    }),
                ),
                _ => Reply::Json(404, json!({ "error": "unexpected route" })),
            },
        );
    let client = server.client(fresh("r1"));
    let agent_id = ConfiguredAgentId::new("client-a");

    let page = client
        .update_agent_supervision(
            &agent_id,
            &AgentSupervisionChange {
                budget_limit_cents: Patch::Set(2_500),
                visibility_mode: Some(AgentVisibilityMode::HomeDirect),
                ..AgentSupervisionChange::default()
            },
        )
        .unwrap();
    assert_eq!(page.agent.id, agent_id);
    assert_eq!(
        server.requests_to("/api/agents/client-a/supervision")[0].json(),
        json!({ "budgetLimitCents": 2500, "visibilityMode": "home_direct" })
    );

    let act = client
        .agent_supervision_action(
            &agent_id,
            &AgentSupervisionActionRequest {
                action: AgentSupervisionAction::Escalate,
                reason: Some("Need sign-off".to_owned()),
            },
        )
        .unwrap();
    assert!(act.wakes_human);
    assert_eq!(act.escalation_target.as_deref(), Some("human:owner"));
}

#[test]
fn owner_manages_approvers_and_trusted_requesters() {
    let server =
        TestServer::start(
            |request| match (request.method.as_str(), request.path.as_str()) {
                ("GET", "/api/approvers") => Reply::Json(
                    200,
                    json!({ "approvers": [approver_json("lead-a", "Lead A")] }),
                ),
                ("POST", "/api/approvers") | ("PATCH", "/api/approvers/lead-a") => {
                    Reply::Json(200, approver_json("lead-a", "Lead A Updated"))
                }
                ("DELETE", "/api/approvers/lead-a") => Reply::Json(200, json!({ "approvers": [] })),
                ("GET" | "PUT", "/api/trusted-requesters") => Reply::Json(
                    200,
                    json!({
                        "requesters": [{
                            "requester": "Trusted Lead",
                            "agent": "client-a",
                            "channel_kind": "slack",
                            "workspace": "T0EXAMPLE",
                            "user": "U0TRUSTED"
                        }]
                    }),
                ),
                _ => Reply::Json(404, json!({ "error": "unexpected route" })),
            },
        );
    let client = server.client(fresh("r1"));
    let agent_id = ConfiguredAgentId::new("client-a");
    let approver_id = ApproverId::new("lead-a");

    assert_eq!(client.approvers().unwrap().approvers.len(), 1);
    let made_approver = client
        .create_approver(&Approver {
            id: approver_id.clone(),
            name: "Lead A".to_owned(),
            slack_workspace: Some("T0EXAMPLE".to_owned()),
            slack_user: Some("U0APPROVER".to_owned()),
            webhook_url: None,
            webhook_secret: None,
            link: true,
        })
        .unwrap();
    assert_eq!(made_approver.id, approver_id);

    let changed_approver = client
        .update_approver(
            &approver_id,
            &ApproverChange {
                name: Some("Lead A Updated".to_owned()),
                ..ApproverChange::default()
            },
        )
        .unwrap();
    assert_eq!(changed_approver.name, "Lead A Updated");
    assert_eq!(
        client.delete_approver(&approver_id).unwrap().approvers,
        Vec::<Approver>::new()
    );

    let requesters = client.trusted_requesters().unwrap();
    assert_eq!(requesters.requesters[0].user.as_deref(), Some("U0TRUSTED"));
    let saved_requesters = client
        .replace_trusted_requesters(&TrustedRequestersPage {
            requesters: vec![TrustedRequester {
                requester: "Trusted Lead".to_owned(),
                agent: Some(agent_id),
                channel_kind: Some(ChannelKind::Slack),
                workspace: Some("T0EXAMPLE".to_owned()),
                user: Some("U0TRUSTED".to_owned()),
            }],
        })
        .unwrap();
    assert_eq!(saved_requesters.requesters.len(), 1);
    assert_eq!(
        server.requests_to("/api/trusted-requesters")[1].json(),
        json!({
            "requesters": [{
                "requester": "Trusted Lead",
                "agent": "client-a",
                "channel_kind": "slack",
                "workspace": "T0EXAMPLE",
                "user": "U0TRUSTED"
            }]
        })
    );
}
