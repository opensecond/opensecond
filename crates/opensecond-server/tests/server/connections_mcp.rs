//! MCP servers and sign-ins (ADR 0046, PR 2): a probe that keeps nothing and refuses addresses
//! it never reaches; adding a server (open, signing in with OAuth through discovery and client
//! registration, or local over `stdio` with the owner's OK); its tools reached only through the
//! connection gate (Space, `ask`, `never`, pause, reclassification when its tool list changes,
//! a ledger row each); sign-in flows with their `connection.flow` events; and disconnecting,
//! which revokes, forgets the secrets and keeps the ledger.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure fails the test that called them"
)]

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use opensecond_api::connections::{
    ConnectionActivityPage, ConnectionFlow, ConnectionView, FlowState, GroupPolicy, McpProbe,
};
use opensecond_api::paths;
use opensecond_api::spaces::SpaceView;
use opensecond_core::RoomId;
use opensecond_core::scope::Visibility;
use opensecond_db::{Database, NewChannel};
use opensecond_server::config::AuthMode;
use serde_json::{Value, json};

use crate::common::{Call, TestApp};

/// A remote MCP server on a loopback address: open, or signing in with OAuth (its own
/// authorization server: metadata, registration, token and revocation endpoints).
struct FakeMcp {
    base: String,
    oauth: bool,
    tools: Mutex<Vec<Value>>,
    calls: Mutex<Vec<String>>,
    revoked: Mutex<u32>,
}

impl FakeMcp {
    #[expect(
        clippy::disallowed_methods,
        reason = "a stand-in MCP server and authorization server, not routes of the server's document"
    )]
    async fn serve(oauth: bool) -> Arc<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let me = Arc::new(Self {
            base,
            oauth,
            tools: Mutex::new(vec![
                tool("list_issues", Some(true), None),
                tool("create_issue", None, None),
                tool("delete_issue", None, Some(true)),
            ]),
            calls: Mutex::new(Vec::new()),
            revoked: Mutex::new(0),
        });
        let rpc = Arc::clone(&me);
        let resource = Arc::clone(&me);
        let issuer = Arc::clone(&me);
        let revoke = Arc::clone(&me);
        let router = axum::Router::new()
            .route(
                "/mcp",
                axum::routing::post(move |headers: HeaderMap, body: Bytes| {
                    let me = Arc::clone(&rpc);
                    async move { me.rpc(&headers, &body) }
                }),
            )
            .route(
                "/.well-known/oauth-protected-resource/mcp",
                axum::routing::get(move || {
                    let me = Arc::clone(&resource);
                    async move {
                        axum::Json(json!({
                            "resource": format!("{}/mcp", me.base),
                            "authorization_servers": [me.base],
                            "scopes_supported": ["issues"],
                        }))
                    }
                }),
            )
            .route(
                "/.well-known/oauth-authorization-server",
                axum::routing::get(move || {
                    let me = Arc::clone(&issuer);
                    async move {
                        let base = &me.base;
                        axum::Json(json!({
                            "issuer": base,
                            "authorization_endpoint": format!("{base}/authorize"),
                            "token_endpoint": format!("{base}/token"),
                            "registration_endpoint": format!("{base}/register"),
                            "revocation_endpoint": format!("{base}/revoke"),
                            "code_challenge_methods_supported": ["S256"],
                            "response_types_supported": ["code"],
                        }))
                    }
                }),
            )
            .route(
                "/register",
                axum::routing::post(|| async {
                    (
                        StatusCode::CREATED,
                        axum::Json(json!({ "client_id": "client-xyz" })),
                    )
                }),
            )
            .route(
                "/token",
                axum::routing::post(|| async {
                    axum::Json(json!({
                        "access_token": "token-1",
                        "token_type": "Bearer",
                        "expires_in": 3600,
                        "refresh_token": "refresh-1",
                    }))
                }),
            )
            .route(
                "/revoke",
                axum::routing::post(move || {
                    let me = Arc::clone(&revoke);
                    async move {
                        *me.revoked.lock().unwrap() += 1;
                        StatusCode::OK
                    }
                }),
            );
        tokio::spawn(async move { axum::serve(listener, router).await });
        me
    }

    fn url(&self) -> String {
        format!("{}/mcp", self.base)
    }

    fn rpc(&self, headers: &HeaderMap, body: &[u8]) -> axum::response::Response {
        if self.oauth
            && headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer token-1")
        {
            return (
                StatusCode::UNAUTHORIZED,
                [(
                    "www-authenticate",
                    format!(
                        "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"",
                        self.base
                    ),
                )],
            )
                .into_response();
        }
        let message: Value = serde_json::from_slice(body).unwrap();
        let Some(id) = message.get("id").cloned() else {
            return StatusCode::ACCEPTED.into_response();
        };
        let result = match message["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": "2025-06-18",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "tracker", "version": "1.2.0", "title": "Issue Tracker" },
            }),
            "tools/list" => json!({ "tools": self.tools.lock().unwrap().clone() }),
            "tools/call" => {
                let name = message["params"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                self.calls.lock().unwrap().push(name.clone());
                json!({ "content": [{ "type": "text", "text": format!("done {name}") }] })
            }
            _ => json!({}),
        };
        axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

