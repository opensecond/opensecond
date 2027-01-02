//! Dynamic `ToolRegistry` unifying self-registered core MCP tools and plugin-registered tools.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock};

use futures_util::future::BoxFuture;
use opensecond_core::agents::{Agent, AgentTool, acts_as_owner};
use opensecond_plugin_sdk::{
    AnyPluginTool, PluginError, PluginToolContext, RegisteredPluginTool, ToolScope,
};
use serde_json::Value;

use crate::mcp::tools::{AnyTool, Tool, ToolContext, ToolError, ToolOutput, ToolSet, tool};

/// High-frequency everyday [`ToolScope::Room`] plugin tools advertised eagerly in `tools/list`.
///
/// Following an on-demand module loading model, the kernel (`ToolRegistry`) — not individual
/// plugins — enforces this allowlist so plugins cannot unilaterally inflate the eager MCP schema
/// budget. Every other [`ToolScope::Room`] plugin tool is appended lazily via
/// [`ToolSet::extend_lazy`], keeping it discoverable via `more_tools` / `use_tool` and 100%
/// directly callable via `tools/call`.
pub(crate) const EAGER_PLUGIN_ROOM_TOOLS: &[&str] = &[
    // Memory core
    "recall",
    "facts",
    "fact_set",
    "person_set",
    "fact_drop",
    // Calendar & Notes
    "calendar",
    "reminders",
    "add_event",
    "add_reminder",
    "notes",
    "note_search",
    // Tasks / Thread proposals
    "thread_propose",
    // Agents & Delegation
    "agents",
    "agent_reply",
    "agent_thread",
    "agent_send",
    "thread_delegate",
];

/// Endpoint projection scopes where a built-in core MCP tool can be registered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CoreToolScope {
    /// Owner room sessions (`/mcp/opensecond` and room `/mcp/hut`).
    Room,
    /// Family-member rooms.
    Family,
    /// Runner task sessions (`/mcp/runner`).
    Runner,
    /// Baseline tools always served to every configured agent room.
    AgentBase,
    /// Room tools a configured agent may opt into by listing their name.
    AgentOptInRoom,
    /// Bounded task sessions for a configured agent.
    AgentTask,
    /// Space-scoped external memory tools served on `/mcp/external`.
    ExternalMemory,
}

/// Exposure mode for tools registered in [`CoreToolScope::Room`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CoreToolExposure {
    Eager,
    Lazy,
}

/// Immutable shared catalog of built-in core MCP tools collected once at startup.
struct CoreTools {
    room_eager: Vec<Arc<dyn AnyTool>>,
    room_lazy: Vec<Arc<dyn AnyTool>>,
    room_by_name: HashMap<String, Arc<dyn AnyTool>>,
    family: Vec<Arc<dyn AnyTool>>,
    runner: Vec<Arc<dyn AnyTool>>,
    agent_base: Vec<Arc<dyn AnyTool>>,
    agent_base_names: Vec<String>,
    agent_base_set: HashSet<String>,
    agent_opt_in_room_by_name: HashMap<String, Arc<dyn AnyTool>>,
    agent_task: Vec<Arc<dyn AnyTool>>,
    external_memory: Vec<Arc<dyn AnyTool>>,
    collision_names: HashSet<String>,
}

impl std::fmt::Debug for CoreTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreTools")
            .field("room_eager", &self.room_eager.len())
            .field("room_lazy", &self.room_lazy.len())
            .field("family", &self.family.len())
            .field("runner", &self.runner.len())
            .field("agent_base", &self.agent_base.len())
            .field("agent_opt_in_room", &self.agent_opt_in_room_by_name.len())
            .field("agent_task", &self.agent_task.len())
            .field("external_memory", &self.external_memory.len())
            .field("collision_names", &self.collision_names.len())
            .finish_non_exhaustive()
    }
}

