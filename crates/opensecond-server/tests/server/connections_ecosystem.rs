//! The inbound MCP gateway, Browse and suggestions (ADR 0046 Server PR 4): RFC 9728 metadata
//! and the `401` challenge at `/mcp/external`; client grants made, used through the gate (their
//! Spaces, scopes and the connection's policy, each call a ledger row naming the client) and
//! revoked; account tokens checked for exactly this resource; the catalog by category, intent
//! and status; "Requested by you"; and suggestions ranked from a Space's ledger.

use opensecond_api::connection_catalog::{
    self as browse, CatalogPage, ConnectorRequestView, ConnectorRequestsPage, SuggestionsPage,
};
use opensecond_api::connections::{ConnectionActivityPage, ConnectionView};
use opensecond_api::inbound::{
    self, InboundClientCreated, InboundClientsPage, ProtectedResourceMetadata,
};
use opensecond_api::paths;
use opensecond_api::spaces::SpaceView;
use opensecond_core::scope::Visibility;
use opensecond_core::session::Session;
use opensecond_db::{Database, LedgerEntry, NewChannel};
use opensecond_server::app::Dependencies;
use opensecond_server::config::AuthMode;
use opensecond_server::services::connections::ConnectionDeps;
use opensecond_server::services::connections::inbound::{InboundIssuer, InboundKeys};
use serde_json::{Value, json};

use crate::common::{Answer, Call, TestApp};

/// The issuer the account-token tests sign as.
const ISSUER: &str = "https://accounts.example.com";
/// Their signing secret (a fixed key set holds it; discovery never takes a symmetric key).
const SECRET: &[u8] = b"a test-only signing secret, 32 bytes or more";

fn rpc(method: &str, params: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
}

async fn external(app: &TestApp, token: Option<&str>, body: &Value) -> Answer {
    let mut call = Call::post(inbound::MCP_EXTERNAL).json(body);
    if let Some(token) = token {
        call = call.header("authorization", &format!("Bearer {token}"));
    }
    app.call(call).await
}

