//! The MCP endpoints' wire values: their paths, the server's name in the `initialize` answer, and
//! the tool names agents' prompts carry.

/// The server's name in the MCP `initialize` answer, which agent configurations name the
/// server by.
pub const SERVER_NAME: &str = "opensecond";

/// The path of the MCP endpoint a room's agent session calls, with the room's token.
pub const ROOM_PATH: &str = "/mcp/opensecond";

/// [`ROOM_PATH`] and its pre-rename alias: the server serves both.
pub const ROOM_PATHS: crate::wire::Renamed = [ROOM_PATH, "/mcp/emberhut"];

/// The path of the MCP endpoint the runners' sessions call with the token the server lists for
/// them in the runners' shared MCP list: the task itself, its plan, its notes, its ask and its
/// end, nothing else.
pub const RUNNER_PATH: &str = "/mcp/runner";

/// The path of the MCP endpoint a room's session on a hut calls (ADR 0038), with the token made
/// for that room on that hut: the room's tools, in that room only.
pub const HUT_PATH: &str = "/mcp/hut";

/// The environment variable a runner sets to a room session's token in its agent's
/// environment, never on its command line or in a file it writes.
pub const TOKEN_VAR: &str = "OPENSECOND_MCP_TOKEN";

/// The `Authorization` value the server lists for a room session's MCP entry: [`TOKEN_VAR`],
/// which the agent fills in when it reads its MCP configuration.
pub const TOKEN_HEADER_VALUE: &str = "Bearer ${OPENSECOND_MCP_TOKEN}";

/// The request header a runner session sends with its calls to the server's MCP endpoints: its
/// own session id, so the server knows which session (and so which task) a call is from. Runner
/// sessions share one token; without the header a call names no session.
pub const SESSION_HEADER: &str = "x-opensecond-session";

/// [`SESSION_HEADER`] and its pre-rename spelling accepted inbound.
pub const SESSION_HEADERS: crate::wire::Renamed = [SESSION_HEADER, "x-emberhut-session"];

/// The request header naming the caller's Thread room id (`thread-<id>` or `<id>`), so Thread and
/// plan tools default to the caller's own Thread.
pub const THREAD_HEADER: &str = "x-opensecond-thread";

/// [`THREAD_HEADER`] and its pre-rename spelling accepted inbound.
pub const THREAD_HEADERS: crate::wire::Renamed = [THREAD_HEADER, "x-emberhut-thread"];

/// The environment variable a runner sets to each session's id in the session's agent CLI.
pub const SESSION_VAR: &str = "OPENSECOND_SESSION";

/// The value the server lists for [`SESSION_HEADER`] in the runners' shared MCP list:
/// [`SESSION_VAR`], which the agent CLI fills in when it reads its MCP configuration. A value
/// still in this form (the variable unset) names no session.
pub const SESSION_HEADER_VALUE: &str = "${OPENSECOND_SESSION}";

/// The name of the assistant's tool for the account it runs on, which agents' prompts name.
pub const ACCOUNT_TOOL: &str = "assistant_account";