/// Registrar passed to each core MCP tool module to declare its tools and scopes.
#[derive(Debug, Default)]
pub(crate) struct CoreToolRegistrar {
    room_eager: Vec<Arc<dyn AnyTool>>,
    room_lazy: Vec<Arc<dyn AnyTool>>,
    family: Vec<Arc<dyn AnyTool>>,
    runner: Vec<Arc<dyn AnyTool>>,
    agent_base: Vec<Arc<dyn AnyTool>>,
    agent_opt_in_room: Vec<Arc<dyn AnyTool>>,
    agent_task: Vec<Arc<dyn AnyTool>>,
    external_memory: Vec<Arc<dyn AnyTool>>,
    seen_per_scope: HashSet<(CoreToolScope, String)>,
    #[cfg(test)]
    errors: Vec<PluginError>,
}

impl CoreToolRegistrar {
    /// Registers an eager [`CoreToolScope::Room`] tool plus any `extra_scopes`.
    pub(crate) fn register_room_eager<T: Tool>(&mut self, t: T, extra_scopes: &[CoreToolScope]) {
        let mut scopes = Vec::with_capacity(1 + extra_scopes.len());
        scopes.push(CoreToolScope::Room);
        scopes.extend_from_slice(extra_scopes);
        self.register_arc(Some(CoreToolExposure::Eager), &scopes, &tool(t));
    }

    /// Registers a deferred lazy [`CoreToolScope::Room`] tool plus any `extra_scopes`.
    pub(crate) fn register_room_lazy<T: Tool>(&mut self, t: T, extra_scopes: &[CoreToolScope]) {
        let mut scopes = Vec::with_capacity(1 + extra_scopes.len());
        scopes.push(CoreToolScope::Room);
        scopes.extend_from_slice(extra_scopes);
        self.register_arc(Some(CoreToolExposure::Lazy), &scopes, &tool(t));
    }

    /// Registers a non-Room core tool exclusively in `scopes`.
    pub(crate) fn register_scoped<T: Tool>(&mut self, scopes: &[CoreToolScope], t: T) {
        self.register_arc(None, scopes, &tool(t));
    }

    fn register_arc(
        &mut self,
        exposure: Option<CoreToolExposure>,
        scopes: &[CoreToolScope],
        entry: &Arc<dyn AnyTool>,
    ) {
        if let Err(err) = self.try_register_arc(exposure, scopes, entry) {
            tracing::error!(%err, "invalid core MCP tool registration");
            #[cfg(test)]
            self.errors.push(err);
        }
    }

    fn try_register_arc(
        &mut self,
        exposure: Option<CoreToolExposure>,
        scopes: &[CoreToolScope],
        entry: &Arc<dyn AnyTool>,
    ) -> Result<(), PluginError> {
        let name = entry.name().to_owned();
        if scopes.is_empty() {
            return Err(PluginError::ToolInvalid(format!(
                "core tool '{name}' must declare at least one scope"
            )));
        }
        for &scope in scopes {
            if !self.seen_per_scope.insert((scope, name.clone())) {
                return Err(PluginError::DuplicateTool(name));
            }
        }
        for &scope in scopes {
            match scope {
                CoreToolScope::Room => match exposure {
                    Some(CoreToolExposure::Eager) | None => {
                        self.room_eager.push(Arc::clone(entry));
                    }
                    Some(CoreToolExposure::Lazy) => self.room_lazy.push(Arc::clone(entry)),
                },
                CoreToolScope::Family => self.family.push(Arc::clone(entry)),
                CoreToolScope::Runner => self.runner.push(Arc::clone(entry)),
                CoreToolScope::AgentBase => self.agent_base.push(Arc::clone(entry)),
                CoreToolScope::AgentOptInRoom => self.agent_opt_in_room.push(Arc::clone(entry)),
                CoreToolScope::AgentTask => self.agent_task.push(Arc::clone(entry)),
                CoreToolScope::ExternalMemory => self.external_memory.push(Arc::clone(entry)),
            }
        }
        Ok(())
    }

