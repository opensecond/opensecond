//! What a working assistant is doing, in plain words: the status line the apps show under its
//! name while a turn runs ([`opensecond_api::live::Live::doing`]).
//!
//! Both engines read their agent's events into the same few labels, so a room reads alike on
//! any model:
//!
//! - **A tool call** is said by [`tool_label`]: the agent's own one-line summary of the call when
//!   it gives one (`toolSummary`, which ACP agents add to every call's input), else words made
//!   from the tool and its input (the agent CLI's `Bash`, `Read`, ...; an ACP agent's
//!   `run_command`, `read_file`, ...; the server's own MCP tools), else the agent's title for the
//!   call when it is more than the tool's name, else the tool's name in words.
//! - **Thinking** (a reasoning block, or the gap after a tool call ends and before the next step)
//!   is [`THINKING`], or the heading of the thought when it opens with one ([`thought_heading`]):
//!   never the reasoning itself.
//! - **Compaction** is [`COMPACTING`].
//!
//! [`Activity`] keeps a turn's calls in flight and its trail of steps, and says them on its
//! room's live value as they start and end.

mod activity;
pub(crate) mod detail;
pub(crate) mod groups;
pub(crate) mod plan;

use opensecond_api::live::LiveStepKind;
use serde_json::Value;

pub use activity::Activity;
pub(crate) use activity::{RecordedTrace, subagent_meta};

/// The status line while the assistant reasons between steps.
pub const THINKING: &str = "Thinking…";

/// The status line while the agent compacts (summarises) its conversation to make room.
pub const COMPACTING: &str = "Compacting context…";

/// Characters of a status line at most.
const LINE_LENGTH: usize = 90;
/// Characters of a command, query or name inside a status line at most.
const PART_LENGTH: usize = 70;
/// Characters of a thought's heading at most; a longer bold run is prose, not a heading.
const HEADING_LENGTH: usize = 60;

/// What a call to tool `name` with `input` is doing, in one plain line. `title` is the agent's
/// own title for the call (ACP's `title`), used only when nothing better says it.
///
/// `name` may carry an MCP prefix: the agent CLI's `mcp__<server>__<tool>`, or an ACP agent's
/// `mcp_<server>_<tool>` for the server's own tools.
#[must_use]
pub fn tool_label(name: &str, input: &Value, title: Option<&str>) -> String {
    let raw = raw_tool_label(name, input, title);
    opensecond_core::trace::mask_trace_text(&raw)
}

fn raw_tool_label(name: &str, input: &Value, title: Option<&str>) -> String {
    if let Some(summary) = text(input, &["toolSummary"]) {
        return status_line(summary);
    }
    // A call can come before its name does, titled `Run <name>`.
    let name = if name.trim().is_empty() {
        title
            .map(generic_name)
            .filter(|name| is_name(name))
            .unwrap_or_default()
    } else {
        name
    };
    let tool = bare_name(name);
    if let Some(said) = builtin(tool, input).or_else(|| server_tool(tool, input)) {
        return status_line(&said);
    }
    if let Some(title) = title.filter(|title| telling_title(title, name, tool)) {
        return status_line(title);
    }
    let words = status_line(&tool.replace('_', " "));
    if words.is_empty() {
        "Using a tool".to_owned()
    } else {
        words
    }
}

/// What kind of step a call to tool `name` is: a helper agent, or a tool call.
#[must_use]
pub fn tool_kind(name: &str) -> LiveStepKind {
    match bare_name(name) {
        "Agent" | "Task" | "invoke_subagent" | "browser_subagent" => LiveStepKind::Subagent,
        _ => LiveStepKind::Tool,
    }
}

/// The heading a thought opens with (`**Planning the change**`), when it has one: a short bold
/// first line, without its stars.
#[must_use]
pub fn thought_heading(thought: &str) -> Option<String> {
    let first = thought.trim_start().lines().next()?.trim();
    let inner = first.strip_prefix("**")?.strip_suffix("**")?.trim();
    let fits = !inner.is_empty()
        && inner.chars().count() <= HEADING_LENGTH
        && !inner.contains("**")
        && !inner.ends_with(['.', ':']);
    fits.then(|| status_line(inner))
}

