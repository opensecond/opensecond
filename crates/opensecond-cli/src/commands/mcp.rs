//! `opensecond mcp`: newline-delimited JSON-RPC 2.0 stdio bridge to `POST /mcp/external`.
//!
//! Lets any stdio-based MCP client (T3 Code, Claude Code, Codex, Cursor, Zed, Antigravity)
//! talk to an OpenSecond server's inbound MCP gateway without manually managing HTTP headers.

use std::io::{BufRead, BufReader, Write};

use serde_json::{Value, json};

use crate::args::{Global, McpArgs};
use crate::connect::Connector;
use crate::exit::{CliError, Exit};
use crate::hut::Hut;

const READONLY_BLOCKED_TOOLS: &[&str] = &[
    "memory_remember",
    "memory_forget",
    "add_event",
    "add_reminder",
    "mcp_call",
    "jobq_submit",
    "jobq_cancel",
];

/// Runs the stdio JSON-RPC bridge targeting `<server>/mcp/external`.
pub(crate) fn run(
    connector: &Connector,
    global: &Global,
    args: &McpArgs,
) -> Result<Exit, CliError> {
    let config = connector.config()?;
    let server = Connector::server(global, &config)?;
    let token = args
        .token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            CliError::usage("An inbound MCP bearer token is required.")
                .with_fix("Pass `--token <TOKEN>` or set `OPENSECOND_INBOUND_TOKEN` (create one in Connections -> Inbound Clients).")
        })?;
    let kept = connector.kept_for(&server, &config);
    let hut = connector.look(&server, kept)?;

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    bridge_io(&*hut, token, args, &mut reader, &mut writer)?;
    Ok(Exit::Ok)
}

/// Processes newline-delimited JSON-RPC 2.0 lines from `reader` and writes answers to `writer`.
pub(crate) fn bridge_io(
    hut: &dyn Hut,
    token: &str,
    args: &McpArgs,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
) -> Result<(), CliError> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|err| CliError::failed(format!("reading stdin: {err}")))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut payload: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Invalid JSON: {err}") }
                });
                write_json_line(writer, &reply)?;
                continue;
            }
        };

        if let Some(reply) = intercept_and_rewrite(&mut payload, args) {
            write_json_line(writer, &reply)?;
            continue;
        }

        let body = serde_json::to_vec(&payload)
            .map_err(|err| CliError::failed(format!("encoding JSON-RPC message: {err}")))?;
        match hut.mcp_external(token, &body) {
            Ok(resp) => {
                if resp.status == 202 || resp.body.is_empty() {
                    continue;
                }
                if resp.status == 401 || resp.status == 403 {
                    let id = payload.get("id").cloned().unwrap_or(Value::Null);
                    let detail = String::from_utf8_lossy(&resp.body);
                    let err_reply = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32001,
                            "message": format!("HTTP {} from /mcp/external: {}", resp.status, detail.trim())
                        }
                    });
                    write_json_line(writer, &err_reply)?;
                    continue;
                }
                // Compact to single line so stdio framing is strictly newline-delimited.
                if let Ok(parsed) = serde_json::from_slice::<Value>(&resp.body) {
                    write_json_line(writer, &parsed)?;
                } else {
                    let raw = String::from_utf8_lossy(&resp.body);
                    writeln!(writer, "{}", raw.replace(['\r', '\n'], " "))
                        .and_then(|()| writer.flush())
                        .map_err(|err| CliError::failed(format!("writing stdout: {err}")))?;
                }
            }
            Err(err) => {
                let id = payload.get("id").cloned().unwrap_or(Value::Null);
                if payload.get("id").is_some() {
                    let err_reply = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32000,
                            "message": format!("Failed to reach {}: {err}", hut.address())
                        }
                    });
                    write_json_line(writer, &err_reply)?;
                } else {
                    writeln!(
                        std::io::stderr(),
                        "opensecond mcp: notification delivery failed: {err}"
                    )
                    .ok();
                }
            }
        }
    }
    Ok(())
}

/// Applies local `--readonly`, `--space`, and `--all-spaces` defaults to outbound `tools/call`
/// JSON-RPC payloads. Returns `Some(reply)` when the call is refused locally.
fn intercept_and_rewrite(payload: &mut Value, args: &McpArgs) -> Option<Value> {
    if payload.get("method").and_then(Value::as_str) != Some("tools/call") {
        return None;
    }
    let id = payload.get("id").cloned().unwrap_or(Value::Null);
    let tool_name = payload
        .pointer("/params/name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    if args.readonly && READONLY_BLOCKED_TOOLS.contains(&tool_name.as_str()) {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{
                    "type": "text",
                    "text": format!("readonly_refused: tool '{tool_name}' is blocked by --readonly")
                }],
                "isError": true
            }
        }));
    }

    let params = payload.get_mut("params")?.as_object_mut()?;
    let tool_args = params
        .entry("arguments")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Some(map) = tool_args.as_object_mut() {
        if let Some(default_space) = args.space
            && !map.contains_key("space")
        {
            map.insert("space".to_owned(), json!(default_space));
        }
        if args.all_spaces
            && matches!(tool_name.as_str(), "memory_recall" | "memory_profile")
            && !map.contains_key("allSpaces")
            && !map.contains_key("all_spaces")
            && !map.contains_key("spaces")
        {
            map.insert("allSpaces".to_owned(), json!(true));
        }
    }
    None
}

fn write_json_line(writer: &mut impl Write, value: &Value) -> Result<(), CliError> {
    let encoded = serde_json::to_string(value)
        .map_err(|err| CliError::failed(format!("encoding JSON-RPC reply: {err}")))?;
    writeln!(writer, "{encoded}")
        .and_then(|()| writer.flush())
        .map_err(|err| CliError::failed(format!("writing stdout: {err}")))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::commands::fake::FakeHut;

    #[test]
    fn mcp_bridge_injects_defaults_and_enforces_readonly() {
        let fake = FakeHut::signed_in();
        let args = McpArgs {
            token: Some("osmcp_test".to_owned()),
            space: Some(2),
            all_spaces: true,
            readonly: true,
        };
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"memory_recall\",\"arguments\":{\"q\":\"deploy\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"memory_remember\",\"arguments\":{\"category\":\"work\",\"title\":\"T\",\"text\":\"x\"}}}\n"
        );
        let mut reader = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        bridge_io(&fake, "osmcp_test", &args, &mut reader, &mut out).unwrap();

        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[0]["result"]["isError"], false);
        assert_eq!(lines[1]["id"], 2);
        assert_eq!(lines[1]["result"]["isError"], true);
        assert!(
            lines[1]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("readonly_refused")
        );

        let recorded = &fake.inner().mcp_requests;
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, "osmcp_test");
        let forwarded: Value = serde_json::from_str(&recorded[0].1).unwrap();
        assert_eq!(forwarded["params"]["arguments"]["space"], 2);
        assert_eq!(forwarded["params"]["arguments"]["allSpaces"], true);
    }
}