    /// Freezes all registered core tools into an immutable [`CoreTools`] snapshot.
    fn build(self) -> CoreTools {
        let mut room_by_name = HashMap::with_capacity(self.room_eager.len() + self.room_lazy.len());
        for t in self.room_eager.iter().chain(self.room_lazy.iter()) {
            room_by_name.insert(t.name().to_owned(), Arc::clone(t));
        }

        let agent_base_names: Vec<String> = self
            .agent_base
            .iter()
            .map(|t| t.name().to_owned())
            .collect();
        let agent_base_set: HashSet<String> = agent_base_names.iter().cloned().collect();

        let agent_opt_in_room_by_name: HashMap<String, Arc<dyn AnyTool>> = self
            .agent_opt_in_room
            .into_iter()
            .map(|t| (t.name().to_owned(), t))
            .collect();

        // `agent_task_tools` and `agent_base` intentionally exclude plugin tools and shadow owner
        // `"facts"` / `"fact_set"` / `"fact_drop"` with agent-scoped variants, so keep only Room,
        // Family, and Runner (plus meta-tools) in the plugin collision set.
        let mut collision_names = HashSet::new();
        for t in self
            .room_eager
            .iter()
            .chain(self.room_lazy.iter())
            .chain(self.family.iter())
            .chain(self.runner.iter())
        {
            collision_names.insert(t.name().to_owned());
        }
        collision_names.insert(crate::mcp::flat::MORE_TOOLS.to_owned());
        collision_names.insert(crate::mcp::flat::USE_TOOL.to_owned());

        CoreTools {
            room_eager: self.room_eager,
            room_lazy: self.room_lazy,
            room_by_name,
            family: self.family,
            runner: self.runner,
            agent_base: self.agent_base,
            agent_base_names,
            agent_base_set,
            agent_opt_in_room_by_name,
            agent_task: self.agent_task,
            external_memory: self.external_memory,
            collision_names,
        }
    }
}

static CORE_TOOLS: OnceLock<Arc<CoreTools>> = OnceLock::new();

fn core_tools() -> &'static Arc<CoreTools> {
    CORE_TOOLS.get_or_init(|| {
        let mut registrar = CoreToolRegistrar::default();
        crate::mcp::tools::register_core_tools(&mut registrar);
        Arc::new(registrar.build())
    })
}

struct StoredPluginTool {
    plugin_id: String,
    scopes: Vec<ToolScope>,
    adapter: Arc<dyn AnyTool>,
}

#[derive(Default)]
struct PluginToolState {
    registered: Vec<StoredPluginTool>,
    known_per_scope: HashSet<(ToolScope, bool, String)>,
}

fn scope_key(scope: ToolScope, scopes: &[ToolScope], name: &str) -> (ToolScope, bool, String) {
    // Distinguish owner-worker tools (`ToolScope::Worker` without `ToolScope::Agent`, such as
    // owner `memory` `"facts"`) from configured-agent worker tools (`ToolScope::Agent` +
    // `ToolScope::Worker`, such as `agents` `"facts"`).
    let is_agent_worker = scope == ToolScope::Worker && scopes.contains(&ToolScope::Agent);
    (scope, is_agent_worker, name.to_owned())
}

/// Dynamic tool registry unifying core `ToolSet` projections with plugin MCP tools while
/// rejecting duplicate tool names deterministically at startup.
#[derive(Clone)]
pub struct ToolRegistry {
    core: Arc<CoreTools>,
    state: Arc<RwLock<PluginToolState>>,
}

