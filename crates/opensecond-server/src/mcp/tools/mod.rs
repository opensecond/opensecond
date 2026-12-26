//! The MCP tools: the [`Tool`] trait each tool implements, and [`room_tools`], the one list of
//! the tools a room's agent session gets.
//!
//! Adding a tool is a module here for its area (`mcp/tools/<area>.rs`, declared below) with a
//! type implementing [`Tool`], and one line in [`room_tools`]: `tool(<area>::TheTool),`. The
//! tool reaches the server's services through its [`ToolContext`] (`ctx.app.<service>()`), so
//! its logic stays in its area's service, where it is tested on its own.

use std::fmt;
use std::future::Future;

use futures_util::future::BoxFuture;
use garde::Validate as _;
use opensecond_api::mcp::Content;
use opensecond_core::RoomId;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::app::AppState;

pub(crate) use agent_set::{AGENT_TOOLS, agent_task_tools, agent_tools};
pub(crate) use external_memory::tools as external_memory_tools;
pub(crate) use runners::SESSION_MOVE;
pub(crate) use task_plan::PLAN_TOOLS;

mod agent_memory;
mod agent_set;
mod agent_tasks;
mod agents;
mod alerts;
mod approvals;
mod delegation;
mod external_memory;
mod facts;
mod files;
mod nodes;
mod plan;
mod proposals;
mod rooms;
mod runner_tasks;
mod runners;
mod secret_links;
mod suggested_replies;
mod task_plan;
mod tasks;
mod thread_ops;
mod threads;
mod wake;
mod work_items;

/// Refuses cross-Space / bounded-thread Guests and removed/revoked members before running a
/// cross-room or host-mutating MCP tool (defense in depth alongside `GUEST_STRIPPED_TOOLS`).
pub(super) async fn ensure_not_guest_or_revoked(
    ctx: &ToolContext,
    tool_name: &str,
) -> Result<(), ToolError> {
    let Some(identity) = ctx.identity.as_ref() else {
        if ctx.inbound.is_some() {
            return Ok(());
        }
        return Err(ToolError::refused(format!(
            "missing execution identity for `{tool_name}`"
        )));
    };
    if identity.is_guest() {
        return Err(ToolError::refused(format!(
            "cross-space guests cannot call `{tool_name}`"
        )));
    }
    match ctx
        .app
        .agent_turns()
        .scopes()
        .readable_scope(ctx.room, &identity.actor_agent_id)
        .await
    {
        Ok(opensecond_core::memory::recall::ReadableScope::Denied) => {
            if identity.actor_agent_id.is_main() {
                return Ok(());
            }
            Err(ToolError::refused("membership revoked for this room"))
        }
        Ok(opensecond_core::memory::recall::ReadableScope::GuestRoom { .. }) => Err(
            ToolError::refused(format!("cross-space guests cannot call `{tool_name}`")),
        ),
        Ok(opensecond_core::memory::recall::ReadableScope::Space { .. }) => Ok(()),
        Err(_) => Err(ToolError::refused(
            "could not verify room membership; access denied",
        )),
    }
}