/// `name` without an MCP prefix: `mcp__opensecond__tasks` and `mcp_opensecond_tasks` are `tasks`.
pub(crate) fn bare_name(name: &str) -> &str {
    if let Some(rest) = name.strip_prefix("mcp__") {
        return rest.split_once("__").map_or(rest, |(_, tool)| tool);
    }
    let server = opensecond_api::mcp::SERVER_NAME;
    name.strip_prefix("mcp_")
        .and_then(|rest| rest.strip_prefix(server))
        .and_then(|rest| rest.strip_prefix('_'))
        .unwrap_or(name)
}

/// The agent CLI's tools and an ACP agent's built-in ones.
fn builtin(tool: &str, input: &Value) -> Option<String> {
    let path = || base(text(input, PATH_KEYS).unwrap_or_default());
    let said = match tool {
        "Bash" => format!(
            "Running: {}",
            part(text(input, &["description", "command"]).unwrap_or_default())
        ),
        "run_command" => format!(
            "Running: {}",
            part(text(input, &["CommandLine", "command"]).unwrap_or_default())
        ),
        "BashOutput" | "TaskOutput" | "command_status" | "read_terminal" => {
            "Checking a running command".to_owned()
        }
        "KillShell" | "KillBash" | "TaskStop" => "Stopping a background command".to_owned(),
        "send_command_input" => "Answering a running command".to_owned(),
        "Read" | "read_file" | "view_file" | "view_code_item" | "view_content_chunk" => {
            or_plain("Reading", &path(), "Reading a file")
        }
        "Edit"
        | "Write"
        | "MultiEdit"
        | "NotebookEdit"
        | "edit_file"
        | "write_file"
        | "replace_file_content"
        | "multi_replace_file_content" => or_plain("Editing", &path(), "Editing a file"),
        "list_dir" => or_plain(
            "Looking in",
            &base(text(input, &["DirectoryPath", "path"]).unwrap_or_default()),
            "Looking at files",
        ),
        "Grep" | "grep" | "grep_search" | "codebase_search" | "search_files" => or_plain(
            "Searching for",
            &part(text(input, &["pattern", "Query", "query"]).unwrap_or_default()),
            "Searching the code",
        ),
        "Glob" | "glob" | "find_by_name" => or_plain(
            "Finding",
            &part(text(input, &["pattern", "Pattern"]).unwrap_or_default()),
            "Finding files",
        ),
        "WebSearch" | "search_web" => or_plain(
            "Searching the web:",
            &part(text(input, &["query", "Query"]).unwrap_or_default()),
            "Searching the web",
        ),
        "WebFetch" | "read_url_content" => or_plain(
            "Reading",
            &host(text(input, &["url", "Url"]).unwrap_or_default()),
            "Reading a web page",
        ),
        "open_browser_url" | "read_browser_page" | "browser_subagent" => {
            "Using the browser".to_owned()
        }
        "Agent" | "Task" => or_plain(
            "Helper agent:",
            &part(text(input, &["description"]).unwrap_or_default()),
            "Asking a helper agent",
        ),
        "invoke_subagent" => or_plain(
            "Asking",
            &part(text(input, &["Role"]).unwrap_or_default()),
            "Asking a helper agent",
        ),
        "TodoWrite" => in_progress(
            input,
            "todos",
            &["activeForm", "content"],
            "Updating its plan",
        ),
        "update_steps" => in_progress(input, "steps", &["title"], "Updating its plan"),
        "EnterPlanMode" | "ExitPlanMode" | "enter_plan_mode" | "exit_plan_mode" => {
            "Planning".to_owned()
        }
        "ask_question" | "AskUserQuestion" => "Asking a question".to_owned(),
        "list_resources" | "ListMcpResourcesTool" => "Listing resources".to_owned(),
        "read_resource" | "ReadMcpResourceTool" => "Reading a resource".to_owned(),
        "generate_image" => "Making an image".to_owned(),
        "trajectory_search" => "Looking back through the conversation".to_owned(),
        "ToolSearch" => "Loading tools".to_owned(),
        "Skill" => or_plain(
            "Using skill",
            &part(text(input, &["skill", "command"]).unwrap_or_default()),
            "Using a skill",
        ),
        _ => return None,
    };
    Some(said)
}