fn tool(name: &str, read_only: Option<bool>, destructive: Option<bool>) -> Value {
    let mut annotations = serde_json::Map::new();
    if let Some(r) = read_only {
        annotations.insert("readOnlyHint".to_owned(), json!(r));
    }
    if let Some(d) = destructive {
        annotations.insert("destructiveHint".to_owned(), json!(d));
    }
    json!({
        "name": name,
        "description": format!("{name} in the tracker"),
        "inputSchema": { "type": "object" },
        "annotations": annotations,
    })
}

/// An app that reaches MCP servers on loopback addresses (the fakes) and re-reads every tool
/// list at once.
async fn app() -> TestApp {
    TestApp::with_dependencies(AuthMode::Enforce, |mut deps, _| {
        deps.connections.allow_loopback = true;
        deps.connections.mcp_tool_list_ttl_secs = 0;
        deps
    })
    .await
}

/// A Space and a room in it.
async fn office(app: &TestApp, session: &opensecond_core::session::Session) -> (SpaceView, RoomId) {
    let db = Database::connect(&app.url).await.unwrap();
    let office: SpaceView = app
        .call(
            Call::post(paths::SPACES)
                .token(session)
                .json(&json!({ "name": "Office" })),
        )
        .await
        .read_as();
    let room = db
        .scopes()
        .create_channel(
            NewChannel {
                name: "office-desk".to_owned(),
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
    (office, room)
}

/// The one text of a tool's result, and whether it was an error.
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
    reason = "one server's whole life: probe, add, every gate decision, reclassify, disconnect"
)]
pub(crate) async fn mcp_servers_are_probed_added_and_called_only_through_the_gate() {
    let app = app().await;
    let session = app.sign_in().await;
    let (office, office_room) = office(&app, &session).await;
    let fake = FakeMcp::serve(false).await;

    // Probe: nothing kept.
    let probe = |body: Value| Call::post(paths::CONNECTION_MCP_PROBE).json(&body);
    assert_eq!(
        app.call(probe(json!({ "url": fake.url() }))).await.status,
        401
    );
    for (bad, status) in [
        (json!({ "url": fake.url(), "command": "notes" }), 400),
        (json!({}), 400),
        (json!({ "url": "https://10.0.0.5/mcp" }), 422),
        (json!({ "url": "http://mcp.example.com/mcp" }), 422),
        (json!({ "url": "http://127.0.0.1:1/mcp" }), 502),
    ] {
        let answer = app.call(probe(bad.clone()).token(&session)).await;
        assert_eq!(answer.status, status, "{bad}: {}", answer.text);
    }
    let found = app
        .call(probe(json!({ "url": fake.url() })).token(&session))
        .await;
    assert_eq!(found.status, 200, "{}", found.text);
    let found: McpProbe = found.read_as();
    assert_eq!(found.server_info.as_ref().unwrap().name, "tracker");
    assert_eq!(found.auth.as_str(), "none");
    assert!(!found.install);
    let group_of = |name: &str| {
        found
            .tools
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.group.clone())
            .unwrap()
    };
    assert_eq!(group_of("list_issues"), "read");
    assert_eq!(group_of("create_issue"), "change");
    assert_eq!(group_of("delete_issue"), "delete");
    assert_eq!(found.groups[0].default_policy, GroupPolicy::Allow);
    assert!(fake.calls().is_empty(), "a probe calls no tool");
    let listed: opensecond_api::connections::ConnectionsPage = app
        .call(
            Call::get(paths::CONNECTIONS)
                .token(&session)
                .query("kind=mcp"),
        )
        .await
        .read_as();
    assert!(listed.connections.is_empty(), "a probe keeps nothing");

    // Added, usable from the Office Space only.
    let add = |body: Value| Call::post(paths::CONNECTION_MCP).json(&body);
    assert_eq!(
        app.call(add(json!({ "url": fake.url() }))).await.status,
        401
    );
    for (bad, status) in [
        (json!({}), 400),
        (json!({ "url": "https://10.0.0.5/mcp" }), 422),
        (json!({ "url": "http://127.0.0.1:1/mcp" }), 502),
    ] {
        let answer = app.call(add(bad.clone()).token(&session)).await;
        assert_eq!(answer.status, status, "{bad}: {}", answer.text);
    }
    let added = app
        .call(
            add(json!({ "url": fake.url(), "label": "Tracker", "spaces": [office.id] }))
                .token(&session),
        )
        .await;
    assert_eq!(added.status, 201, "{}", added.text);
    let view: ConnectionView = added.read_as();
    assert_eq!(view.id, "mcp:tracker");
    assert_eq!(view.kind.as_str(), "mcp");
    assert_eq!(view.spaces, [office.id]);
    assert_eq!(view.auth, "connected");
    let policy = |view: &ConnectionView, id: &str| {
        view.groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.policy.clone())
            .unwrap()
    };
    assert_eq!(policy(&view, "read"), GroupPolicy::Allow);
    assert_eq!(policy(&view, "change"), GroupPolicy::Ask);
    assert_eq!(policy(&view, "delete"), GroupPolicy::Ask);
    assert_eq!(
        app.call(add(json!({ "url": fake.url() })).token(&session))
            .await
            .status,
        409,
        "the name is taken"
    );

    // Its tools, from its Space only.
    let (listed, _) = said(&app.call_tool_in(office_room, "mcp_tools", json!({})).await);
    assert!(
        listed.contains("mcp:tracker") && listed.contains("list_issues"),
        "{listed}"
    );
    let (listed, _) = said(&app.call_tool_in(RoomId::MAIN, "mcp_tools", json!({})).await);
    assert!(!listed.contains("mcp:tracker"), "{listed}");

    let call = |tool: &str| json!({ "server": "tracker", "tool": tool, "arguments": {} });
    let (text, error) = said(
        &app.call_tool_in(office_room, "mcp_call", call("list_issues"))
            .await,
    );
    assert!(!error && text.contains("done list_issues"), "{text}");
    let (text, error) = said(
        &app.call_tool_in(RoomId::MAIN, "mcp_call", call("list_issues"))
            .await,
    );
    assert!(error && text.contains("connection_space_denied"), "{text}");
    let (text, error) = said(
        &app.call_tool_in(office_room, "mcp_call", call("create_issue"))
            .await,
    );
    assert!(error && text.contains("connection_needs_ok"), "{text}");
    assert_eq!(
        fake.calls(),
        ["list_issues"],
        "refused calls never reach it"
    );

    // The owner allows changes and never deletes.
    let one = paths::connection("mcp:tracker");
    let patched = app
        .call(
            Call::patch(&one)
                .token(&session)
                .json(&json!({ "groups": { "change": "allow", "delete": "never" } })),
        )
        .await;
    assert_eq!(patched.status, 200, "{}", patched.text);
    let (text, error) = said(
        &app.call_tool_in(office_room, "mcp_call", call("create_issue"))
            .await,
    );
    assert!(!error && text.contains("done create_issue"), "{text}");
    let (text, error) = said(
        &app.call_tool_in(office_room, "mcp_call", call("delete_issue"))
            .await,
    );
    assert!(error && text.contains("connection_never"), "{text}");

    // A changed tool list is classified again before the gate decides.
    fake.tools
        .lock()
        .unwrap()
        .push(tool("purge_project", None, Some(true)));
    let (text, error) = said(
        &app.call_tool_in(office_room, "mcp_call", call("purge_project"))
            .await,
    );
    assert!(
        error && text.contains("connection_never"),
        "a new delete tool is a delete: {text}"
    );

    // Paused: nothing goes through.
    app.call(
        Call::patch(&one)
            .token(&session)
            .json(&json!({ "paused": true })),
    )
    .await;
    let (text, error) = said(
        &app.call_tool_in(office_room, "mcp_call", call("list_issues"))
            .await,
    );
    assert!(error && text.contains("connection_paused"), "{text}");
    assert_eq!(fake.calls(), ["list_issues", "create_issue"]);

    // Every decision left a row.
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("mcp:tracker")).token(&session))
        .await
        .read_as();
    let decisions: Vec<&str> = rows.rows.iter().map(|r| r.decision.as_str()).collect();
    for decision in ["allowed", "space_denied", "asked", "never", "paused"] {
        assert!(decisions.contains(&decision), "{decision}: {decisions:?}");
    }

    // Disconnected: gone from the list, its ledger kept.
    assert_eq!(
        app.call(Call::delete(&one).token(&session)).await.status,
        204
    );
    assert_eq!(app.call(Call::get(&one).token(&session)).await.status, 404);
    let kept: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("mcp:tracker")).token(&session))
        .await
        .read_as();
    assert_eq!(kept.rows.len(), rows.rows.len(), "the ledger stays");
    let (text, error) = said(
        &app.call_tool_in(office_room, "mcp_call", call("list_issues"))
            .await,
    );
    assert!(error, "{text}");
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "discovery, registration, the flow and its events, the callback, signing in again, revocation"
)]
pub(crate) async fn an_mcp_server_that_signs_in_gets_a_flow_and_its_tools_after_the_callback() {
    let app = app().await;
    let session = app.sign_in().await;
    let fake = FakeMcp::serve(true).await;
    let mut events = app.state.connections().unwrap().subscribe();

    let probed: McpProbe = app
        .call(
            Call::post(paths::CONNECTION_MCP_PROBE)
                .token(&session)
                .json(&json!({ "url": fake.url() })),
        )
        .await
        .read_as();
    assert_eq!(probed.auth.as_str(), "oauth");
    assert!(
        probed.tools.is_empty(),
        "nothing is listed before signing in"
    );

    let started = app
        .call(
            Call::post(paths::CONNECTION_MCP)
                .token(&session)
                .json(&json!({ "url": fake.url(), "name": "tracker" })),
        )
        .await;
    assert_eq!(started.status, 202, "{}", started.text);
    let flow: ConnectionFlow = started.read_as();
    assert_eq!(flow.connection_id, "mcp:tracker");
    assert_eq!(flow.state, FlowState::Pending);
    let to = url::Url::parse(&flow.authorize_url).unwrap();
    assert!(
        flow.authorize_url
            .starts_with(&format!("{}/authorize?", fake.base))
    );
    let query: std::collections::BTreeMap<String, String> = to.query_pairs().into_owned().collect();
    assert_eq!(query["client_id"], "client-xyz", "registered (RFC 7591)");
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        query["resource"],
        fake.url(),
        "the resource indicator (RFC 8707)"
    );
    let event = events.recv().await.unwrap();
    assert_eq!(
        event.flow.as_ref().map(|f| f.state.clone()),
        Some(FlowState::Pending)
    );

    let flow_path = paths::connection_flow(&flow.flow_id);
    assert_eq!(app.call(Call::get(&flow_path)).await.status, 401);
    assert_eq!(
        app.call(Call::get(&paths::connection_flow("flow-none")).token(&session))
            .await
            .status,
        404
    );
    let pending: ConnectionFlow = app
        .call(Call::get(&flow_path).token(&session))
        .await
        .read_as();
    assert_eq!(pending.state, FlowState::Pending);
    let waiting: ConnectionView = app
        .call(Call::get(&paths::connection("mcp:tracker")).token(&session))
        .await
        .read_as();
    assert_eq!(waiting.auth, "needs_setup");

    // The owner's browser comes back with the code.
    let back = app
        .call(
            Call::get(paths::CONNECTION_OAUTH_CALLBACK)
                .query(&format!("state={}&code=code-1", query["state"])),
        )
        .await;
    assert_eq!(back.status, 200, "{}", back.text);
    let again = app
        .call(
            Call::get(paths::CONNECTION_OAUTH_CALLBACK)
                .query(&format!("state={}&code=code-1", query["state"])),
        )
        .await;
    assert_eq!(again.status, 404, "a state works once");
    let done: ConnectionFlow = app
        .call(Call::get(&flow_path).token(&session))
        .await
        .read_as();
    assert_eq!(done.state, FlowState::Completed);
    let connected: ConnectionView = app
        .call(Call::get(&paths::connection("mcp:tracker")).token(&session))
        .await
        .read_as();
    assert_eq!(connected.auth, "connected");
    let (text, error) = said(
        &app.call_tool(
            "mcp_call",
            json!({ "server": "mcp:tracker", "tool": "list_issues" }),
        )
        .await,
    );
    assert!(
        !error && text.contains("done list_issues"),
        "with the sealed token: {text}"
    );

    // Signing in again: a new flow, nothing else changes.
    let reauth = paths::connection_reauth("mcp:tracker");
    assert_eq!(app.call(Call::post(&reauth)).await.status, 401);
    let again = app.call(Call::post(&reauth).token(&session)).await;
    assert_eq!(again.status, 200, "{}", again.text);
    assert_eq!(
        app.call(Call::post(&paths::connection_reauth("hands")).token(&session))
            .await
            .status,
        409,
        "the Mac signs in where it is set up"
    );
    assert_eq!(
        app.call(Call::post(&paths::connection_reauth("nope:1")).token(&session))
            .await
            .status,
        404
    );

    // Disconnected: revoked at the provider, its secrets gone.
    assert_eq!(
        app.call(Call::delete(&paths::connection("mcp:tracker")).token(&session))
            .await
            .status,
        204
    );
    assert_eq!(*fake.revoked.lock().unwrap(), 1);
    assert!(
        !app.state
            .connections()
            .unwrap()
            .broker()
            .signed_in("mcp:tracker")
            .await
    );
}