/// The tools a room's agent session gets: canonical tools eagerly in `tools/list`, plus legacy
/// aliases and fail-closed stubs behind `more_tools` / `use_tool` so existing prompts and callers
/// remain 100% compatible without inflating every turn's prompt schema.
pub(crate) fn room_tools() -> ToolSet {
    let eager = vec![
        tool(thread_ops::ThreadOpen),
        tool(thread_ops::ThreadReply),
        tool(thread_ops::ThreadAsk),
        tool(thread_ops::ThreadUpdate),
        tool(thread_ops::ThreadRead),
        tool(thread_ops::ThreadList),
        tool(thread_ops::ThreadPropose),
        tool(thread_ops::ThreadAssign),
        tool(work_items::ThreadLinkPr),
        tool(work_items::ThreadAddCheck),
        tool(work_items::ThreadLinkRelation),
        tool(work_items::ThreadAssignHelper),
        tool(delegation::ThreadDelegate),
        tool(secret_links::SecretLink),
        tool(threads::Threads),
        tool(threads::ThreadSend),
        tool(threads::Follow),
        tool(tasks::Projects),
        tool(tasks::ProjectSet),
        tool(tasks::AreaSet),
        tool(task_plan::PlanSet),
        tool(task_plan::PlanStepTool),
        tool(task_plan::PlanRead),
        tool(plan::Plan),
        tool(plan::GoalSet),
        tool(plan::GoalDrop),
        tool(plan::FocusSet),
        tool(plan::FocusDrop),
        tool(plan::LoopSet),
        tool(plan::CloseLoop),
        tool(plan::ConcernSet),
        tool(wake::WakeMeAt),
        tool(wake::WatchTool),
        tool(wake::WatchNote),
        tool(wake::ListWatches),
        tool(wake::StopWatch),
        tool(wake::ListCheckins),
        tool(wake::CancelCheckin),
        tool(files::SendFile),
        tool(suggested_replies::SuggestReplies),
        tool(alerts::TellOwner),
        tool(rooms::RoomSend),
        tool(rooms::Rooms),
        tool(rooms::RoomCreate),
        tool(rooms::RoomUpdate),
        tool(rooms::RoomArchive),
        tool(nodes::CardSet),
        tool(nodes::LinkSet),
        tool(nodes::LinkDrop),
        tool(nodes::NodeRead),
        tool(facts::Context),
        tool(runners::ThreadStart),
        tool(runners::Machines),
        tool(runners::AssistantAccount),
        tool(approvals::ApprovalRequest),
        tool(approvals::ApprovalStatus),
        tool(approvals::ApprovalWithdraw),
        tool(approvals::ApprovalUse),
        tool(agents::AgentReply),
        tool(agents::AgentThread),
        tool(agents::AgentSend),
        tool(agents::Agents),
    ];
    let lazy = vec![
        tool(agents::AgentDm),
        tool(tasks::Tasks),
        tool(tasks::TaskTool),
        tool(tasks::TaskCreate),
        tool(tasks::TaskUpdate),
        tool(tasks::TaskProgress),
        tool(tasks::TaskNote),
        tool(tasks::TaskAsk),
        tool(tasks::TaskFindings),
        tool(tasks::TaskDone),
        tool(tasks::TaskWork),
        tool(tasks::TaskStop),
        tool(proposals::ProposeTask),
        tool(runners::SessionRead),
        tool(runners::SessionSend),
        tool(runners::SessionSendFile),
        tool(runners::SessionStop),
        tool(runners::SessionMove),
    ];
    ToolSet::with_lazy(eager, lazy)
}

/// The tools a family member's room gets (a short list): their reminders
/// (check-ins in their room), what the assistant knows and keeps about the home, and passing
/// something on. Nothing that acts as the owner (their messages, tasks, browser, Mac).
const FAMILY_TOOLS: [&str; 5] = [
    "wake_me_at",
    "list_checkins",
    "cancel_checkin",
    "room_send",
    alerts::TELL_OWNER,
];

/// The tools a family member's room's agent session gets: [`FAMILY_TOOLS`], in the room
/// tools' order.
pub(crate) fn family_tools() -> ToolSet {
    ToolSet::new(
        room_tools()
            .into_all_tools()
            .into_iter()
            .filter(|t| FAMILY_TOOLS.contains(&t.name()))
            .collect(),
    )
}

/// The room tools the runners' sessions get with the runner sessions' token: the task in full
/// and its plan.
const RUNNER_ROOM_TOOLS: [&str; 13] = [
    "thread_reply",
    "thread_ask",
    "thread_update",
    "thread_read",
    "thread_link_pr",
    "task",
    "plan_set",
    "plan_step",
    "plan_read",
    "card_set",
    "link_set",
    "link_drop",
    "node_read",
];

/// The tools a runner session gets on its own endpoint: [`RUNNER_ROOM_TOOLS`], in order,
/// then its task's note, ask and done, on the task it works on (as the plan tools find it).
/// Nothing that sends, browses or reaches past tasks.
pub(crate) fn runner_tools() -> ToolSet {
    let mut all = room_tools().into_all_tools();
    let mut tools: Vec<Box<dyn AnyTool>> = RUNNER_ROOM_TOOLS
        .iter()
        .filter_map(|name| {
            all.iter()
                .position(|t| t.name() == *name)
                .map(|index| all.swap_remove(index))
        })
        .collect();
    tools.extend([
        tool(runner_tasks::RunnerNote),
        tool(runner_tasks::RunnerAsk),
        tool(runner_tasks::RunnerDone),
    ]);
    ToolSet::new(tools)
}