/// The keys a file's path comes under, in the agent CLI's tools and an ACP agent's.
pub(crate) const PATH_KEYS: &[&str] = &[
    "file_path",
    "notebook_path",
    "Path",
    "AbsolutePath",
    "TargetFile",
    "File",
    "path",
];

/// The server's own MCP tools (their `toolSummary` comes first, when the agent adds one).
fn server_tool(tool: &str, input: &Value) -> Option<String> {
    let task = || {
        let prefix = opensecond_core::task::wire::KEY_PREFIX;
        input
            .get("id")
            .or_else(|| input.get("task"))
            .and_then(|id| match id {
                Value::Number(n) => Some(format!("{prefix}{n}")),
                Value::String(s) if !s.trim().is_empty() => {
                    let s = s.trim();
                    Some(if s.starts_with(prefix) {
                        s.to_owned()
                    } else {
                        format!("{prefix}{s}")
                    })
                }
                _ => None,
            })
    };
    let on_task = |verb: &str, plain: &str| {
        task().map_or_else(|| plain.to_owned(), |task| format!("{verb} {task}"))
    };
    let said = match tool {
        "thread_open" => "Opening a thread".to_owned(),
        "thread_reply" => "Replying in a thread".to_owned(),
        "thread_ask" => "Asking in a thread".to_owned(),
        "thread_update" => "Updating a thread".to_owned(),
        "thread_read" => "Reading a thread".to_owned(),
        "thread_list" => "Checking threads".to_owned(),
        "thread_propose" => "Proposing a thread".to_owned(),
        "tasks" | "task_search" => "Checking tasks".to_owned(),
        "task" => on_task("Reading", "Reading a task"),
        "task_create" => "Creating a task".to_owned(),
        "task_update" | "task_progress" | "task_note" | "task_findings" => {
            on_task("Updating", "Updating a task")
        }
        "task_done" => on_task("Finishing", "Finishing a task"),
        "task_ask" => on_task("Asking about", "Asking about a task"),
        "task_work" | "task_runner" => on_task("Starting work on", "Starting work on a task"),
        "task_stop" | "task_cancel" => on_task("Stopping", "Stopping a task"),
        "task_send" => on_task("Messaging the session of", "Messaging a task's session"),
        "plan_read" | "plan" => "Reading the task plan".to_owned(),
        "plan_set" => "Writing the task plan".to_owned(),
        "plan_step" => "Updating the task plan".to_owned(),
        "threads" => "Checking sessions".to_owned(),
        "thread_start" => "Starting a session".to_owned(),
        "thread_send" | "session_send" | "session_send_file" => "Messaging a session".to_owned(),
        "session_read" => "Reading a session".to_owned(),
        "session_stop" => "Stopping a session".to_owned(),
        "follow" => "Following a session".to_owned(),
        "facts" | "context" => "Checking memory".to_owned(),
        "fact_set" | "fact_confirm" | "fact_drop" | "person_set" => "Updating memory".to_owned(),
        "recall" | "note_search" => "Searching memory".to_owned(),
        "notes" => "Checking notes".to_owned(),
        "diary_write" => "Writing the diary".to_owned(),
        "calendar" => "Checking the calendar".to_owned(),
        "add_event" => "Adding a calendar event".to_owned(),
        "reminders" => "Checking reminders".to_owned(),
        "add_reminder" => "Adding a reminder".to_owned(),
        "machines" => "Checking huts".to_owned(),
        "projects" => "Checking projects".to_owned(),
        "rooms" => "Checking rooms".to_owned(),
        "room_send" => "Posting in a room".to_owned(),
        "room_create" => "Creating a room".to_owned(),
        "room_update" => "Updating a room".to_owned(),
        "room_archive" => "Archiving a room".to_owned(),
        "agents" => "Checking agents".to_owned(),
        "chat_log" => "Reading the chat".to_owned(),
        "messages_chats" | "messages_read" | "messages_search" => "Reading messages".to_owned(),
        "health" => "Checking health".to_owned(),
        "screen_time" => "Checking screen time".to_owned(),
        "wake_me_at" => "Setting a wake-up".to_owned(),
        "approval_request" => "Asking for approval".to_owned(),
        "send_file" | "slack_file" => "Sending a file".to_owned(),
        "propose_task" => "Proposing a task".to_owned(),
        "suggest_replies" => "Suggesting replies".to_owned(),
        "corrections" | "correction_log" | "correction_triage" => {
            "Reviewing corrections".to_owned()
        }
        "ultra_plan" | "ultra_lane" | "ultra_wait" => "Running an ultra plan".to_owned(),
        _ => return None,
    };
    Some(said)
}