/// A tool call's text, and whether it was an error.
async fn tool(app: &TestApp, token: &str, name: &str, arguments: &Value) -> (String, bool) {
    let answer = external(
        app,
        Some(token),
        &rpc(
            "tools/call",
            &json!({ "name": name, "arguments": arguments }),
        ),
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let result = &answer.json()["result"];
    let text = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (text, result["isError"] == true)
}

async fn grant(app: &TestApp, session: &Session, body: Value) -> InboundClientCreated {
    let made = app
        .call(
            Call::post(inbound::INBOUND_CLIENTS)
                .token(session)
                .json(&body),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    made.read_as()
}

async fn office(app: &TestApp, session: &Session) -> SpaceView {
    app.call(
        Call::post(paths::SPACES)
            .token(session)
            .json(&json!({ "name": "Office" })),
    )
    .await
    .read_as()
}

#[tokio::test]
pub(crate) async fn the_gateway_publishes_its_metadata_and_challenges_every_stranger() {
    let app = TestApp::new().await;
    for path in [inbound::PROTECTED_RESOURCE, inbound::PROTECTED_RESOURCE_MCP] {
        let answer = app.call(Call::get(path)).await;
        assert_eq!(answer.status, 200, "{}", answer.text);
        let metadata: ProtectedResourceMetadata = answer.read_as();
        assert!(
            metadata.resource.ends_with("/mcp/external"),
            "{}",
            metadata.resource
        );
        assert_eq!(metadata.bearer_methods_supported, ["header"]);
        assert_eq!(
            metadata.scopes_supported,
            ["mcp:read", "mcp:tools", "memory:read", "memory:write"]
        );
        assert!(
            metadata.authorization_servers.is_empty(),
            "no account here: client grants only"
        );
    }
    let ping = rpc("ping", &json!({}));
    let missing = external(&app, None, &ping).await;
    assert_eq!(missing.status, 401);
    let challenge = missing.header("www-authenticate");
    assert!(
        challenge.starts_with("Bearer resource_metadata=\"")
            && challenge.contains("/.well-known/oauth-protected-resource/mcp/external\""),
        "{challenge}"
    );
    assert!(
        !challenge.contains("error="),
        "no token, no error: {challenge}"
    );
    for stranger in ["osmcp_not-a-grant", "eyJhbGciOiJIUzI1NiJ9.e30.x"] {
        let refused = external(&app, Some(stranger), &ping).await;
        assert_eq!(refused.status, 401, "{stranger}");
        assert!(
            refused
                .header("www-authenticate")
                .contains("error=\"invalid_token\""),
            "{stranger}"
        );
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one grant's whole life: made, listed, used through the gate, revoked"
)]
pub(crate) async fn client_grants_are_made_used_through_the_gate_and_revoked() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let office = office(&app, &session).await;

    // Made: never without a Space, never for one that doesn't exist.
    assert_eq!(
        app.call(Call::get(inbound::INBOUND_CLIENTS)).await.status,
        401
    );
    let unsigned =
        Call::post(inbound::INBOUND_CLIENTS).json(&json!({ "name": "Desk", "spaces": [1] }));
    assert_eq!(app.call(unsigned).await.status, 401);
    for bad in [
        json!({ "name": "Desk", "spaces": [] }),
        json!({ "name": " ", "spaces": [1] }),
        json!({ "name": "Desk", "spaces": [999] }),
        json!({ "name": "Desk", "spaces": [1], "scopes": ["mcp:admin"] }),
    ] {
        let answer = app
            .call(
                Call::post(inbound::INBOUND_CLIENTS)
                    .token(&session)
                    .json(&bad),
            )
            .await;
        assert_eq!(answer.status, 400, "{bad}: {}", answer.text);
    }
    let desk = grant(
        &app,
        &session,
        json!({ "name": "Desk assistant", "spaces": [1, 1] }),
    )
    .await;
    assert_eq!(desk.client.spaces, [1]);
    assert_eq!(desk.client.scopes, ["mcp:read", "mcp:tools"]);
    assert!(desk.client.active && desk.client.client_id.starts_with("ic_"));
    assert!(desk.resource.ends_with("/mcp/external"));
    let reader = grant(
        &app,
        &session,
        json!({ "name": "Reader", "spaces": [1], "scopes": ["mcp:read"] }),
    )
    .await;
    let away = grant(
        &app,
        &session,
        json!({ "name": "Office bot", "spaces": [office.id] }),
    )
    .await;
    let listed: InboundClientsPage = app
        .call(Call::get(inbound::INBOUND_CLIENTS).token(&session))
        .await
        .read_as();
    assert_eq!(listed.clients.len(), 3);
    assert!(listed.clients[0].last_used_at.is_none());
    assert!(
        !app.call(Call::get(inbound::INBOUND_CLIENTS).token(&session))
            .await
            .text
            .contains(&desk.token),
        "the token is shown once, never listed"
    );

    // MCP: the handshake, and only the gated tools, each with its Space argument.
    let init = external(
        &app,
        Some(&desk.token),
        &rpc("initialize", &json!({ "protocolVersion": "2025-06-18" })),
    )
    .await;
    assert_eq!(init.status, 200, "{}", init.text);
    assert_eq!(init.json()["result"]["protocolVersion"], "2025-06-18");
    let notified = external(
        &app,
        Some(&desk.token),
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(notified.status, 202);
    let unreadable = app
        .call(
            Call::post(inbound::MCP_EXTERNAL)
                .header("authorization", &format!("Bearer {}", desk.token))
                .raw("{not json"),
        )
        .await;
    assert_eq!(unreadable.status, 400);
    let listed = external(&app, Some(&desk.token), &rpc("tools/list", &json!({}))).await;
    let tools = listed.json()["result"]["tools"].as_array().unwrap().clone();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(
        names
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "add_event",
            "add_reminder",
            "calendar",
            "mcp_call",
            "reminders"
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["space"]["enum"],
        json!([1])
    );

    // A call goes through the gate, and its ledger row names the client.
    let (text, _) = tool(&app, &desk.token, "calendar", &json!({})).await;
    assert!(
        !text.contains("connection_") && !text.contains("inbound_"),
        "{text}"
    );
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("hands")).token(&session))
        .await
        .read_as();
    assert_eq!(rows.rows[0].decision, "allowed");
    assert_eq!(
        rows.rows[0].inbound_client.as_deref(),
        Some(desk.client.client_id.as_str())
    );
    assert_eq!(
        rows.rows[0].agent,
        format!("inbound:{}", desk.client.client_id)
    );

    // Its own Spaces only, and the connection's Space binding too.
    let (text, error) = tool(
        &app,
        &desk.token,
        "calendar",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(error && text.contains("inbound_space_denied"), "{text}");
    let (text, error) = tool(&app, &away.token, "calendar", &json!({})).await;
    assert!(error && text.contains("connection_space_denied"), "{text}");

    // A read-only grant never changes anything; never is final for every client.
    let (text, error) = tool(
        &app,
        &reader.token,
        "add_reminder",
        &json!({ "title": "Call the plumber" }),
    )
    .await;
    assert!(error && text.contains("inbound_scope"), "{text}");
    let never: ConnectionView = app
        .call(
            Call::patch(&paths::connection("hands"))
                .token(&session)
                .json(&json!({ "groups": { "change": "never" } })),
        )
        .await
        .read_as();
    assert_eq!(never.id, "hands");
    let (text, error) = tool(
        &app,
        &desk.token,
        "add_reminder",
        &json!({ "title": "Call the plumber" }),
    )
    .await;
    assert!(error && text.contains("connection_never"), "{text}");
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("hands")).token(&session))
        .await
        .read_as();
    let decisions: Vec<(&str, Option<&str>)> = rows
        .rows
        .iter()
        .map(|r| (r.decision.as_str(), r.inbound_client.as_deref()))
        .collect();
    assert_eq!(
        decisions,
        [
            ("never", Some(desk.client.client_id.as_str())),
            ("never", Some(reader.client.client_id.as_str())),
            ("space_denied", Some(away.client.client_id.as_str())),
            ("space_denied", Some(desk.client.client_id.as_str())),
            ("allowed", Some(desk.client.client_id.as_str())),
        ]
    );

    // Revoked: at once, and listed as such.
    let path = inbound::inbound_client(desk.client.id);
    assert_eq!(app.call(Call::delete(&path)).await.status, 401);
    assert_eq!(
        app.call(Call::delete(&inbound::inbound_client(999)).token(&session))
            .await
            .status,
        404
    );
    assert_eq!(
        app.call(Call::delete(&path).token(&session)).await.status,
        204
    );
    let revoked = external(&app, Some(&desk.token), &rpc("ping", &json!({}))).await;
    assert_eq!(revoked.status, 401);
    assert!(revoked.header("www-authenticate").contains("invalid_token"));
    let listed: InboundClientsPage = app
        .call(Call::get(inbound::INBOUND_CLIENTS).token(&session))
        .await
        .read_as();
    let desk_now = listed
        .clients
        .iter()
        .find(|c| c.id == desk.client.id)
        .unwrap();
    assert!(!desk_now.active && desk_now.revoked_at.is_some());
    assert!(desk_now.last_used_at.is_some());

    // A multi-Space grant picks its Space from the tool's `space` argument.
    let multi = grant(
        &app,
        &session,
        json!({ "name": "Both spaces", "spaces": [1, office.id] }),
    )
    .await;
    let (text, error) = tool(
        &app,
        &multi.token,
        "calendar",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(error && text.contains("connection_space_denied"), "{text}");
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("hands")).token(&session))
        .await
        .read_as();
    assert_eq!(rows.rows[0].space, office.id.to_string());
    assert_eq!(
        rows.rows[0].inbound_client.as_deref(),
        Some(multi.client.client_id.as_str())
    );
}