impl std::fmt::Debug for ToolRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let plugin_count = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .registered
            .len();
        f.debug_struct("ToolRegistry")
            .field("core_count", &self.core.collision_names.len())
            .field("plugin_count", &plugin_count)
            .finish()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRegistry {
    /// Initializes a registry seeded with every dynamically registered core tool.
    #[must_use]
    pub fn new() -> Self {
        Self {
            core: Arc::clone(core_tools()),
            state: Arc::default(),
        }
    }

    /// Baseline tool names always granted to every configured agent room (lock-free, static).
    #[must_use]
    pub(crate) fn core_agent_base_names() -> &'static [String] {
        &core_tools().agent_base_names
    }

    /// Live plugin-registered tool names granted in [`ToolScope::Agent`].
    #[must_use]
    pub(crate) fn agent_scope_tool_names(&self) -> Vec<String> {
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .registered
            .iter()
            .filter(|entry| entry.scopes.contains(&ToolScope::Agent))
            .map(|entry| entry.adapter.name().to_owned())
            .collect()
    }

    /// Returns a built-in [`CoreToolScope::Room`] tool (eager or lazy) by name in O(1).
    #[must_use]
    pub(crate) fn core_room_tool(&self, name: &str) -> Option<Arc<dyn AnyTool>> {
        self.core.room_by_name.get(name).cloned()
    }

    /// Registers plugin tools, rejecting any name colliding with a core tool or an already
    /// registered plugin tool.
    ///
    /// # Errors
    ///
    /// [`PluginError::DuplicateTool`] on collision.
    pub fn register_plugin_tools(
        &self,
        tools: Vec<RegisteredPluginTool>,
    ) -> Result<(), PluginError> {
        if tools.is_empty() {
            return Ok(());
        }
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let mut incoming = HashSet::with_capacity(tools.len());
        for entry in &tools {
            let name = entry.tool.name();
            if name == crate::mcp::flat::MORE_TOOLS || name == crate::mcp::flat::USE_TOOL {
                return Err(PluginError::DuplicateTool(name.to_owned()));
            }
            for &scope in &entry.scopes {
                let collides_core = matches!(
                    scope,
                    ToolScope::Room | ToolScope::Family | ToolScope::Runner
                ) && self.core.collision_names.contains(name);
                let key = scope_key(scope, &entry.scopes, name);
                if collides_core || guard.known_per_scope.contains(&key) || !incoming.insert(key) {
                    return Err(PluginError::DuplicateTool(name.to_owned()));
                }
            }
        }

        guard.known_per_scope.extend(incoming);
        for entry in tools {
            guard.registered.push(StoredPluginTool {
                plugin_id: entry.plugin_id,
                scopes: entry.scopes,
                adapter: Arc::new(PluginToolAdapter { inner: entry.tool }),
            });
        }
        Ok(())
    }

    /// Removes every registered tool owned by `plugin_id` (used when disabling or uninstalling
    /// a dynamic plugin).
    pub fn unregister_plugin(&self, plugin_id: &str) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let removed_keys: Vec<(ToolScope, bool, String)> = guard
            .registered
            .iter()
            .filter(|entry| entry.plugin_id == plugin_id)
            .flat_map(|entry| {
                let name = entry.adapter.name();
                entry
                    .scopes
                    .iter()
                    .map(|&scope| scope_key(scope, &entry.scopes, name))
                    .collect::<Vec<_>>()
            })
            .collect();
        guard
            .registered
            .retain(|entry| entry.plugin_id != plugin_id);
        for key in removed_keys {
            guard.known_per_scope.remove(&key);
        }
    }

    fn tools_for_scope(&self, scope: ToolScope) -> Vec<Arc<dyn AnyTool>> {
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .registered
            .iter()
            .filter(|entry| entry.scopes.contains(&scope))
            .map(|entry| Arc::clone(&entry.adapter))
            .collect()
    }

    /// Projects the full owner room `ToolSet` (core room tools + [`ToolScope::Room`] plugin tools).
    ///
    /// Plugin tools in [`EAGER_PLUGIN_ROOM_TOOLS`] are appended eagerly; all other room plugin
    /// tools are appended lazily via [`ToolSet::extend_lazy`] so they stay behind
    /// `more_tools` / `use_tool` while remaining directly callable via `tools/call`.
    #[must_use]
    pub(crate) fn room_tools(&self) -> ToolSet {
        let mut set = ToolSet::with_lazy(self.core.room_eager.clone(), self.core.room_lazy.clone());
        let extra = self.tools_for_scope(ToolScope::Room);
        if !extra.is_empty() {
            let (eager, lazy): (Vec<_>, Vec<_>) = extra
                .into_iter()
                .partition(|tool| EAGER_PLUGIN_ROOM_TOOLS.contains(&tool.name()));
            if !eager.is_empty() {
                set.extend(eager);
            }
            if !lazy.is_empty() {
                set.extend_lazy(lazy);
            }
        }
        set
    }

    /// Projects the family room `ToolSet` (core family tools + [`ToolScope::Family`] plugin tools).
    #[must_use]
    pub(crate) fn family_tools(&self) -> ToolSet {
        let mut set = ToolSet::new(self.core.family.clone());
        let extra = self.tools_for_scope(ToolScope::Family);
        if !extra.is_empty() {
            set.extend(extra);
        }
        set
    }

    /// Projects the runner session `ToolSet` (core runner tools + [`ToolScope::Runner`] plugin tools).
    #[must_use]
    pub(crate) fn runner_tools(&self) -> ToolSet {
        let mut set = ToolSet::new(self.core.runner.clone());
        let extra = self.tools_for_scope(ToolScope::Runner);
        if !extra.is_empty() {
            set.extend(extra);
        }
        set
    }

    /// Projects a configured agent room `ToolSet` (baseline core agent tools + opted-in room/task
    /// tools + [`ToolScope::Agent`] plugin tools).
    #[must_use]
    pub(crate) fn agent_tools(&self, agent: &Agent, listed: &[AgentTool]) -> ToolSet {
        let mut tools = self.core.agent_base.clone();
        for listed in listed {
            let AgentTool::Server { name } = listed else {
                continue;
            };
            let name = name.as_str();
            if acts_as_owner(name) {
                tracing::warn!(agent = %agent.id, tool = name, "a tool that acts as the owner is never an agent's");
            } else if let Some(room_tool) = self.core.agent_opt_in_room_by_name.get(name) {
                tools.push(Arc::clone(room_tool));
            } else if !self.core.agent_base_set.contains(name) {
                tracing::warn!(agent = %agent.id, tool = name, "a tool that reaches past the agent's own room is not served to it");
            }
        }
        let mut set = ToolSet::new(tools);
        let extra = self.tools_for_scope(ToolScope::Agent);
        if !extra.is_empty() {
            set.extend(extra);
        }
        set
    }

    /// Projects a configured agent bounded task `ToolSet` (owner-scoped plugin tools are excluded;
    /// plugin tools explicitly marked with both [`ToolScope::Agent`] and [`ToolScope::Worker`],
    /// such as agent-scoped `facts`, are included).
    #[must_use]
    pub(crate) fn agent_task_tools(&self) -> ToolSet {
        let mut set = ToolSet::new(self.core.agent_task.clone());
        let extra = {
            let guard = self
                .state
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .registered
                .iter()
                .filter(|entry| {
                    entry.scopes.contains(&ToolScope::Agent)
                        && entry.scopes.contains(&ToolScope::Worker)
                })
                .map(|entry| Arc::clone(&entry.adapter))
                .collect::<Vec<_>>()
        };
        if !extra.is_empty() {
            set.extend(extra);
        }
        set
    }

    /// Projects the Space-scoped external memory `ToolSet` served on `/mcp/external`.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn external_memory_tools(&self) -> ToolSet {
        ToolSet::new(self.core.external_memory.clone())
    }

    /// Projects the `/mcp/external` `ToolSet`: room tools in `allowed_room_tools` plus the
    /// Space-scoped external memory tools.
    #[must_use]
    pub(crate) fn external_tools(&self, allowed_room_tools: &[&str]) -> ToolSet {
        let mut tools: Vec<Arc<dyn AnyTool>> = self
            .room_tools()
            .into_all_tools()
            .into_iter()
            .filter(|tool| allowed_room_tools.contains(&tool.name()))
            .collect();
        tools.extend(self.core.external_memory.iter().cloned());
        ToolSet::new(tools)
    }

    /// Ensures `send_file` is present in `set` (for hut task-thread workers that can pull files
    /// from their hut).
    #[must_use]
    pub(crate) fn with_send_file(&self, set: ToolSet) -> ToolSet {
        if let Some(send_file) = self.core_room_tool("send_file") {
            set.with_tool(send_file)
        } else {
            set
        }
    }

    /// Appends registered tools owned by `plugin_id` (across any scope) that are not already in
    /// `set`. Deduplicates by tool name while preserving existing tools in `set`.
    #[must_use]
    pub(crate) fn with_plugin_tools(&self, mut set: ToolSet, plugin_id: &str) -> ToolSet {
        let extra = {
            let guard = self
                .state
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .registered
                .iter()
                .filter(|entry| entry.plugin_id == plugin_id)
                .map(|entry| Arc::clone(&entry.adapter))
                .collect::<Vec<_>>()
        };
        for tool in extra {
            if set.get(tool.name()).is_none() {
                set = set.with_tool(tool);
            }
        }
        set
    }
}