/// What a tool call runs with: the server's services, and the room whose session called.
#[derive(Clone, Debug)]
pub(crate) struct ToolContext {
    /// Every service.
    pub(crate) app: AppState,
    /// The room whose agent session called: the room its token names; Main for a runner
    /// session on its own endpoint, as every runner session is Main's.
    pub(crate) room: RoomId,
    /// Verified execution identity resolved strictly from `ExecutionTokenRegistry` (never inferred
    /// from `room`). `None` only on legacy direct-human runner compatibility calls and inbound
    /// external clients.
    pub(crate) identity: Option<opensecond_core::execution::ExecutionIdentity>,
    /// The task whose worker called (the worker endpoint), when it was one.
    pub(crate) worker: Option<opensecond_core::task::TaskId>,
    /// The caller's Thread room id (`x-opensecond-thread` header or worker's thread room), when known.
    pub(crate) thread: Option<RoomId>,
    /// The runner session that called, as its request named it
    /// ([`opensecond_api::wire::mcp::SESSION_HEADER`]): a session id in its checked form, else
    /// none.
    pub(crate) session: Option<String>,
    /// The call came with the runner sessions' token: a call that names no session linked to
    /// a task ([`Self::session`]) and leaves the task out is told the session header is missing.
    pub(crate) runner: bool,
    /// The runner hut machine name when called via `/mcp/hut`, so file tools pull from that hut.
    pub(crate) hut: Option<String>,
    /// The outside AI client that called through `/mcp/external`: every call it makes is bound
    /// to its Spaces and scopes at the gate, and a call the gate can't place is refused.
    pub(crate) inbound: Option<crate::services::connections::inbound::InboundCaller>,
    /// The Space resolved for the current `/mcp/external` call (from its `space` argument or
    /// the caller's first Space), when called through the inbound gateway.
    pub(crate) inbound_space: Option<opensecond_core::SpaceId>,
}

/// One MCP tool.
///
/// Its arguments are a type of their own: read from the call's JSON with serde (fields the
/// type doesn't know are ignored), then checked with
/// its `garde` rules; their JSON Schema, which the agent reads, is derived from the same type
/// with utoipa. A field the type doesn't require is `Option` or `#[serde(default)]`. Arguments
/// that fail either way never reach [`Tool::call`]: the agent gets the reason as an error.
pub(crate) trait Tool: Send + Sync + 'static {
    /// The tool's arguments. A tool without any takes [`NoArgs`].
    type Args: DeserializeOwned + utoipa::ToSchema + garde::Validate<Context = ()> + Send;

    /// Its name, as the agent calls it (the wire contract).
    fn name(&self) -> &'static str;

    /// What the agent reads about it: what it does and when to use it. Generic: "the owner",
    /// "the user", never a person.
    fn description(&self) -> &'static str;

    /// Runs the tool on `args`, for `ctx.room`'s session.
    fn call(
        &self,
        ctx: &ToolContext,
        args: Self::Args,
    ) -> impl Future<Output = Result<ToolOutput, ToolError>> + Send;
}

/// The arguments of a tool that takes none.
#[derive(Clone, Copy, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct NoArgs {}

/// What a tool answers: text (most tools), or pictures too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToolOutput {
    /// What it says, in order.
    pub(crate) content: Vec<Content>,
    /// It is an error the agent should see as one.
    pub(crate) is_error: bool,
}

impl ToolOutput {
    /// Text.
    pub(crate) fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![Content::text(text)],
            is_error: false,
        }
    }

    /// An error, as text the agent reads.
    pub(crate) fn error(text: impl Into<String>) -> Self {
        Self {
            content: vec![Content::text(text)],
            is_error: true,
        }
    }

    /// `value` as pretty-printed JSON text, as the tools answer data.
    pub(crate) fn json(value: &impl serde::Serialize) -> Result<Self, ToolError> {
        serde_json::to_string_pretty(value)
            .map(Self::text)
            .map_err(ToolError::failed)
    }
}

/// Why a tool call has no ordinary answer. Every case reaches the agent as an error result
/// with its text; a failure's whole cause chain goes to the log too.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum ToolError {
    /// The arguments are not ones the tool takes.
    #[error("{0}")]
    Invalid(String),
    /// The tool refuses this call; the text says why, for the agent.
    #[error("{0}")]
    Refused(String),
    /// Caller lacks permission; HTTP MCP returns `403` with `code`.
    #[error("{message}")]
    Forbidden {
        /// Stable machine-readable wire code.
        code: &'static str,
        /// Human-readable reason.
        message: String,
    },
    /// Something failed underneath (the database, a service).
    #[error("{0}")]
    Failed(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl ToolError {
    /// A refusal with this text.
    pub(crate) fn refused(text: impl Into<String>) -> Self {
        Self::Refused(text.into())
    }

    /// A failure caused by `error`.
    pub(crate) fn failed(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Failed(Box::new(error))
    }
}

/// A tool of any argument type, as the endpoint lists and calls it.
pub(crate) trait AnyTool: Send + Sync {
    /// Its name.
    fn name(&self) -> &str;
    /// Its description.
    fn description(&self) -> &str;
    /// Its arguments' JSON Schema.
    fn input_schema(&self) -> Value;
    /// Reads `args` as its arguments and runs it.
    fn call<'a>(
        &'a self,
        ctx: &'a ToolContext,
        args: Value,
    ) -> BoxFuture<'a, Result<ToolOutput, ToolError>>;
}