#[expect(clippy::unwrap_used, reason = "test helper: a failure fails the test")]
fn account_app_deps(dependencies: Dependencies) -> Dependencies {
    let key = base64_url(SECRET);
    let keys = serde_json::from_value(json!({
        "keys": [{ "kty": "oct", "kid": "k1", "alg": "HS256", "k": key }]
    }))
    .unwrap();
    Dependencies {
        connections: ConnectionDeps {
            inbound_issuer: Some(InboundIssuer {
                issuer: ISSUER.to_owned(),
                keys: InboundKeys::Fixed(keys),
            }),
            ..dependencies.connections
        },
        ..dependencies
    }
}

fn base64_url(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

#[expect(clippy::unwrap_used, reason = "test helper: a failure fails the test")]
fn sign_claims(claims: &Value) -> String {
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256);
    header.kid = Some("k1".to_owned());
    jsonwebtoken::encode(
        &header,
        claims,
        &jsonwebtoken::EncodingKey::from_secret(SECRET).unwrap(),
    )
    .unwrap()
}

fn account_token(audience: &str, scope: Option<&str>, expires_in: i64) -> String {
    let now = jiff::Timestamp::now().as_second();
    let mut claims = json!({
        "iss": ISSUER,
        "sub": "user_1",
        "azp": "desktop-client",
        "aud": audience,
        "iat": now,
        "exp": now + expires_in,
    });
    if let Some(scope) = scope {
        claims["scope"] = json!(scope);
    }
    sign_claims(&claims)
}

