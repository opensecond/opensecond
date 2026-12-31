//! `opensecond memory`: query and update Space-scoped memory from the terminal or scripts.
//!
//! Calls `/mcp/external` when an inbound bearer token (`--token` / `OPENSECOND_INBOUND_TOKEN`)
//! is supplied; `opensecond memory facts` also works with a regular signed-in device session.

use serde_json::{Value, json};

use super::said;
use crate::args::{Global, MemoryArgs, MemoryCommand};
use crate::connect::Connector;
use crate::exit::{CliError, Exit};
use crate::hut::Hut;
use crate::output::Out;

/// Executes `opensecond memory <subcommand>`.
pub(crate) fn run(
    connector: &Connector,
    global: &Global,
    args: &MemoryArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let token = args
        .token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());

    // `opensecond memory facts` works with a signed-in device session when no inbound token is set.
    if token.is_none()
        && let MemoryCommand::Facts(facts_args) = &args.command
    {
        let hut = connector.signed_in(global)?;
        let page = hut.facts().map_err(said(&*hut))?;
        let mut facts = page.facts;
        if let Some(cat) = facts_args.category.as_deref() {
            facts.retain(|f| f.category.as_str().eq_ignore_ascii_case(cat));
        }
        if out.json() {
            out.value(&json!({ "facts": facts }))?;
        } else if facts.is_empty() {
            out.line("No matching facts.")?;
        } else {
            for f in &facts {
                out.line(&format!(
                    "[{}] {} — {}",
                    f.category.as_str(),
                    f.title,
                    f.text
                ))?;
            }
        }
        return Ok(Exit::Ok);
    }

    let token = token.ok_or_else(|| {
        CliError::usage("An inbound MCP bearer token is required for this memory command.")
            .with_fix("Pass `--token <TOKEN>` or set `OPENSECOND_INBOUND_TOKEN` (from Connections -> Inbound Clients).")
    })?;
    let config = connector.config()?;
    let server = Connector::server(global, &config)?;
    let kept = connector.kept_for(&server, &config);
    let hut = connector.look(&server, kept)?;
    run_with_hut(&*hut, token, args, out)
}