impl fmt::Debug for dyn AnyTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Tool").field(&self.name()).finish()
    }
}

/// `tool` for the list in [`room_tools`].
pub(crate) fn tool<T: Tool>(tool: T) -> Box<dyn AnyTool> {
    Box::new(Typed(tool))
}

struct Typed<T>(T);

impl<T: Tool> AnyTool for Typed<T> {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn description(&self) -> &str {
        self.0.description()
    }

    fn input_schema(&self) -> Value {
        input_schema::<T::Args>()
    }

    fn call<'a>(
        &'a self,
        ctx: &'a ToolContext,
        args: Value,
    ) -> BoxFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move {
            let args: T::Args = serde_json::from_value(args)
                .map_err(|error| ToolError::Invalid(error.to_string()))?;
            args.validate().map_err(|report| {
                ToolError::Invalid(
                    report
                        .iter()
                        .map(|(path, error)| format!("{path}: {error}"))
                        .collect::<Vec<_>>()
                        .join("; "),
                )
            })?;
            self.0.call(ctx, args).await
        })
    }
}

/// Where utoipa points a reference to a named schema: the `OpenAPI` document's components.
const COMPONENTS: &str = "#/components/schemas/";
/// Where the input schema keeps them instead: its own `$defs`, so the schema stands alone.
const DEFS: &str = "#/$defs/";

/// `schema` as JSON. A utoipa schema is plain data and always writes (a test lists every tool's
/// schema); were one ever not to, the failure is logged and it reads as `null`, which
/// [`input_schema`] turns into an empty object schema.
fn schema_json(schema: impl serde::Serialize) -> Value {
    serde_json::to_value(schema).unwrap_or_else(|error| {
        tracing::error!(%error, "a tool's input schema could not be written as JSON");
        Value::Null
    })
}

/// An arguments type's schema as MCP takes it: a JSON Schema object (`type: object`, with its
/// `properties`, even when there are none) that stands alone: the named types it uses are in
/// its `$defs`, and its `$ref`s point there.
fn input_schema<T: utoipa::ToSchema>() -> Value {
    let mut schema = schema_json(T::schema());
    let mut named = Vec::new();
    T::schemas(&mut named);
    if let Value::Object(object) = &mut schema {
        object
            .entry("type")
            .or_insert_with(|| Value::from("object"));
        object
            .entry("properties")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !named.is_empty() {
            let defs = named
                .into_iter()
                .map(|(name, schema)| (name, schema_json(schema)))
                .collect();
            object.insert("$defs".to_owned(), Value::Object(defs));
        }
    } else {
        schema = serde_json::json!({ "type": "object", "properties": {} });
    }
    point_refs_at_defs(&mut schema);
    schema
}

/// Rewrites every `$ref` to the document's components in `value` to the schema's `$defs`.
fn point_refs_at_defs(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, inner) in object.iter_mut() {
                if key == "$ref"
                    && let Value::String(target) = inner
                    && let Some(name) = target.strip_prefix(COMPONENTS)
                {
                    *target = format!("{DEFS}{name}");
                } else {
                    point_refs_at_defs(inner);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(point_refs_at_defs),
        _ => {}
    }
}

/// The tools one endpoint serves: eager tools advertised in `tools/list`, plus optional lazy
/// tools kept callable via `tools/call` and progressive disclosure (`more_tools` / `use_tool`).
#[derive(Debug)]
pub(crate) struct ToolSet {
    tools: Vec<Box<dyn AnyTool>>,
    lazy: Vec<Box<dyn AnyTool>>,
}

impl ToolSet {
    /// These tools; of two with one name, the later one.
    pub(crate) fn new(tools: Vec<Box<dyn AnyTool>>) -> Self {
        Self::with_lazy(tools, Vec::new())
    }

