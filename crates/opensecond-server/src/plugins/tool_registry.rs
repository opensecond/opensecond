//! Dynamic `ToolRegistry` unifying built-in core tools and plugin-registered MCP tools.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use futures_util::future::BoxFuture;
use opensecond_core::agents::{Agent, AgentTool};
use opensecond_plugin_sdk::{
    AnyPluginTool, PluginError, PluginToolContext, RegisteredPluginTool, ToolScope,
};
use serde_json::Value;

use crate::mcp::tools::{
    AnyTool, ToolContext, ToolError, ToolOutput, ToolSet, agent_task_tools, agent_tools,
    family_tools, room_tools, runner_tools,
};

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
];

#[derive(Default)]
struct PluginToolState {
    registered: Vec<RegisteredPluginTool>,
    known_names: HashSet<String>,
}

/// Dynamic tool registry unifying core `ToolSet` projections with plugin MCP tools while
/// rejecting duplicate tool names deterministically at startup.
#[derive(Clone)]
pub struct ToolRegistry {
    core_names: HashSet<String>,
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
            .field("core_count", &self.core_names.len())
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
    /// Initializes a registry seeded with every built-in core tool name.
    #[must_use]
    pub fn new() -> Self {
        let mut core_names = HashSet::new();
        // `agent_task_tools` intentionally does not accept plugin tools and shadows owner
        // `"facts"` with agent-scoped `AgentFacts` (matching `agent_tools`), so exclude it from
        // the plugin collision set.
        for set in [room_tools(), family_tools(), runner_tools()] {
            for t in set.iter() {
                core_names.insert(t.name().to_owned());
            }
        }
        core_names.insert(crate::mcp::flat::MORE_TOOLS.to_owned());
        core_names.insert(crate::mcp::flat::USE_TOOL.to_owned());
        Self {
            core_names,
            state: Arc::default(),
        }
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
            if self.core_names.contains(name)
                || guard.known_names.contains(name)
                || !incoming.insert(name.to_owned())
            {
                return Err(PluginError::DuplicateTool(name.to_owned()));
            }
        }

        guard.known_names.extend(incoming);
        guard.registered.extend(tools);
        Ok(())
    }

    /// Removes every registered tool owned by `plugin_id` (used when disabling or uninstalling
    /// a dynamic plugin).
    pub fn unregister_plugin(&self, plugin_id: &str) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let removed_names: Vec<String> = guard
            .registered
            .iter()
            .filter(|entry| entry.plugin_id == plugin_id)
            .map(|entry| entry.tool.name().to_owned())
            .collect();
        guard
            .registered
            .retain(|entry| entry.plugin_id != plugin_id);
        for name in removed_names {
            guard.known_names.remove(&name);
        }
    }

    fn tools_for_scope(&self, scope: ToolScope) -> Vec<Box<dyn AnyTool>> {
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .registered
            .iter()
            .filter(|entry| entry.scopes.contains(&scope))
            .map(|entry| {
                Box::new(PluginToolAdapter {
                    inner: Arc::clone(&entry.tool),
                }) as Box<dyn AnyTool>
            })
            .collect()
    }

    /// Projects the full owner room `ToolSet` (core room tools + [`ToolScope::Room`] plugin tools).
    ///
    /// Plugin tools in [`EAGER_PLUGIN_ROOM_TOOLS`] are appended eagerly; all other room plugin
    /// tools are appended lazily via [`ToolSet::extend_lazy`] so they stay behind
    /// `more_tools` / `use_tool` while remaining directly callable via `tools/call`.
    #[must_use]
    pub(crate) fn room_tools(&self) -> ToolSet {
        let mut set = room_tools();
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
        let mut set = family_tools();
        let extra = self.tools_for_scope(ToolScope::Family);
        if !extra.is_empty() {
            set.extend(extra);
        }
        set
    }

    /// Projects the runner session `ToolSet` (core runner tools + [`ToolScope::Runner`] plugin tools).
    #[must_use]
    pub(crate) fn runner_tools(&self) -> ToolSet {
        let mut set = runner_tools();
        let extra = self.tools_for_scope(ToolScope::Runner);
        if !extra.is_empty() {
            set.extend(extra);
        }
        set
    }

    /// Projects a configured agent room `ToolSet` (core agent tools + [`ToolScope::Agent`] plugin tools).
    #[must_use]
    pub(crate) fn agent_tools(&self, agent: &Agent, listed: &[AgentTool]) -> ToolSet {
        let mut set = agent_tools(agent, listed);
        let extra = self.tools_for_scope(ToolScope::Agent);
        if !extra.is_empty() {
            set.extend(extra);
        }
        set
    }

    /// Projects a configured agent bounded task `ToolSet` (owner-scoped plugin tools are excluded).
    #[expect(
        clippy::unused_self,
        reason = "keeps projection method signature consistent with sibling ToolRegistry methods"
    )]
    #[must_use]
    pub(crate) fn agent_task_tools(&self) -> ToolSet {
        agent_task_tools()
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
                    PluginError::ToolRefused(msg) => ToolError::Refused(msg),
                    other => ToolError::Failed(Box::new(other)),
                })?;
            Ok(ToolOutput {
                content: output.content,
                is_error: output.is_error,
            })
        })
    }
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
}
