//! Plugin MCP tool trait, scope definitions, standalone schema builder, and `PluginToolRegistrar`.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_api::mcp::Content;
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PluginError;
use crate::manifest::{Capability, PluginManifest};

/// MCP endpoint scopes where a plugin tool can be exposed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolScope {
    /// Owner room sessions (`/mcp/opensecond` and room `/mcp/hut`).
    ///
    /// Room-scoped plugin tools are loaded lazily by default (disclosed via `more_tools` /
    /// `use_tool` and directly callable via `tools/call`); only tools explicitly allowlisted by
    /// the server's `ToolRegistry` are advertised eagerly in `tools/list`.
    Room,
    /// Runner task sessions (`/mcp/runner`).
    Runner,
    /// Family-member rooms.
    Family,
    /// Configured agent rooms (`/mcp/opensecond` when owned by an agent).
    Agent,
    /// Task worker sessions (`/mcp/worker` and task `/mcp/hut`).
    Worker,
}

impl ToolScope {
    /// Canonical `snake_case` scope name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Room => "room",
            Self::Runner => "runner",
            Self::Family => "family",
            Self::Agent => "agent",
            Self::Worker => "worker",
        }
    }

    /// Parses a `snake_case` tool scope name.
    #[must_use]
    pub fn from_str_name(value: &str) -> Option<Self> {
        match value {
            "room" => Some(Self::Room),
            "runner" => Some(Self::Runner),
            "family" => Some(Self::Family),
            "agent" => Some(Self::Agent),
            "worker" => Some(Self::Worker),
            _ => None,
        }
    }
}

/// Execution context supplied when a plugin MCP tool is invoked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginToolContext {
    /// Room associated with the calling session.
    pub room: RoomId,
    /// Worker task identifier when invoked by a task worker.
    pub worker: Option<TaskId>,
    /// Runner session identifier when supplied via header.
    pub session: Option<String>,
    /// Whether the call arrived on `/mcp/runner`.
    pub runner: bool,
    /// Runner hut machine label when invoked via `/mcp/hut`.
    pub hut: Option<String>,
    /// Space selected by an external `/mcp/external` caller, when applicable.
    pub inbound_space: Option<opensecond_core::SpaceId>,
    /// Verified calling Agent principal (`ExecutionIdentity::actor_agent_id`), when known.
    pub actor_agent_id: Option<opensecond_core::agents::AgentId>,
}

/// Result returned by a plugin MCP tool invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginToolOutput {
    /// Content blocks rendered to the calling agent.
    pub content: Vec<Content>,
    /// Marks the result as an error (`isError: true` in MCP JSON-RPC).
    pub is_error: bool,
}

impl PluginToolOutput {
    /// Creates a plain-text success output.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![Content::text(text)],
            is_error: false,
        }
    }

    /// Creates a plain-text error output (`is_error = true`).
    #[must_use]
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            content: vec![Content::text(text)],
            is_error: true,
        }
    }

    /// Serializes `value` as pretty-printed JSON text.
    ///
    /// # Errors
    ///
    /// [`PluginError::ToolFailed`] if serialization fails.
    pub fn json(value: &impl Serialize) -> Result<Self, PluginError> {
        serde_json::to_string_pretty(value)
            .map(Self::text)
            .map_err(|err| PluginError::ToolFailed(err.to_string()))
    }
}

/// Empty argument struct for tools taking no parameters.
#[derive(Clone, Copy, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub struct NoPluginArgs {}

/// Typed MCP tool implemented by a plugin.
pub trait PluginTool: Send + Sync + fmt::Debug + 'static {
    /// Deserialized, `garde`-validated, and `utoipa`-documented argument type.
    type Args: DeserializeOwned + utoipa::ToSchema + Validate<Context = ()> + Send;

    /// Unique wire tool name.
    fn name(&self) -> &'static str;

    /// Tool description exposed to agents in `tools/list`.
    fn description(&self) -> &'static str;

    /// Executes the tool for `ctx` and validated `args`.
    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>>;
}

/// Type-erased plugin MCP tool stored in `ToolRegistry`.
pub trait AnyPluginTool: Send + Sync + fmt::Debug {
    /// Wire tool name.
    fn name(&self) -> &str;

    /// Description exposed to agents.
    fn description(&self) -> &str;

    /// Standalone JSON Schema object for the tool's arguments.
    fn input_schema(&self) -> Value;

    /// Validates JSON `args` and executes the tool.
    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Value,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>>;
}

struct TypedPluginTool<T>(T);

impl<T: PluginTool> fmt::Debug for TypedPluginTool<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("PluginTool").field(&self.0.name()).finish()
    }
}