/// Runs a memory subcommand over `POST /mcp/external` against `hut`.
#[expect(
    clippy::too_many_lines,
    reason = "dispatches all five memory subcommands and renders their human/JSON replies in one place"
)]
pub(crate) fn run_with_hut(
    hut: &dyn Hut,
    token: &str,
    args: &MemoryArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let (tool_name, mut tool_args) = match &args.command {
        MemoryCommand::Profile(p) => {
            let mut m = serde_json::Map::new();
            if let Some(project) = &p.project {
                m.insert("project".to_owned(), json!(project));
            }
            if p.all_spaces {
                m.insert("allSpaces".to_owned(), json!(true));
            }
            ("memory_profile", Value::Object(m))
        }
        MemoryCommand::Recall(r) => {
            let mut m = serde_json::Map::new();
            m.insert("q".to_owned(), json!(r.query));
            m.insert("limit".to_owned(), json!(r.limit));
            if let Some(src) = &r.source {
                m.insert("source".to_owned(), json!(src));
            }
            if let Some(since) = &r.since {
                m.insert("since".to_owned(), json!(since));
            }
            if let Some(until) = &r.until {
                m.insert("until".to_owned(), json!(until));
            }
            if r.all_spaces {
                m.insert("allSpaces".to_owned(), json!(true));
            }
            ("memory_recall", Value::Object(m))
        }
        MemoryCommand::Remember(r) => {
            let mut m = serde_json::Map::new();
            m.insert("category".to_owned(), json!(r.category));
            m.insert("title".to_owned(), json!(r.title));
            m.insert("text".to_owned(), json!(r.text));
            if let Some(project) = &r.project {
                m.insert("project".to_owned(), json!(project));
            }
            if let Some(source) = &r.source {
                m.insert("source".to_owned(), json!(source));
            }
            ("memory_remember", Value::Object(m))
        }
        MemoryCommand::Facts(f) => {
            let mut m = serde_json::Map::new();
            if let Some(cat) = &f.category {
                m.insert("category".to_owned(), json!(cat));
            }
            ("memory_facts", Value::Object(m))
        }
        MemoryCommand::Forget(f) => ("memory_forget", json!({ "id": f.id })),
    };

    if let Some(space) = args.space
        && let Some(map) = tool_args.as_object_mut()
    {
        map.insert("space".to_owned(), json!(space));
    }

    let rpc = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": tool_args,
        }
    });
    let body = serde_json::to_vec(&rpc)
        .map_err(|err| CliError::failed(format!("encoding MCP request: {err}")))?;
    let reply = hut.mcp_external(token, &body).map_err(said(hut))?;
    if reply.status == 401 || reply.status == 403 {
        return Err(CliError::failed(format!(
            "Inbound MCP gateway rejected the token (HTTP {}).",
            reply.status
        )));
    }
    let parsed: Value = serde_json::from_slice(&reply.body)
        .map_err(|err| CliError::failed(format!("decoding MCP response: {err}")))?;
    if let Some(err) = parsed.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("MCP error");
        return Err(CliError::failed(msg.to_owned()));
    }
    let is_error = parsed
        .pointer("/result/isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let text = parsed
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or("");
    if is_error {
        return Err(CliError::failed(text.to_owned()));
    }

    let payload: Value = serde_json::from_str(text).unwrap_or_else(|_| json!({ "text": text }));
    if out.json() {
        out.value(&payload)?;
        return Ok(Exit::Ok);
    }

    match &args.command {
        MemoryCommand::Profile(_) => {
            let body_text = payload
                .get("profile")
                .and_then(Value::as_str)
                .unwrap_or(text);
            out.line(body_text)?;
        }
        MemoryCommand::Recall(_) => {
            let rendered = payload
                .get("rendered")
                .and_then(Value::as_str)
                .unwrap_or("");
            if rendered.trim().is_empty() {
                out.line("No matching memories.")?;
            } else {
                out.line(rendered)?;
            }
        }
        MemoryCommand::Remember(_) => {
            let id = payload.get("id").and_then(Value::as_str).unwrap_or("-");
            let space = payload.get("space").and_then(Value::as_i64).unwrap_or(1);
            out.line(&format!("Saved fact {id} in Space {space}."))?;
        }
        MemoryCommand::Facts(_) => {
            if let Some(arr) = payload.get("facts").and_then(Value::as_array) {
                if arr.is_empty() {
                    out.line("No matching facts.")?;
                } else {
                    for f in arr {
                        let cat = f.get("category").and_then(Value::as_str).unwrap_or("-");
                        let title = f.get("title").and_then(Value::as_str).unwrap_or("-");
                        let body = f.get("text").and_then(Value::as_str).unwrap_or("");
                        out.line(&format!("[{cat}] {title} — {body}"))?;
                    }
                }
            } else {
                out.line(text)?;
            }
        }
        MemoryCommand::Forget(_) => {
            let id = payload
                .get("forgotten")
                .and_then(Value::as_str)
                .unwrap_or("-");
            out.line(&format!("Forgot fact {id}."))?;
        }
    }
    Ok(Exit::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::MemoryRecallArgs;
    use crate::commands::fake::FakeHut;
    use crate::output::tests::captured;

    #[test]
    fn memory_recall_forwards_all_spaces_and_query_to_mcp_external() {
        let fake = FakeHut::signed_in();
        let (mut out, stdout, _) = captured(true);
        let args = MemoryArgs {
            token: Some("osmcp_test".to_owned()),
            space: Some(1),
            command: MemoryCommand::Recall(MemoryRecallArgs {
                query: "deployment gateway".to_owned(),
                limit: 5,
                source: None,
                since: None,
                until: None,
                all_spaces: true,
            }),
        };
        run_with_hut(&fake, "osmcp_test", &args, &mut out).unwrap();
        let parsed_out: Value = serde_json::from_str(stdout.text().trim()).unwrap();
        assert_eq!(parsed_out["ok"], true);
        let reqs = &fake.inner().mcp_requests;
        assert_eq!(reqs.len(), 1);
        let body: Value = serde_json::from_str(&reqs[0].1).unwrap();
        assert_eq!(body["params"]["name"], "memory_recall");
        assert_eq!(body["params"]["arguments"]["q"], "deployment gateway");
        assert_eq!(body["params"]["arguments"]["allSpaces"], true);
    }
}