/// Whether an ACP agent's `title` for a call says more than the tool's name: not empty, not
/// the name itself, and not the agent's generic `Run <name>`.
fn telling_title(title: &str, name: &str, tool: &str) -> bool {
    let generic = generic_name(title);
    !generic.is_empty() && generic != name && generic != tool && !is_name(generic)
}

/// A title without the agent's generic `Run ` before a tool's name.
fn generic_name(title: &str) -> &str {
    let title = title.trim();
    title.strip_prefix("Run ").unwrap_or(title)
}

/// Whether `text` is a tool's name rather than words: one token with an underscore in it.
fn is_name(text: &str) -> bool {
    text.contains('_') && !text.contains(char::is_whitespace)
}

/// The first of `keys` in `input` that holds text with words in it.
pub(crate) fn text<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| input.get(*key).and_then(Value::as_str))
        .find(|value| !value.trim().is_empty())
}

/// The title (`keys`, the first set) of the first entry of `input[list]` in progress, or `plain`.
fn in_progress(input: &Value, list: &str, keys: &[&str], plain: &str) -> String {
    input
        .get(list)
        .and_then(Value::as_array)
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.get("status").and_then(Value::as_str) == Some("in_progress"))
        })
        .and_then(|entry| text(entry, keys))
        .map_or_else(|| plain.to_owned(), str::to_owned)
}

/// `verb what`, or `plain` when there is no `what`.
fn or_plain(verb: &str, what: &str, plain: &str) -> String {
    if what.is_empty() {
        plain.to_owned()
    } else {
        format!("{verb} {what}")
    }
}

/// A path's last part.
fn base(path: &str) -> String {
    path.trim()
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// A URL's host (`docs.rs`), or the URL when it has none.
fn host(url: &str) -> String {
    let url = url.trim();
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

/// A part of a line: one line, cut to [`PART_LENGTH`].
fn part(text: &str) -> String {
    clip(&flat(text), PART_LENGTH)
}

/// `text` as a whole status line: one line, cut to 90 characters, starting with a capital.
#[must_use]
pub fn status_line(text: &str) -> String {
    let flat = flat(text);
    let mut chars = flat.chars();
    let capital = chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    });
    clip(&capital, LINE_LENGTH)
}