#[tokio::test]
pub(crate) async fn account_tokens_must_be_for_exactly_this_resource() {
    let app = TestApp::with_dependencies(AuthMode::Enforce, |d, _| account_app_deps(d)).await;
    let metadata: ProtectedResourceMetadata = app
        .call(Call::get(inbound::PROTECTED_RESOURCE_MCP))
        .await
        .read_as();
    assert_eq!(metadata.authorization_servers, [ISSUER]);
    let resource = metadata.resource;
    let ping = rpc("ping", &json!({}));

    let good = account_token(&resource, Some("openid mcp:read"), 600);
    let answer = external(&app, Some(&good), &ping).await;
    assert_eq!(answer.status, 200, "{}", answer.text);

    let now = jiff::Timestamp::now().as_second();
    let wrong_issuer = sign_claims(&json!({
        "iss": "https://other.example.com",
        "sub": "user_1",
        "azp": "desktop-client",
        "aud": resource,
        "scope": "mcp:read",
        "iat": now,
        "exp": now + 600,
    }));
    let missing_aud = sign_claims(&json!({
        "iss": ISSUER,
        "sub": "user_1",
        "azp": "desktop-client",
        "scope": "mcp:read",
        "iat": now,
        "exp": now + 600,
    }));

    for (token, why) in [
        (
            account_token("https://other.example.com/mcp", Some("mcp:read"), 600),
            "another resource",
        ),
        (account_token(&resource, Some("mcp:read"), -600), "expired"),
        (wrong_issuer, "another issuer"),
        (missing_aud, "missing audience"),
    ] {
        let refused = external(&app, Some(&token), &ping).await;
        assert_eq!(refused.status, 401, "{why}");
        assert!(
            refused.header("www-authenticate").contains("invalid_token"),
            "{why}"
        );
    }
    let unscoped = external(
        &app,
        Some(&account_token(&resource, Some("openid"), 600)),
        &ping,
    )
    .await;
    assert_eq!(unscoped.status, 403);
    assert!(
        unscoped
            .header("www-authenticate")
            .contains("insufficient_scope")
    );

    // An account token acts in the Personal Space, read-only with mcp:read alone.
    let (text, error) = tool(&app, &good, "add_reminder", &json!({ "title": "x" })).await;
    assert!(error && text.contains("inbound_scope"), "{text}");
    let session = app.sign_in().await;
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("hands")).token(&session))
        .await
        .read_as();
    assert_eq!(
        rows.rows[0].inbound_client.as_deref(),
        Some("oauth:desktop-client")
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end verification of all 4 external memory gates, 6 MCP tools, ledger, and kill-switch"
)]
pub(crate) async fn external_memory_sharing_enforces_all_four_gates_and_logs_ledger() {
    use opensecond_api::inbound::InboundMemoryConfig;
    use opensecond_plugin_memory::FactService;
    use opensecond_plugin_memory::facts::{SetFact, SpaceChange};

    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let office = office(&app, &session).await;

    // Seed normal + sensitive + health + money facts in Office, plus a fact in Personal.
    let work_id = app
        .state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Release Cadence".to_owned(),
            text: "Ship desktop builds every Tuesday morning.".to_owned(),
            source: Some("team note".to_owned()),
            space: SpaceChange::In(office.id),
            ..SetFact::default()
        })
        .await
        .unwrap();
    let health_id = app
        .state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "health".to_owned(),
            title: "Blood Pressure".to_owned(),
            text: "Takes morning blood pressure reading SECRET_HEALTH_TOKEN.".to_owned(),
            source: Some("clinic".to_owned()),
            space: SpaceChange::In(office.id),
            ..SetFact::default()
        })
        .await
        .unwrap();
    let money_id = app
        .state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "money".to_owned(),
            title: "Annual Bonus".to_owned(),
            text: "Received SECRET_MONEY_TOKEN equity grant.".to_owned(),
            source: Some("payroll".to_owned()),
            space: SpaceChange::In(office.id),
            ..SetFact::default()
        })
        .await
        .unwrap();
    let sensitive_work_id = app
        .state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "work".to_owned(),
            title: "Private Offer".to_owned(),
            text: "Confidential SECRET_FLAGGED_TOKEN terms.".to_owned(),
            source: Some("owner".to_owned()),
            space: SpaceChange::In(office.id),
            ..SetFact::default()
        })
        .await
        .unwrap();
    let personal_id = app
        .state
        .facts()
        .unwrap()
        .set_fact(SetFact {
            category: "home".to_owned(),
            title: "Garage Code".to_owned(),
            text: "Personal Space SECRET_PERSONAL_TOKEN code.".to_owned(),
            source: Some("owner".to_owned()),
            space: SpaceChange::Personal,
            ..SetFact::default()
        })
        .await
        .unwrap();

    // Mark health fact pinned and work/private-offer sensitive: yes on disk.
    let context_dir = FactService::folder_beside(app.url.path());
    let health_path = context_dir.join(format!("{health_id}.md"));
    let health_markdown = std::fs::read_to_string(&health_path).unwrap();
    std::fs::write(
        &health_path,
        health_markdown.replace("---\ntitle:", "---\nprofile: pin\ntitle:"),
    )
    .unwrap();
    let sensitive_path = context_dir.join(format!("{sensitive_work_id}.md"));
    let sensitive_md = std::fs::read_to_string(&sensitive_path).unwrap();
    std::fs::write(
        &sensitive_path,
        sensitive_md.replace("---\ntitle:", "---\nsensitive: yes\nprofile: pin\ntitle:"),
    )
    .unwrap();

    // REST config endpoints: 401 unsigned, default strictly OFF & empty, 400 unknown Space.
    assert_eq!(
        app.call(Call::get(inbound::INBOUND_MEMORY)).await.status,
        401
    );
    assert_eq!(
        app.call(
            Call::put(inbound::INBOUND_MEMORY)
                .json(&json!({ "externalMemoryEnabled": true, "allowedSpaces": [1] }))
        )
        .await
        .status,
        401
    );
    let initial: InboundMemoryConfig = app
        .call(Call::get(inbound::INBOUND_MEMORY).token(&session))
        .await
        .read_as();
    assert!(!initial.external_memory_enabled);
    assert_eq!(initial.allowed_spaces, [] as [i64; 0]);

    let bad_space = app
        .call(
            Call::put(inbound::INBOUND_MEMORY)
                .token(&session)
                .json(&json!({ "externalMemoryEnabled": true, "allowedSpaces": [999] })),
        )
        .await;
    assert_eq!(bad_space.status, 400, "{}", bad_space.text);

    // Grants: default omits memory:*; create read-only, read+write (both spaces), and personal-only.
    let default_grant = grant(
        &app,
        &session,
        json!({ "name": "Default app", "spaces": [1, office.id] }),
    )
    .await;
    assert_eq!(default_grant.client.scopes, ["mcp:read", "mcp:tools"]);

    let reader = grant(
        &app,
        &session,
        json!({ "name": "Memory reader", "spaces": [1, office.id], "scopes": ["memory:read"] }),
    )
    .await;
    let writer = grant(
        &app,
        &session,
        json!({
            "name": "Memory writer",
            "spaces": [1, office.id],
            "scopes": ["mcp:read", "memory:read", "memory:write"]
        }),
    )
    .await;
    let personal_only = grant(
        &app,
        &session,
        json!({
            "name": "Personal only",
            "spaces": [1],
            "scopes": ["memory:read", "memory:write"]
        }),
    )
    .await;

    // Gate 1: Default OFF refuses every memory tool call and hides them from tools/list.
    let off_list = external(&app, Some(&writer.token), &rpc("tools/list", &json!({}))).await;
    let off_body = off_list.json();
    let off_names: Vec<&str> = off_body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(
        !off_names.iter().any(|n| n.starts_with("memory_")),
        "{off_names:?}"
    );
    for (name, args) in [
        ("memory_profile", json!({ "space": office.id })),
        (
            "memory_recall",
            json!({ "q": "Release", "space": office.id }),
        ),
        ("memory_facts", json!({ "space": office.id })),
        ("memory_graph", json!({ "space": office.id })),
        (
            "memory_remember",
            json!({
                "space": office.id,
                "category": "work",
                "title": "Blocked",
                "text": "Should not save."
            }),
        ),
        (
            "memory_forget",
            json!({ "space": office.id, "id": work_id }),
        ),
    ] {
        let (text, err) = tool(&app, &writer.token, name, &args).await;
        assert!(
            err && text.contains("external_memory_disabled"),
            "{name}: {text}"
        );
    }

    // Opt in Office only (Personal stays locked).
    let saved: InboundMemoryConfig = app
        .call(
            Call::put(inbound::INBOUND_MEMORY)
                .token(&session)
                .json(&json!({ "externalMemoryEnabled": true, "allowedSpaces": [office.id] })),
        )
        .await
        .read_as();
    assert!(saved.external_memory_enabled);
    assert_eq!(saved.allowed_spaces, [office.id]);
    let reread: InboundMemoryConfig = app
        .call(Call::get(inbound::INBOUND_MEMORY).token(&session))
        .await
        .read_as();
    assert_eq!(reread, saved);

    // Gate 2: Non-opted Space (Personal) refused even when token includes Personal.
    let (text, err) = tool(&app, &writer.token, "memory_facts", &json!({ "space": 1 })).await;
    assert!(
        err && text.contains("external_memory_space_denied"),
        "{text}"
    );
    // Token Space allow-list refuses Office when token only grants Personal.
    let (text, err) = tool(
        &app,
        &personal_only.token,
        "memory_facts",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(err && text.contains("inbound_space_denied"), "{text}");

    // tools/list exposes only permitted memory tools with intersected Space enum.
    let reader_list = external(&app, Some(&reader.token), &rpc("tools/list", &json!({}))).await;
    let reader_tools = reader_list.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();
    let reader_names: std::collections::BTreeSet<&str> = reader_tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(
        reader_names,
        [
            "memory_facts",
            "memory_graph",
            "memory_profile",
            "memory_recall"
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(
        reader_tools[0]["inputSchema"]["properties"]["space"]["enum"],
        json!([office.id])
    );

    // Gate 3: Default grant lacks memory:read; memory:read-only refuses mutations and calendar.
    let (text, err) = tool(
        &app,
        &default_grant.token,
        "memory_facts",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(err && text.contains("inbound_scope"), "{text}");
    let (text, err) = tool(
        &app,
        &reader.token,
        "memory_remember",
        &json!({ "space": office.id, "category": "work", "title": "X", "text": "Y" }),
    )
    .await;
    assert!(err && text.contains("inbound_scope"), "{text}");
    let (text, err) = tool(
        &app,
        &reader.token,
        "memory_forget",
        &json!({ "space": office.id, "id": work_id }),
    )
    .await;
    assert!(err && text.contains("inbound_scope"), "{text}");
    let (text, err) = tool(
        &app,
        &reader.token,
        "calendar",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(err && text.contains("inbound_scope"), "{text}");

    // Gate 4: Sensitive, health, money, and other-Space facts never leak on any read tool.
    for (name, args) in [
        ("memory_facts", json!({ "space": office.id })),
        ("memory_profile", json!({ "space": office.id })),
        (
            "memory_recall",
            json!({ "q": "SECRET", "space": office.id }),
        ),
        ("memory_graph", json!({ "space": office.id })),
    ] {
        let (text, err) = tool(&app, &reader.token, name, &args).await;
        assert!(!err, "{name}: {text}");
        for forbidden in [
            "SECRET_HEALTH_TOKEN",
            "SECRET_MONEY_TOKEN",
            "SECRET_FLAGGED_TOKEN",
            "SECRET_PERSONAL_TOKEN",
            &health_id,
            &money_id,
            &sensitive_work_id,
            &personal_id,
        ] {
            assert!(
                !text.contains(forbidden),
                "{name} leaked {forbidden}: {text}"
            );
        }
    }
    let (facts_text, err) = tool(
        &app,
        &reader.token,
        "memory_facts",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(!err && facts_text.contains(&work_id), "{facts_text}");
    let (profile_text, err) = tool(
        &app,
        &reader.token,
        "memory_profile",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(
        !err && profile_text.contains("Release Cadence"),
        "{profile_text}"
    );
    let (recall_text, err) = tool(
        &app,
        &reader.token,
        "memory_recall",
        &json!({ "q": "Tuesday", "space": office.id }),
    )
    .await;
    assert!(
        !err && recall_text.contains("Release Cadence"),
        "{recall_text}"
    );
    let (graph_text, err) = tool(
        &app,
        &reader.token,
        "memory_graph",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(!err && graph_text.contains(&work_id), "{graph_text}");

    // memory_facts filtered explicitly to health/money returns empty list.
    let (health_facts_text, err) = tool(
        &app,
        &reader.token,
        "memory_facts",
        &json!({ "space": office.id, "category": "health" }),
    )
    .await;
    assert!(!err);
    let parsed_health: Value = serde_json::from_str(&health_facts_text).unwrap();
    assert_eq!(parsed_health["facts"].as_array().unwrap().len(), 0);

    // memory_write mutations succeed inside allowed Space and refuse sensitive/cross-Space writes.
    let (rem_text, err) = tool(
        &app,
        &writer.token,
        "memory_remember",
        &json!({
            "space": office.id,
            "category": "projects",
            "title": "Launch Checklist",
            "text": "Verify smoke tests before tagging."
        }),
    )
    .await;
    assert!(!err, "{rem_text}");
    let remembered: Value = serde_json::from_str(&rem_text).unwrap();
    let created_id = remembered["id"].as_str().unwrap().to_owned();

    let (text, err) = tool(
        &app,
        &writer.token,
        "memory_remember",
        &json!({
            "space": office.id,
            "category": "health",
            "title": "Meds",
            "text": "Nope."
        }),
    )
    .await;
    assert!(err && text.contains("category must be one of"), "{text}");

    for protected in [&health_id, &money_id, &sensitive_work_id, &personal_id] {
        let (text, err) = tool(
            &app,
            &writer.token,
            "memory_forget",
            &json!({ "space": office.id, "id": protected }),
        )
        .await;
        assert!(err && text.contains("no fact"), "{protected}: {text}");
    }

    let (forget_text, err) = tool(
        &app,
        &writer.token,
        "memory_forget",
        &json!({ "space": office.id, "id": created_id }),
    )
    .await;
    assert!(!err && forget_text.contains(&created_id), "{forget_text}");

    // Cross-Space multi-Space recall (`allSpaces: true`) searches only the intersection of
    // token Spaces and server opted-in Spaces, never leaking non-opted-in Spaces or Gate-4 facts.
    let (multi_text, err) = tool(
        &app,
        &reader.token,
        "memory_recall",
        &json!({ "space": office.id, "q": "deploy", "allSpaces": true }),
    )
    .await;
    assert!(!err, "{multi_text}");
    let multi_json: Value = serde_json::from_str(&multi_text).unwrap();
    assert_eq!(multi_json["spaces"], json!([office.id]));
    assert!(!multi_text.contains("Personal Secret"));

    // Explicitly requesting a non-opted-in Space in `spaces` is strictly refused.
    let (denied_multi, err) = tool(
        &app,
        &reader.token,
        "memory_recall",
        &json!({ "space": office.id, "q": "deploy", "spaces": [office.id, 1] }),
    )
    .await;
    assert!(
        err && denied_multi.contains("external_memory_space_denied"),
        "{denied_multi}"
    );

    // Kill-switch: toggling master OFF immediately cuts off active tokens.
    let disabled: InboundMemoryConfig = app
        .call(
            Call::put(inbound::INBOUND_MEMORY)
                .token(&session)
                .json(&json!({ "externalMemoryEnabled": false, "allowedSpaces": [office.id] })),
        )
        .await
        .read_as();
    assert!(!disabled.external_memory_enabled);
    let (text, err) = tool(
        &app,
        &reader.token,
        "memory_facts",
        &json!({ "space": office.id }),
    )
    .await;
    assert!(err && text.contains("external_memory_disabled"), "{text}");

    // Action ledger records every allowed and refused call naming inbound_client.
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("memory")).token(&session))
        .await
        .read_as();
    assert!(
        rows.rows.len() >= 18,
        "expected full ledger, got {}",
        rows.rows.len()
    );
    assert!(
        rows.rows.iter().all(|r| r.inbound_client.is_some()),
        "every row must name inbound_client"
    );
    assert!(rows.rows.iter().any(|r| r.tool == "memory_remember"
        && r.decision == "allowed"
        && r.inbound_client.as_deref() == Some(writer.client.client_id.as_str())));
    assert!(rows.rows.iter().any(|r| r.tool == "memory_facts"
        && r.decision == "paused"
        && r.inbound_client.as_deref() == Some(reader.client.client_id.as_str())));
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "category, intent, status, refusals")]
pub(crate) async fn the_catalog_filters_by_category_and_intent_and_shows_live_status() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let office = office(&app, &session).await;
    assert_eq!(app.call(Call::get(browse::CATALOG)).await.status, 401);
    for bad in ["category=toys", "space=abc", "space=999"] {
        let answer = app
            .call(Call::get(browse::CATALOG).token(&session).query(bad))
            .await;
        assert_eq!(answer.status, 400, "{bad}: {}", answer.text);
    }
    let all: CatalogPage = app
        .call(Call::get(browse::CATALOG).token(&session))
        .await
        .read_as();
    assert_eq!(all.space, 1);
    assert_eq!(
        all.categories
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        browse::CATEGORIES
    );
    let ids: Vec<&str> = all.entries.iter().map(|e| e.id.as_str()).collect();
    for id in [
        "gmail",
        "google-calendar",
        "outlook",
        "slack",
        "github",
        "imap",
        "google-drive",
        "mcp",
        "linear",
        "notion",
        "stripe",
        "claude",
        "hands",
    ] {
        assert!(ids.contains(&id), "{id}");
    }
    let total: u32 = all.categories.iter().map(|c| c.count).sum();
    assert_eq!(total as usize, all.entries.len());
    let gmail = all.entries.iter().find(|e| e.id == "gmail").unwrap();
    assert_eq!(gmail.source, "library");
    assert_eq!(gmail.auth_modes, ["oauth"]);
    assert_ne!(gmail.starter_prompts, Vec::<String>::new());
    assert!(
        gmail
            .action_groups
            .iter()
            .any(|g| g.id == "send" && g.fixed_core)
    );
    let hands = all.entries.iter().find(|e| e.id == "hands").unwrap();
    assert!(
        hands.connected,
        "the Mac is connected in the Personal Space"
    );
    assert_eq!(hands.connection_ids, ["hands"]);

    // By category.
    let mcp: CatalogPage = app
        .call(
            Call::get(browse::CATALOG)
                .token(&session)
                .query("category=mcp"),
        )
        .await
        .read_as();
    assert!(mcp.entries.iter().all(|e| e.category == "mcp"));
    let dev: CatalogPage = app
        .call(
            Call::get(browse::CATALOG)
                .token(&session)
                .query("category=code_dev"),
        )
        .await
        .read_as();
    let dev_ids: Vec<&str> = dev.entries.iter().map(|e| e.id.as_str()).collect();
    assert!(
        dev_ids.contains(&"github") && dev_ids.contains(&"linear"),
        "{dev_ids:?}"
    );
    assert!(
        dev.entries
            .iter()
            .filter(|e| e.source == "curated")
            .all(|e| e.url.as_deref().is_some_and(|u| u.starts_with("https://")))
    );

    // By intent: every word, the best match first.
    let pay: CatalogPage = app
        .call(
            Call::get(browse::CATALOG)
                .token(&session)
                .query("q=failed%20payments"),
        )
        .await
        .read_as();
    assert_eq!(pay.entries[0].id, "stripe");
    let named: CatalogPage = app
        .call(Call::get(browse::CATALOG).token(&session).query("q=linear"))
        .await
        .read_as();
    assert_eq!(named.entries[0].id, "linear");
    let none: CatalogPage = app
        .call(
            Call::get(browse::CATALOG)
                .token(&session)
                .query("q=zebra%20quantum"),
        )
        .await
        .read_as();
    assert!(none.entries.is_empty() && none.categories.iter().all(|c| c.count == 0));

    // Status is the Space's.
    let away: CatalogPage = app
        .call(
            Call::get(browse::CATALOG)
                .token(&session)
                .query(&format!("space={}", office.id)),
        )
        .await
        .read_as();
    assert!(
        !away.entries.iter().any(|e| e.connected),
        "nothing is bound to Office"
    );
}

#[tokio::test]
pub(crate) async fn connector_requests_are_made_listed_and_withdrawn() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    assert_eq!(app.call(Call::get(browse::REQUESTS)).await.status, 401);
    let unsigned = Call::post(browse::REQUESTS).json(&json!({ "name": "Asana" }));
    assert_eq!(app.call(unsigned).await.status, 401);
    for bad in [
        json!({ "name": "  " }),
        json!({ "name": "Asana", "url": "http://asana.example.com" }),
        json!({ "name": "Asana", "category": "toys" }),
    ] {
        let answer = app
            .call(Call::post(browse::REQUESTS).token(&session).json(&bad))
            .await;
        assert_eq!(answer.status, 400, "{bad}: {}", answer.text);
    }
    let first: ConnectorRequestView = {
        let made = app
            .call(
                Call::post(browse::REQUESTS)
                    .token(&session)
                    .json(&json!({ "name": " Asana " })),
            )
            .await;
        assert_eq!(made.status, 201, "{}", made.text);
        made.read_as()
    };
    assert_eq!(first.name, "Asana");
    assert_eq!(first.status, "requested");
    let second: ConnectorRequestView = app
        .call(Call::post(browse::REQUESTS).token(&session).json(&json!({
            "name": "Airtable",
            "url": "https://airtable.example.com",
            "notes": "Our content calendar",
            "category": "docs_storage"
        })))
        .await
        .read_as();
    let page: ConnectorRequestsPage = app
        .call(Call::get(browse::REQUESTS).token(&session))
        .await
        .read_as();
    assert_eq!(
        page.requests.iter().map(|r| r.id).collect::<Vec<_>>(),
        [second.id, first.id]
    );
    assert_eq!(page.requests[0].category.as_deref(), Some("docs_storage"));
    let path = browse::request(first.id);
    assert_eq!(app.call(Call::delete(&path)).await.status, 401);
    assert_eq!(
        app.call(Call::delete(&path).token(&session)).await.status,
        204
    );
    assert_eq!(
        app.call(Call::delete(&path).token(&session)).await.status,
        404
    );
    let page: ConnectorRequestsPage = app
        .call(Call::get(browse::REQUESTS).token(&session))
        .await
        .read_as();
    assert_eq!(page.requests.len(), 1);
}

#[tokio::test]
pub(crate) async fn suggestions_rank_from_the_space_s_ledger_and_offer_starters() {
    let app = TestApp::new().await;
    let session = app.sign_in().await;
    let office = office(&app, &session).await;
    let db = Database::connect(&app.url).await.unwrap();
    db.scopes()
        .create_channel(
            NewChannel {
                name: "design-review".to_owned(),
                space: opensecond_core::SpaceId::new(office.id),
                visibility: Visibility::Public,
                agents: Vec::new(),
                by: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    for _ in 0..3 {
        db.connections()
            .append(&LedgerEntry {
                at: app.clock_now(),
                connection_id: "gmail:work".to_owned(),
                kind: "app".to_owned(),
                action_group: "read".to_owned(),
                tool: "gmail_search".to_owned(),
                space_id: office.id.to_string(),
                agent_id: "assistant".to_owned(),
                decision: "space_denied".to_owned(),
                ..LedgerEntry::default()
            })
            .await
            .unwrap();
    }

    assert_eq!(app.call(Call::get(browse::SUGGESTIONS)).await.status, 401);
    for bad in ["space=999", "space=abc"] {
        let answer = app
            .call(Call::get(browse::SUGGESTIONS).token(&session).query(bad))
            .await;
        assert_eq!(answer.status, 400, "{bad}");
    }
    let query = format!("space={}", office.id);
    let page: SuggestionsPage = app
        .call(Call::get(browse::SUGGESTIONS).token(&session).query(&query))
        .await
        .read_as();
    assert_eq!(page.space, office.id);
    let first = &page.recommended_connectors[0];
    assert_eq!(first.entry.id, "gmail");
    assert!(first.reason.contains("3 times"), "{}", first.reason);
    assert!(
        page.recommended_connectors
            .iter()
            .any(|s| s.entry.id == "figma" && s.reason.contains("#design-review")),
        "the Channel's work"
    );
    assert!(
        page.recommended_connectors
            .windows(2)
            .all(|w| w[0].score >= w[1].score)
    );
    assert!(
        page.starter_prompts.is_empty(),
        "nothing is connected in Office"
    );
    let again: SuggestionsPage = app
        .call(Call::get(browse::SUGGESTIONS).token(&session).query(&query))
        .await
        .read_as();
    assert_eq!(again, page, "deterministic");

    // The Personal Space: its Mac is connected, so its prompts are offered, and it is never
    // suggested there.
    let personal: SuggestionsPage = app
        .call(Call::get(browse::SUGGESTIONS).token(&session))
        .await
        .read_as();
    assert_eq!(personal.space, 1);
    assert!(
        personal
            .starter_prompts
            .iter()
            .any(|p| p.connector == "hands" && p.connection_id == "hands")
    );
    assert!(
        !personal
            .recommended_connectors
            .iter()
            .any(|s| s.entry.id == "hands")
    );
}
