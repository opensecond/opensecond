//! `opensecond setup <client>`: ready-to-paste MCP configuration snippets connecting coding
//! agents (T3 Code, Claude Code, Codex, Cursor, Antigravity, Zed) to an OpenSecond server.

use std::io::Write as _;

use serde_json::{Value, json};

use crate::args::{Global, SetupArgs, SetupClient};
use crate::connect::Connector;
use crate::exit::{CliError, Exit};
use crate::output::Out;

/// Renders a ready-to-paste MCP snippet for `args.client`.
pub(crate) fn run(
    connector: &Connector,
    global: &Global,
    args: &SetupArgs,
    out: &mut Out,
) -> Result<Exit, CliError> {
    let config = connector.config().unwrap_or_default();
    let server = global.server.clone().or(config.server).map_or_else(
        || "http://127.0.0.1:8787".to_owned(),
        |s| s.trim_end_matches('/').to_owned(),
    );

    let (snippet, hint) = render_snippet(args, &server);
    out.line(&snippet)?;
    writeln!(std::io::stderr(), "{hint}").ok();
    Ok(Exit::Ok)
}

fn build_stdio_args(args: &SetupArgs, server: &str) -> Vec<String> {
    let mut out = vec!["--server".to_owned(), server.to_owned(), "mcp".to_owned()];
    if let Some(space) = args.space {
        out.push("--space".to_owned());
        out.push(space.to_string());
    }
    if args.all_spaces {
        out.push("--all-spaces".to_owned());
    }
    if args.readonly {
        out.push("--readonly".to_owned());
    }
    out
}

#[expect(
    clippy::too_many_lines,
    reason = "renders config snippets for all six supported MCP clients"
)]
fn render_snippet(args: &SetupArgs, server: &str) -> (String, String) {
    let binary = if args.binary.trim().is_empty() {
        "opensecond"
    } else {
        args.binary.trim()
    };
    let http_url = format!("{server}/mcp/external");
    let stdio_args = build_stdio_args(args, server);

    match args.client {
        SetupClient::T3code => {
            let entry = if args.http {
                json!({
                    "url": http_url,
                    "headers": { "Authorization": "Bearer ${OPENSECOND_INBOUND_TOKEN}" }
                })
            } else {
                json!({
                    "command": binary,
                    "args": stdio_args,
                    "env": { "OPENSECOND_INBOUND_TOKEN": "${OPENSECOND_INBOUND_TOKEN}" }
                })
            };
            let doc = json!({ "mcpServers": { "opensecond": entry } });
            (
                pretty(&doc),
                "Register in T3 Code via `t3_mcp_server_update` (environment-wide for all projects) or ~/.t3/userdata/settings.json.".to_owned(),
            )
        }
        SetupClient::Claude => {
            let entry = if args.http {
                json!({
                    "type": "http",
                    "url": http_url,
                    "headers": { "Authorization": "Bearer ${OPENSECOND_INBOUND_TOKEN}" }
                })
            } else {
                json!({
                    "type": "stdio",
                    "command": binary,
                    "args": stdio_args,
                    "env": { "OPENSECOND_INBOUND_TOKEN": "${OPENSECOND_INBOUND_TOKEN}" }
                })
            };
            let doc = json!({ "mcpServers": { "opensecond": entry } });
            (
                pretty(&doc),
                "Paste into .mcp.json or ~/.claude.json under \"mcpServers\".".to_owned(),
            )
        }
        SetupClient::Cursor => {
            let entry = if args.http {
                json!({
                    "url": http_url,
                    "headers": { "Authorization": "Bearer ${OPENSECOND_INBOUND_TOKEN}" }
                })
            } else {
                json!({ "command": binary, "args": stdio_args })
            };
            let doc = json!({ "mcpServers": { "opensecond": entry } });
            (
                pretty(&doc),
                "Paste into .cursor/mcp.json or ~/.cursor/mcp.json.".to_owned(),
            )
        }
        SetupClient::Agy => {
            let entry = if args.http {
                json!({
                    "serverUrl": http_url,
                    "headers": { "Authorization": "Bearer ${OPENSECOND_INBOUND_TOKEN}" }
                })
            } else {
                json!({ "command": binary, "args": stdio_args })
            };
            let doc = json!({ "mcpServers": { "opensecond": entry } });
            (
                pretty(&doc),
                "Paste into ~/.gemini/antigravity/mcp_config.json.".to_owned(),
            )
        }
        SetupClient::Zed => {
            let entry = if args.http {
                json!({
                    "url": http_url,
                    "headers": { "Authorization": "Bearer ${OPENSECOND_INBOUND_TOKEN}" }
                })
            } else {
                json!({ "command": { "path": binary, "args": stdio_args } })
            };
            let doc = json!({ "context_servers": { "opensecond": entry } });
            (
                pretty(&doc),
                "Paste into ~/.config/zed/settings.json under \"context_servers\".".to_owned(),
            )
        }
        SetupClient::Codex => {
            let snippet = if args.http {
                format!(
                    "[mcp_servers.opensecond]\nurl = \"{}\"\nbearer_token_env_var = \"OPENSECOND_INBOUND_TOKEN\"\n",
                    escape_toml(&http_url)
                )
            } else {
                let quoted: Vec<String> = stdio_args
                    .iter()
                    .map(|a| format!("\"{}\"", escape_toml(a)))
                    .collect();
                format!(
                    "[mcp_servers.opensecond]\ncommand = \"{}\"\nargs = [{}]\n",
                    escape_toml(binary),
                    quoted.join(", ")
                )
            };
            (snippet, "Paste into ~/.codex/config.toml.".to_owned())
        }
    }
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

fn escape_toml(input: &str) -> String {
    input.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_renders_valid_snippets_for_all_clients() {
        for client in [
            SetupClient::T3code,
            SetupClient::Claude,
            SetupClient::Cursor,
            SetupClient::Agy,
            SetupClient::Zed,
        ] {
            let args = SetupArgs {
                client,
                binary: "opensecond".to_owned(),
                space: Some(1),
                all_spaces: true,
                readonly: false,
                http: false,
            };
            let (snippet, _) = render_snippet(&args, "https://hut.example.com");
            let parsed: Value = serde_json::from_str(&snippet).unwrap();
            assert!(parsed.is_object());
            assert!(snippet.contains("--all-spaces"));
        }

        let codex = render_snippet(
            &SetupArgs {
                client: SetupClient::Codex,
                binary: "opensecond".to_owned(),
                space: None,
                all_spaces: true,
                readonly: true,
                http: true,
            },
            "https://hut.example.com",
        );
        assert!(codex.0.contains("https://hut.example.com/mcp/external"));
        assert!(codex.0.contains("OPENSECOND_INBOUND_TOKEN"));
    }
}
