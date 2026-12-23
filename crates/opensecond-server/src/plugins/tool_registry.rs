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
    AnyTool, ToolContext, ToolError, ToolOutput, ToolSet, agent_tools, agent_worker_tools,
    family_tools, room_tools, runner_tools, worker_tools,
};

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
        // `agent_worker_tools` intentionally does not accept plugin tools and shadows owner
        // `"facts"` with agent-scoped `AgentFacts` (matching `agent_tools`), so exclude it from
        // the plugin collision set.
        for set in [
            room_tools(),
            worker_tools(true),
            family_tools(),
            runner_tools(),
        ] {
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
    #[must_use]
    pub(crate) fn room_tools(&self) -> ToolSet {
        let mut set = room_tools();
        let extra = self.tools_for_scope(ToolScope::Room);
        if !extra.is_empty() {
            set.extend(extra);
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

    /// Projects the owner worker `ToolSet` (core worker tools + [`ToolScope::Worker`] plugin tools).
    #[must_use]
    pub(crate) fn worker_tools(&self, ultra: bool) -> ToolSet {
        let mut set = worker_tools(ultra);
        let extra = self.tools_for_scope(ToolScope::Worker);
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

    /// Projects a configured agent worker `ToolSet` (owner-scoped [`ToolScope::Worker`] plugin
    /// tools are intentionally excluded so agent workers never read owner state).
    #[expect(
        clippy::unused_self,
        reason = "keeps projection method signature consistent with sibling ToolRegistry methods"
    )]
    #[must_use]
    pub(crate) fn agent_worker_tools(&self, ultra: bool) -> ToolSet {
        agent_worker_tools(ultra)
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