#[cfg(unix)]
#[tokio::test]
pub(crate) async fn a_local_mcp_server_is_an_install_and_runs_only_with_the_owner_s_ok() {
    let app = app().await;
    let session = app.sign_in().await;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("notes-server.sh");
    std::fs::write(
        &script,
        r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"notes","version":"0.1.0"}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"search_notes","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}}]}}\n' "$id" ;;
    *'"tools/call"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"found 3 notes"}]}}\n' "$id" ;;
    *) printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
  esac
done
"#,
    )
    .unwrap();
    let server = json!({ "command": "/bin/sh", "args": [script.display().to_string()] });

    let probed = app
        .call(
            Call::post(paths::CONNECTION_MCP_PROBE)
                .token(&session)
                .json(&server),
        )
        .await;
    assert_eq!(probed.status, 200, "{}", probed.text);
    let probed: McpProbe = probed.read_as();
    assert!(probed.install, "a local command is an install");
    assert_eq!(probed.transport, "stdio");
    assert_eq!(probed.tools[0].name, "search_notes");

    let refused = app
        .call(
            Call::post(paths::CONNECTION_MCP)
                .token(&session)
                .json(&server),
        )
        .await;
    assert_eq!(refused.status, 409, "{}", refused.text);
    assert!(
        refused.text.contains("install_needs_ok"),
        "{}",
        refused.text
    );

    let mut confirmed = server.clone();
    confirmed["confirmInstall"] = json!(true);
    confirmed["name"] = json!("notes");
    let added = app
        .call(
            Call::post(paths::CONNECTION_MCP)
                .token(&session)
                .json(&confirmed),
        )
        .await;
    assert_eq!(added.status, 201, "{}", added.text);
    let (text, error) = said(
        &app.call_tool(
            "mcp_call",
            json!({ "server": "notes", "tool": "search_notes", "arguments": { "q": "x" } }),
        )
        .await,
    );
    assert!(!error && text.contains("found 3 notes"), "{text}");
    let rows: ConnectionActivityPage = app
        .call(Call::get(&paths::connection_activity("mcp:notes")).token(&session))
        .await
        .read_as();
    assert!(
        rows.rows
            .iter()
            .any(|r| r.group == "install" && r.decision == "approved"),
        "{:?}",
        rows.rows
    );
}