impl<T: PluginTool> AnyPluginTool for TypedPluginTool<T> {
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
        ctx: &'a PluginToolContext,
        args: Value,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let parsed: T::Args = serde_json::from_value(args)
                .map_err(|err| PluginError::ToolInvalid(err.to_string()))?;
            parsed.validate().map_err(|report| {
                PluginError::ToolInvalid(
                    report
                        .iter()
                        .map(|(path, err)| format!("{path}: {err}"))
                        .collect::<Vec<_>>()
                        .join("; "),
                )
            })?;
            self.0.call(ctx, parsed).await
        })
    }
}

const COMPONENTS: &str = "#/components/schemas/";
const DEFS: &str = "#/$defs/";

fn input_schema<T: utoipa::ToSchema>() -> Value {
    let mut schema = serde_json::to_value(T::schema()).unwrap_or(Value::Null);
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
                .filter_map(|(name, s)| serde_json::to_value(s).ok().map(|v| (name, v)))
                .collect();
            object.insert("$defs".to_owned(), Value::Object(defs));
        }
    } else {
        schema = serde_json::json!({ "type": "object", "properties": {} });
    }
    point_refs_at_defs(&mut schema);
    schema
}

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

/// Plugin tool registration entry ready to hand to `ToolRegistry`.
#[derive(Clone, Debug)]
pub struct RegisteredPluginTool {
    /// Owning plugin identifier.
    pub plugin_id: String,
    /// Scopes where this tool is exposed.
    pub scopes: Vec<ToolScope>,
    /// Type-erased tool implementation.
    pub tool: Arc<dyn AnyPluginTool>,
}

/// Capability-checked tool registrar passed to [`crate::plugin::OpenSecondPlugin::register_tools`].
#[derive(Debug)]
pub struct PluginToolRegistrar<'a> {
    manifest: &'a PluginManifest,
    seen_names: HashSet<String>,
    tools: Vec<RegisteredPluginTool>,
}

impl<'a> PluginToolRegistrar<'a> {
    /// Creates a registrar bounded by `manifest`.
    #[must_use]
    pub fn new(manifest: &'a PluginManifest) -> Self {
        Self {
            manifest,
            seen_names: HashSet::new(),
            tools: Vec::new(),
        }
    }

    /// Registers a statically typed tool under the specified `scopes` (requires
    /// [`Capability::RegisterTools`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`], [`PluginError::ToolInvalid`], or [`PluginError::DuplicateTool`].
    pub fn register<T: PluginTool>(
        &mut self,
        scopes: &[ToolScope],
        tool: T,
    ) -> Result<(), PluginError> {
        self.register_dynamic(scopes, Arc::new(TypedPluginTool(tool)))
    }

    /// Registers a dynamically constructed [`AnyPluginTool`] under `scopes` (requires
    /// [`Capability::RegisterTools`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::CapabilityDenied`], [`PluginError::ToolInvalid`], or [`PluginError::DuplicateTool`].
    pub fn register_dynamic(
        &mut self,
        scopes: &[ToolScope],
        tool: Arc<dyn AnyPluginTool>,
    ) -> Result<(), PluginError> {
        if !self.manifest.has_capability(Capability::RegisterTools) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability: Capability::RegisterTools,
            });
        }
        let name = tool.name().to_owned();
        if scopes.is_empty() {
            return Err(PluginError::ToolInvalid(format!(
                "tool '{name}' must declare at least one scope",
            )));
        }
        if name.trim().is_empty() {
            return Err(PluginError::ToolInvalid(
                "plugin tool name cannot be empty".to_owned(),
            ));
        }
        if !self.seen_names.insert(name.clone()) {
            return Err(PluginError::DuplicateTool(name));
        }
        self.tools.push(RegisteredPluginTool {
            plugin_id: self.manifest.id.to_string(),
            scopes: scopes.to_vec(),
            tool,
        });
        Ok(())
    }

    /// Convenience helper registering a tool exclusively in [`ToolScope::Room`].
    ///
    /// Room-scoped plugin tools are exposed lazily by default (via `more_tools` / `use_tool` and
    /// direct `tools/call`) unless explicitly allowlisted as eager by the kernel `ToolRegistry`.
    ///
    /// # Errors
    ///
    /// Same as [`Self::register`].
    pub fn register_room_tool<T: PluginTool>(&mut self, tool: T) -> Result<(), PluginError> {
        self.register(&[ToolScope::Room], tool)
    }

    /// Consumes the registrar and yields collected tools.
    #[must_use]
    pub fn into_tools(self) -> Vec<RegisteredPluginTool> {
        self.tools
    }
}