/// `text` on one line: whitespace runs as one space, trimmed.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` cut to `n` characters, ending in `…` when it was longer.
fn clip(text: &str, n: usize) -> String {
    if text.chars().count() > n {
        let cut: String = text.chars().take(n.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_agent_cli_s_tools_are_said_in_plain_words() {
        let label = |name: &str, input: Value| tool_label(name, &input, None);
        assert_eq!(
            label("Bash", json!({ "command": "git status" })),
            "Running: git status"
        );
        assert_eq!(
            label(
                "Bash",
                json!({ "command": "x", "description": "List files" })
            ),
            "Running: List files"
        );
        assert_eq!(
            label("Read", json!({ "file_path": "/a/b/main.rs" })),
            "Reading main.rs"
        );
        assert_eq!(
            label("MultiEdit", json!({ "file_path": "/a/lib.rs" })),
            "Editing lib.rs"
        );
        assert_eq!(
            label("Grep", json!({ "pattern": "fn doing" })),
            "Searching for fn doing"
        );
        assert_eq!(label("Grep", json!({})), "Searching the code");
        assert_eq!(
            label("Glob", json!({ "pattern": "**/*.rs" })),
            "Finding **/*.rs"
        );
        assert_eq!(
            label("Agent", json!({ "description": "Find the loader" })),
            "Helper agent: Find the loader"
        );
        assert_eq!(label("Task", json!({})), "Asking a helper agent");
        assert_eq!(
            label("WebSearch", json!({ "query": "rust editions" })),
            "Searching the web: rust editions"
        );
        assert_eq!(
            label(
                "WebFetch",
                json!({ "url": "https://www.docs.rs/serde?x=1" })
            ),
            "Reading docs.rs"
        );
        assert_eq!(
            label(
                "TodoWrite",
                json!({ "todos": [
                    { "content": "Plan", "status": "completed", "activeForm": "Planning" },
                    { "content": "Fix it", "status": "in_progress", "activeForm": "Fixing it" },
                ] })
            ),
            "Fixing it"
        );
    }

    #[test]
    fn an_acp_agent_s_tools_are_said_from_their_input_not_their_name() {
        // As an ACP agent sends them: a summary on most calls, the command's own fields.
        let call = |name: &str, input: Value, title: &str| tool_label(name, &input, Some(title));
        assert_eq!(
            call(
                "run_command",
                json!({ "CommandLine": "ls -la", "toolSummary": "List directory contents" }),
                "ls -la"
            ),
            "List directory contents"
        );
        assert_eq!(
            call(
                "run_command",
                json!({ "CommandLine": "cargo test" }),
                "cargo test"
            ),
            "Running: cargo test"
        );
        assert_eq!(
            call(
                "read_file",
                json!({ "Path": "/tmp/work/notes.txt" }),
                "File notes.txt"
            ),
            "Reading notes.txt"
        );
        assert_eq!(
            call(
                "write_file",
                json!({ "Path": "/tmp/out.txt", "Content": "done" }),
                "File out.txt"
            ),
            "Editing out.txt"
        );
        assert_eq!(
            call(
                "search_web",
                json!({ "query": "Rust 2024 edition" }),
                "\"Rust 2024 edition\" on Web"
            ),
            "Searching the web: Rust 2024 edition"
        );
        assert_eq!(
            call(
                "invoke_subagent",
                json!({ "Role": "Directory File Counter", "Prompt": "Count" }),
                "Run invoke_subagent"
            ),
            "Asking Directory File Counter"
        );
        assert_eq!(
            call("invoke_subagent", json!({}), "Run invoke_subagent"),
            "Asking a helper agent"
        );
        assert_eq!(
            call(
                "update_steps",
                json!({ "steps": [
                    { "status": "done", "title": "List files" },
                    { "status": "in_progress", "title": "Read notes.txt" },
                ] }),
                "Run update_steps"
            ),
            "Read notes.txt"
        );
        assert_eq!(
            call("ask_question", json!({}), "Run ask_question"),
            "Asking a question"
        );
        assert_eq!(
            call("list_resources", json!({}), "Run list_resources"),
            "Listing resources"
        );
        assert_eq!(
            call("read_resource", json!({}), "Run read_resource"),
            "Reading a resource"
        );
    }

    #[test]
    fn the_server_s_own_tools_read_as_what_they_do() {
        let server = opensecond_api::mcp::SERVER_NAME;
        let acp = |tool: &str, input: Value| {
            tool_label(
                &format!("mcp_{server}_{tool}"),
                &input,
                Some(&format!("Run mcp_{server}_{tool}")),
            )
        };
        let cli =
            |tool: &str, input: Value| tool_label(&format!("mcp__{server}__{tool}"), &input, None);
        assert_eq!(acp("tasks", json!({})), "Checking tasks");
        assert_eq!(acp("task", json!({ "id": 12 })), "Reading T-12");
        assert_eq!(cli("task", json!({ "id": "T-7" })), "Reading T-7");
        assert_eq!(cli("task", json!({})), "Reading a task");
        assert_eq!(acp("threads", json!({})), "Checking sessions");
        assert_eq!(cli("plan_read", json!({})), "Reading the task plan");
        assert_eq!(acp("facts", json!({})), "Checking memory");
        assert_eq!(acp("recall", json!({ "query": "x" })), "Searching memory");
        assert_eq!(acp("calendar", json!({})), "Checking the calendar");
        assert_eq!(acp("reminders", json!({})), "Checking reminders");
        assert_eq!(acp("machines", json!({})), "Checking huts");
        assert_eq!(cli("task_done", json!({ "task": 4 })), "Finishing T-4");
        // The agent's own summary comes first.
        assert_eq!(
            acp(
                "task",
                json!({ "id": 12, "toolSummary": "read opensecond task 12" })
            ),
            "Read opensecond task 12"
        );
        // A tool it has no words for: its name, in words.
        assert_eq!(cli("wa_groups", json!({})), "Wa groups");
        assert_eq!(acp("wa_groups", json!({})), "Wa groups");
    }

    #[test]
    fn a_title_is_used_only_when_it_says_more_than_the_name() {
        assert_eq!(
            tool_label("lookup", &json!({}), Some("Weather in Paris")),
            "Weather in Paris"
        );
        assert_eq!(
            tool_label("other_tool", &json!({}), Some("Run other_tool")),
            "Other tool"
        );
        assert_eq!(
            tool_label("other_tool", &json!({}), Some("other_tool")),
            "Other tool"
        );
        assert_eq!(tool_label("thing", &json!({}), Some("   ")), "Thing");
        // Before its name comes, a call's generic title names it.
        assert_eq!(
            tool_label("", &json!({}), Some("Run read_file")),
            "Reading a file"
        );
        assert_eq!(tool_label("", &json!({}), None), "Using a tool");
    }

    #[test]
    fn helper_agents_are_their_own_kind_of_step() {
        assert_eq!(tool_kind("Agent"), LiveStepKind::Subagent);
        assert_eq!(tool_kind("invoke_subagent"), LiveStepKind::Subagent);
        assert_eq!(tool_kind("Bash"), LiveStepKind::Tool);
        assert_eq!(tool_kind("mcp_opensecond_tasks"), LiveStepKind::Tool);
    }

    #[test]
    fn lines_stay_one_short_line() {
        let long = "word ".repeat(40);
        let said = tool_label("Bash", &json!({ "command": long }), None);
        assert!(said.chars().count() <= LINE_LENGTH, "{said}");
        assert!(said.ends_with('…'));
        assert_eq!(
            tool_label("x", &json!({ "toolSummary": "  two\nlines  " }), None),
            "Two lines"
        );
    }

    #[test]
    fn a_thought_s_heading_is_shown_never_its_prose() {
        assert_eq!(
            thought_heading("**Planning the change**\n\nI will first look at..."),
            Some("Planning the change".to_owned())
        );
        assert_eq!(
            thought_heading("  **checking the tests**  "),
            Some("Checking the tests".to_owned())
        );
        assert_eq!(
            thought_heading("Request requires structuring a plan.\n\n"),
            None
        );
        assert_eq!(thought_heading("**Note:** the build is red"), None);
        assert_eq!(thought_heading(&format!("**{}**", "x".repeat(80))), None);
        assert_eq!(thought_heading(""), None);
    }
}