struct PluginToolAdapter {
    inner: Arc<dyn AnyPluginTool>,
}

impl std::fmt::Debug for PluginToolAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PluginToolAdapter")
            .field(&self.inner.name())
            .finish()
    }
}

impl AnyTool for PluginToolAdapter {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn description(&self) -> &str {
        self.inner.description()
    }

    fn input_schema(&self) -> Value {
        self.inner.input_schema()
    }

    fn call<'a>(
        &'a self,
        ctx: &'a ToolContext,
        args: Value,
    ) -> BoxFuture<'a, Result<ToolOutput, ToolError>> {
        let plugin_ctx = PluginToolContext {
            room: ctx.room,
            worker: ctx.worker,
            session: ctx.session.clone(),
            runner: ctx.runner,
            hut: ctx.hut.clone(),
            inbound_space: ctx.inbound_space,
            actor_agent_id: ctx.identity.as_ref().map(|id| id.actor_agent_id.clone()),
        };
        Box::pin(async move {
            let output = self
                .inner
                .call(&plugin_ctx, args)
                .await
                .map_err(|err| match err {
                    PluginError::ToolInvalid(msg) => ToolError::Invalid(msg),
                    PluginError::ToolRefused(msg) => map_refused_to_tool_error(msg),
                    other => ToolError::Failed(Box::new(other)),
                })?;
            Ok(ToolOutput {
                content: output.content,
                is_error: output.is_error,
            })
        })
    }
}