    /// Builds a tool set with eager `tools` and deferred `lazy` tools; of duplicates, the later
    /// entry wins, and any lazy tool matching an eager name is dropped.
    pub(crate) fn with_lazy(tools: Vec<Box<dyn AnyTool>>, lazy: Vec<Box<dyn AnyTool>>) -> Self {
        let mut set: Vec<Box<dyn AnyTool>> = Vec::with_capacity(tools.len());
        for tool in tools {
            set.retain(|kept| kept.name() != tool.name());
            set.push(tool);
        }
        let mut deferred: Vec<Box<dyn AnyTool>> = Vec::with_capacity(lazy.len());
        for tool in lazy {
            if set.iter().any(|kept| kept.name() == tool.name()) {
                continue;
            }
            deferred.retain(|kept| kept.name() != tool.name());
            deferred.push(tool);
        }
        Self {
            tools: set,
            lazy: deferred,
        }
    }

    /// Every tool (eager then lazy), in order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &dyn AnyTool> {
        self.tools.iter().chain(self.lazy.iter()).map(AsRef::as_ref)
    }

    /// Eager tools advertised directly in `tools/list`, in order.
    pub(crate) fn iter_eager(&self) -> impl Iterator<Item = &dyn AnyTool> {
        self.tools.iter().map(AsRef::as_ref)
    }

    /// Deferred lazy tools disclosed via `more_tools` and executed via `use_tool` or direct
    /// `tools/call`, in order.
    pub(crate) fn iter_lazy(&self) -> impl Iterator<Item = &dyn AnyTool> {
        self.lazy.iter().map(AsRef::as_ref)
    }

    /// Whether this set has any deferred lazy tools.
    pub(crate) fn has_lazy(&self) -> bool {
        !self.lazy.is_empty()
    }

    /// Consumes this set into a flat vector containing both eager and lazy tools.
    pub(crate) fn into_all_tools(mut self) -> Vec<Box<dyn AnyTool>> {
        self.tools.append(&mut self.lazy);
        self.tools
    }

    /// The tool called `name` (eager or lazy).
    pub(crate) fn get(&self, name: &str) -> Option<&dyn AnyTool> {
        self.iter().find(|tool| tool.name() == name)
    }

    /// These tools (eager and lazy) without the ones called one of `names`.
    #[must_use]
    pub(crate) fn without(mut self, names: &[&str]) -> Self {
        self.tools.retain(|tool| !names.contains(&tool.name()));
        self.lazy.retain(|tool| !names.contains(&tool.name()));
        self
    }

    /// Ensures `send_file` is present in this tool set (for hut task-thread workers that can
    /// pull files from their hut).
    #[must_use]
    pub(crate) fn with_send_file(mut self) -> Self {
        if self.get("send_file").is_none() {
            self.tools.push(tool(files::SendFile));
        }
        self
    }

    /// Appends `extra` tools as eager entries, replacing any earlier eager or lazy entry with
    /// the same name.
    pub(crate) fn extend(&mut self, extra: Vec<Box<dyn AnyTool>>) {
        for tool in extra {
            self.tools.retain(|kept| kept.name() != tool.name());
            self.lazy.retain(|kept| kept.name() != tool.name());
            self.tools.push(tool);
        }
    }

    /// Appends `extra` tools as deferred lazy entries without promoting them to the eager
    /// `tools/list` catalog.
    ///
    /// Exact duplicate semantics (matching [`Self::with_lazy`]):
    /// - If an eager tool with the same name already exists in `self.tools`, the incoming lazy
    ///   entry is skipped so eager tools are never duplicated or demoted.
    /// - If a lazy tool with the same name already exists in `self.lazy`, the earlier lazy entry
    ///   is replaced so the later entry wins.
    /// - Every lazy entry remains discoverable via `more_tools` / `use_tool` and directly
    ///   callable via [`Self::get`] (`tools/call`).
    pub(crate) fn extend_lazy(&mut self, extra: Vec<Box<dyn AnyTool>>) {
        for tool in extra {
            if self.tools.iter().any(|kept| kept.name() == tool.name()) {
                continue;
            }
            self.lazy.retain(|kept| kept.name() != tool.name());
            self.lazy.push(tool);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_room_gets_only_the_family_tools() {
        let tools = family_tools();
        let names: Vec<&str> = tools.iter().map(AnyTool::name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        let mut want = FAMILY_TOOLS.to_vec();
        want.sort_unstable();
        assert_eq!(sorted, want, "every family tool is a room tool");
    }

    #[test]
    fn a_runner_session_gets_only_its_task_and_plan_tools() {
        let tools = runner_tools();
        let names: Vec<&str> = tools.iter().map(AnyTool::name).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        let mut want = RUNNER_ROOM_TOOLS.to_vec();
        want.extend(["task_note", "task_ask", "task_done"]);
        want.sort_unstable();
        assert_eq!(sorted, want);
        for tool in runner_tools().iter() {
            let schema = tool.input_schema();
            assert_eq!(schema["type"], "object", "{}", tool.name());
            assert_refs_resolve(tool.name(), &schema, &schema);
            if !matches!(
                tool.name(),
                "task" | "card_set" | "link_set" | "link_drop" | "node_read"
            ) {
                assert!(
                    schema["properties"]["thread"].is_object()
                        || schema["properties"]["task"].is_object(),
                    "{} takes thread or task",
                    tool.name()
                );
            }
        }
    }

    #[test]
    fn every_room_tool_has_a_unique_name_and_an_object_schema() {
        let tools = room_tools();
        let mut names: Vec<&str> = tools.iter().map(AnyTool::name).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        for tool in tools.iter() {
            let schema = tool.input_schema();
            assert_eq!(schema["type"], "object", "{}", tool.name());
            assert!(schema["properties"].is_object(), "{}", tool.name());
            assert!(!tool.description().is_empty(), "{}", tool.name());
            assert_refs_resolve(tool.name(), &schema, &schema);
        }
    }

    /// Fails unless every `$ref` in `value` points into `root`'s own `$defs`, at a schema
    /// that is there.
    fn assert_refs_resolve(tool: &str, root: &Value, value: &Value) {
        match value {
            Value::Object(object) => {
                for (key, inner) in object {
                    if key == "$ref" {
                        let target = inner.as_str().unwrap_or_default();
                        assert!(!target.starts_with("#/components/"), "{tool}: {target}");
                        let name = target
                            .strip_prefix(DEFS)
                            .unwrap_or_else(|| panic!("{tool}: {target} is not in $defs"));
                        assert!(
                            root["$defs"][name].is_object(),
                            "{tool}: {target} does not resolve"
                        );
                    } else {
                        assert_refs_resolve(tool, root, inner);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    assert_refs_resolve(tool, root, item);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn a_named_type_an_argument_uses_is_in_the_schemas_own_defs() {
        let registry = crate::plugins::ToolRegistry::new();
        for plugin in crate::plugins::builtin_plugins() {
            let mut registrar = opensecond_plugin_sdk::PluginToolRegistrar::new(plugin.manifest());
            if plugin.register_tools(&mut registrar).is_ok() {
                registry
                    .register_plugin_tools(registrar.into_tools())
                    .unwrap_or_else(|err| panic!("plugin tool registration failed: {err}"));
            }
        }
        let schema = registry
            .room_tools()
            .get("recall")
            .map_or(Value::Null, AnyTool::input_schema);
        assert!(
            schema["properties"]["source"]
                .to_string()
                .contains(r##""$ref":"#/$defs/RecallSource""##),
            "{schema}"
        );
        assert!(schema["$defs"]["RecallSource"]["enum"].is_array());
        assert_refs_resolve("recall", &schema, &schema);
    }

    #[test]
    fn no_arguments_is_an_empty_object_schema() {
        let schema = input_schema::<NoArgs>();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["properties"], serde_json::json!({}));
        assert!(schema.get("$defs").is_none());
    }

    #[test]
    fn external_memory_tools_have_valid_standalone_schemas() {
        let tools = ToolSet::new(external_memory_tools());
        let names: std::collections::BTreeSet<&str> = tools.iter().map(AnyTool::name).collect();
        assert_eq!(
            names,
            crate::services::connections::inbound::EXTERNAL_MEMORY_TOOLS
                .into_iter()
                .collect()
        );
        for tool in tools.iter() {
            let schema = tool.input_schema();
            assert_eq!(schema["type"], "object", "{}", tool.name());
            assert!(schema["properties"].is_object(), "{}", tool.name());
            assert!(!tool.description().is_empty(), "{}", tool.name());
            assert_refs_resolve(tool.name(), &schema, &schema);
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies eager/lazy snapshot and measures core + full plugin schema budgets"
    )]
    fn room_tools_eager_catalog_snapshot_and_schema_budget() {
        use opensecond_api::mcp::{ToolInfo, ToolsList};

        let to_info = |tool: &dyn AnyTool| ToolInfo {
            name: tool.name().to_owned(),
            description: tool.description().to_owned(),
            input_schema: tool.input_schema(),
        };
        let tools = room_tools();
        let eager: Vec<&str> = tools.iter_eager().map(AnyTool::name).collect();
        let lazy: Vec<&str> = tools.iter_lazy().map(AnyTool::name).collect();
        assert_eq!(eager.len(), 62, "unexpected eager count: {eager:?}");
        assert_eq!(lazy.len(), 18, "unexpected lazy count: {lazy:?}");
        assert_eq!(tools.iter().count(), 80);

        let mut sorted_lazy = lazy.clone();
        sorted_lazy.sort_unstable();
        let mut expected_lazy = vec![
            "agent_dm",
            "propose_task",
            "session_move",
            "session_read",
            "session_send",
            "session_send_file",
            "session_stop",
            "task",
            "task_ask",
            "task_create",
            "task_done",
            "task_findings",
            "task_note",
            "task_progress",
            "task_stop",
            "task_update",
            "task_work",
            "tasks",
        ];
        expected_lazy.sort_unstable();
        assert_eq!(sorted_lazy, expected_lazy);
        for demoted in &expected_lazy {
            assert!(
                !eager.contains(demoted),
                "{demoted} must stay out of eager room_tools()"
            );
            assert!(
                tools.get(demoted).is_some(),
                "{demoted} must stay callable via ToolSet::get()"
            );
        }

        for required_eager in [
            "thread_open",
            "thread_reply",
            "thread_ask",
            "thread_update",
            "thread_read",
            "thread_list",
            "thread_propose",
            "thread_assign",
            "thread_link_pr",
            "thread_add_check",
            "thread_link_relation",
            "thread_assign_helper",
            "thread_delegate",
            "projects",
            "project_set",
            "area_set",
            "goal_set",
            "room_send",
            "agent_send",
            "rooms",
            "threads",
            "thread_start",
            "thread_send",
            "follow",
            "watch",
            "watch_note",
            "stop_watch",
            "plan_set",
            "plan_step",
            "plan_read",
            "send_file",
            "machines",
            "assistant_account",
        ] {
            assert!(
                eager.contains(&required_eager),
                "{required_eager} must stay eager in room_tools()"
            );
        }

        let before = ToolsList {
            tools: tools.iter().map(to_info).collect(),
        };
        let mut after_list: Vec<ToolInfo> = tools.iter_eager().map(to_info).collect();
        after_list.push(crate::mcp::flat::more_tools_info(&lazy));
        after_list.push(crate::mcp::flat::use_tool_info());
        let after = ToolsList { tools: after_list };

        let before_bytes = serde_json::to_vec(&before).unwrap_or_default().len();
        let after_bytes = serde_json::to_vec(&after).unwrap_or_default().len();
        let saved_bytes = before_bytes.saturating_sub(after_bytes);
        println!(
            "CORE room_tools() before={} ({} bytes, ~{} tok) after={} ({} eager + 2 meta, {} bytes, ~{} tok) saved={} bytes (~{} tok)",
            before.tools.len(),
            before_bytes,
            before_bytes.div_ceil(4),
            after.tools.len(),
            eager.len(),
            after_bytes,
            after_bytes.div_ceil(4),
            saved_bytes,
            saved_bytes.div_ceil(4),
        );
        assert!(
            after_bytes * 100 <= before_bytes * 75,
            "expected >=25% byte reduction, got before={before_bytes} after={after_bytes}"
        );

        let registry = crate::plugins::ToolRegistry::new();
        for plugin in crate::plugins::builtin_plugins() {
            let mut registrar = opensecond_plugin_sdk::PluginToolRegistrar::new(plugin.manifest());
            if plugin.register_tools(&mut registrar).is_ok() {
                registry
                    .register_plugin_tools(registrar.into_tools())
                    .unwrap_or_else(|err| panic!("plugin tool registration failed: {err}"));
            }
        }
        let full = registry.room_tools();
        let full_eager: Vec<&str> = full.iter_eager().map(AnyTool::name).collect();
        let full_lazy: Vec<&str> = full.iter_lazy().map(AnyTool::name).collect();
        let expected_full_eager =
            eager.len() + crate::plugins::tool_registry::EAGER_PLUGIN_ROOM_TOOLS.len();
        assert_eq!(
            full_eager.len(),
            expected_full_eager,
            "unexpected full eager count: {full_eager:?}"
        );
        for allowlisted in crate::plugins::tool_registry::EAGER_PLUGIN_ROOM_TOOLS {
            assert!(
                full_eager.contains(allowlisted),
                "{allowlisted} must stay eager in full room_tools()"
            );
            assert!(
                !full_lazy.contains(allowlisted),
                "{allowlisted} must not be duplicated in lazy list"
            );
            assert!(
                full.get(allowlisted).is_some(),
                "{allowlisted} must stay callable via ToolSet::get()"
            );
        }
        for lazy_plugin_tool in [
            "browser_open",
            "mac_screen",
            "messages_chats",
            "slack_send",
            "health",
            "health_plugin_summary",
            "theme",
            "mcp_call",
            "briefings_status",
            "focus_stack_status",
            "perceive_status",
            "jisr_status",
            "show_onboarding_card",
            "set_routines",
            "mac_record",
            "memory_configure",
        ] {
            assert!(
                !full_eager.contains(&lazy_plugin_tool),
                "{lazy_plugin_tool} must be lazy by default in full room_tools()"
            );
            assert!(
                full_lazy.contains(&lazy_plugin_tool),
                "{lazy_plugin_tool} must be disclosed in full lazy list"
            );
            assert!(
                full.get(lazy_plugin_tool).is_some(),
                "{lazy_plugin_tool} must stay directly callable via ToolSet::get()"
            );
        }

        let full_before = ToolsList {
            tools: full.iter().map(to_info).collect(),
        };
        let mut full_after_list: Vec<ToolInfo> = full.iter_eager().map(to_info).collect();
        full_after_list.push(crate::mcp::flat::more_tools_info(&full_lazy));
        full_after_list.push(crate::mcp::flat::use_tool_info());
        let full_after = ToolsList {
            tools: full_after_list,
        };
        let full_before_bytes = serde_json::to_vec(&full_before).unwrap_or_default().len();
        let full_after_bytes = serde_json::to_vec(&full_after).unwrap_or_default().len();
        let full_saved = full_before_bytes.saturating_sub(full_after_bytes);
        println!(
            "FULL room_tools()+plugins before={} ({} bytes, ~{} tok) after={} ({} eager + 2 meta, {} bytes, ~{} tok) saved={} bytes (~{} tok)",
            full_before.tools.len(),
            full_before_bytes,
            full_before_bytes.div_ceil(4),
            full_after.tools.len(),
            full_eager.len(),
            full_after_bytes,
            full_after_bytes.div_ceil(4),
            full_saved,
            full_saved.div_ceil(4),
        );
        assert!(
            full_after_bytes * 100 <= full_before_bytes * 50,
            "expected >=50% full room+plugins byte reduction, got before={full_before_bytes} after={full_after_bytes}"
        );

        let without_move = room_tools().without(&[SESSION_MOVE]);
        assert!(without_move.get(SESSION_MOVE).is_none());
        assert!(
            !without_move
                .iter_lazy()
                .any(|tool| tool.name() == SESSION_MOVE)
        );
    }

    #[test]
    fn extend_lazy_preserves_eager_precedence_replaces_lazy_duplicates_and_keeps_get_callable() {
        struct StubTool {
            name: &'static str,
            description: &'static str,
        }

        impl AnyTool for StubTool {
            fn name(&self) -> &str {
                self.name
            }

            fn description(&self) -> &str {
                self.description
            }

            fn input_schema(&self) -> Value {
                serde_json::json!({ "type": "object", "properties": {} })
            }

            fn call<'a>(
                &'a self,
                _ctx: &'a ToolContext,
                _args: Value,
            ) -> BoxFuture<'a, Result<ToolOutput, ToolError>> {
                Box::pin(async { Ok(ToolOutput::text("ok")) })
            }
        }

        let mut set = ToolSet::with_lazy(
            vec![Box::new(StubTool {
                name: "eager_core",
                description: "original eager",
            })],
            vec![Box::new(StubTool {
                name: "lazy_core",
                description: "original lazy",
            })],
        );

        set.extend_lazy(vec![
            Box::new(StubTool {
                name: "eager_core",
                description: "shadow attempt",
            }),
            Box::new(StubTool {
                name: "lazy_core",
                description: "updated lazy",
            }),
            Box::new(StubTool {
                name: "plugin_lazy",
                description: "first plugin",
            }),
            Box::new(StubTool {
                name: "plugin_lazy",
                description: "second plugin",
            }),
        ]);

        let eager_names: Vec<&str> = set.iter_eager().map(AnyTool::name).collect();
        let lazy_names: Vec<&str> = set.iter_lazy().map(AnyTool::name).collect();
        assert_eq!(eager_names, vec!["eager_core"]);
        assert_eq!(lazy_names, vec!["lazy_core", "plugin_lazy"]);
        assert_eq!(
            set.get("eager_core").map(AnyTool::description),
            Some("original eager")
        );
        assert_eq!(
            set.get("lazy_core").map(AnyTool::description),
            Some("updated lazy")
        );
        assert_eq!(
            set.get("plugin_lazy").map(AnyTool::description),
            Some("second plugin")
        );

        let stripped = set.without(&["plugin_lazy"]);
        assert!(stripped.get("plugin_lazy").is_none());
        assert_eq!(
            stripped.iter_lazy().map(AnyTool::name).collect::<Vec<_>>(),
            vec!["lazy_core"]
        );
    }
}