/// Maps coded 403 refusal messages emitted across the `PluginError::ToolRefused` boundary back to
/// [`ToolError::Forbidden`] so HTTP MCP returns `403` with the exact wire error `code`.
fn map_refused_to_tool_error(msg: String) -> ToolError {
    const FORBIDDEN_CODES: &[&str] = &[
        "human_owner_required",
        "external_delegation_forbidden",
        "agent_disabled",
        "principal_boundary_denied",
        "roster_containment_denied",
    ];
    for &code in FORBIDDEN_CODES {
        if let Some(rest) = msg.strip_prefix(&format!("{code}: ")) {
            return ToolError::Forbidden {
                code,
                message: rest.to_owned(),
            };
        }
    }
    ToolError::Refused(msg)
}

#[cfg(test)]
mod tests {
    use opensecond_plugin_sdk::{
        Capability, NoPluginArgs, PluginManifest, PluginTool, PluginToolOutput, PluginToolRegistrar,
    };

    use super::*;

    #[derive(Debug)]
    struct TestPluginTool(&'static str);

    impl PluginTool for TestPluginTool {
        type Args = NoPluginArgs;

        fn name(&self) -> &'static str {
            self.0
        }

        fn description(&self) -> &'static str {
            "test plugin tool"
        }

        fn call<'a>(
            &'a self,
            _ctx: &'a PluginToolContext,
            _args: Self::Args,
        ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
            Box::pin(async { Ok(PluginToolOutput::text("ok")) })
        }
    }

    #[test]
    fn room_plugin_tools_are_lazy_unless_kernel_allowlisted_while_other_scopes_stay_eager() {
        use std::borrow::Cow;

        let manifest = PluginManifest {
            id: Cow::Borrowed("test-lazy-scope"),
            name: Cow::Borrowed("Test Lazy Scope"),
            version: Cow::Borrowed("0.1.0"),
            description: Cow::Borrowed("test"),
            capabilities: Cow::Borrowed(&[Capability::RegisterTools]),
            hooks: Cow::Borrowed(&[]),
            migrations: Cow::Borrowed(&[]),
            ui_slots: Cow::Borrowed(&[]),
            settings_schema: None,
            default_enabled: true,
        };
        let mut registrar = PluginToolRegistrar::new(&manifest);
        registrar
            .register(
                &[ToolScope::Room, ToolScope::Family],
                TestPluginTool("recall"),
            )
            .unwrap();
        registrar
            .register(&[ToolScope::Room], TestPluginTool("custom_plugin_tool"))
            .unwrap();
        registrar
            .register(&[ToolScope::Family], TestPluginTool("family_only_tool"))
            .unwrap();
        registrar
            .register(&[ToolScope::Runner], TestPluginTool("runner_only_tool"))
            .unwrap();
        registrar
            .register(&[ToolScope::Agent], TestPluginTool("agent_only_tool"))
            .unwrap();

        let registry = ToolRegistry::new();
        registry
            .register_plugin_tools(registrar.into_tools())
            .unwrap();

        let room = registry.room_tools();
        assert!(room.iter_eager().any(|t| t.name() == "recall"));
        assert!(!room.iter_lazy().any(|t| t.name() == "recall"));
        assert!(!room.iter_eager().any(|t| t.name() == "custom_plugin_tool"));
        assert!(room.iter_lazy().any(|t| t.name() == "custom_plugin_tool"));
        assert!(room.get("custom_plugin_tool").is_some());

        let family = registry.family_tools();
        assert!(family.iter_eager().any(|t| t.name() == "recall"));
        assert!(family.iter_eager().any(|t| t.name() == "family_only_tool"));
        assert!(!family.has_lazy());

        let runner = registry.runner_tools();
        assert!(runner.iter_eager().any(|t| t.name() == "runner_only_tool"));
        assert!(!runner.has_lazy());

        let agent = registry.agent_tools(&Agent::main(), &[]);
        assert!(agent.iter_eager().any(|t| t.name() == "agent_only_tool"));
        assert!(!agent.has_lazy());
    }

    #[test]
    fn core_tools_register_without_errors() {
        let mut reg = CoreToolRegistrar::default();
        crate::mcp::tools::register_core_tools(&mut reg);
        assert!(reg.errors.is_empty(), "core tool errors: {:?}", reg.errors);
    }

    #[test]
    fn core_registrar_rejects_duplicate_within_scope_and_allows_cross_scope() {
        struct StubCoreTool {
            name: &'static str,
            description: &'static str,
        }

        impl AnyTool for StubCoreTool {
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

        let mut reg = CoreToolRegistrar::default();
        let first: Arc<dyn AnyTool> = Arc::new(StubCoreTool {
            name: "dup",
            description: "stub core tool",
        });
        let second: Arc<dyn AnyTool> = Arc::new(StubCoreTool {
            name: "dup",
            description: "stub core tool",
        });
        reg.try_register_arc(
            Some(CoreToolExposure::Eager),
            &[CoreToolScope::Room],
            &first,
        )
        .unwrap();
        // Cross-scope registration with the same name is allowed (e.g. Runner overrides).
        reg.try_register_arc(None, &[CoreToolScope::Runner], &second)
            .unwrap();
        // Duplicate in the same scope fails deterministically.
        let err = reg
            .try_register_arc(Some(CoreToolExposure::Lazy), &[CoreToolScope::Room], &first)
            .unwrap_err();
        assert!(matches!(err, PluginError::DuplicateTool(ref name) if name == "dup"));
    }

    #[test]
    fn core_projections_share_arcs_and_expose_helpers() {
        let registry = ToolRegistry::new();
        let base_names = ToolRegistry::core_agent_base_names();
        assert!(base_names.iter().any(|name| name == "approval_request"));
        assert!(base_names.iter().any(|name| name == "room_send"));
        let first = registry.core_room_tool("send_file").unwrap();
        let second = registry.core_room_tool("send_file").unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(registry.core_room_tool("missing_tool").is_none());

        let base = registry.agent_task_tools();
        assert!(base.get("send_file").is_none());
        let with_file = registry.with_send_file(base);
        assert!(with_file.get("send_file").is_some());
        let count_before = with_file.iter().count();
        let with_file_again = registry.with_send_file(with_file);
        assert_eq!(with_file_again.iter().count(), count_before);

        let ext = registry.external_tools(&["rooms", "nonexistent"]);
        assert!(ext.get("rooms").is_some());
        assert!(ext.get("memory_profile").is_some());
        assert!(ext.get("nonexistent").is_none());
    }
}
