//! [`OpenSecondPlugin`] implementation (`ExternalPluginAdapter`) bridging out-of-process loopback
//! HTTP lifecycle hooks, `/health`, and MCP `tools/call` endpoints (`ADR 0042` Phase 3).

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::future::BoxFuture;
use opensecond_api::mcp::{CallToolResult, Content, JSONRPC, RpcRequest, RpcResponse, methods};
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, Capability, ContextFrame, HookKind, HookRegistrar,
    KernelEventPublisher, OnSignalEventHook, OnTaskEventHook, OpenSecondPlugin, PluginContext,
    PluginError, PluginHealth, PluginHealthStatus, PluginManifest, PluginToolContext,
    PluginToolOutput, PluginToolRegistrar, SignalEvent, TaskLifecycleEvent, TurnCompletedEvent,
    TurnContextInput,
};
use reqwest::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use url::Url;

use crate::convert::timestamp_to_api;
use crate::plugins::external::protocol::{ValidatedExternalManifest, ValidatedExternalTool};
use crate::plugins::external::ssrf::{
    ExternalPluginError, MAX_HOOK_BYTES, MAX_MANIFEST_BYTES, MAX_MCP_BYTES, build_loopback_client,
    join_endpoint_path, send_bounded,
};
use crate::plugins::hook_bus::BEFORE_TURN_PER_PLUGIN_TIMEOUT;

const MAX_CONTEXT_FRAMES: usize = 8;
const MAX_FRAME_CONTENT_CHARS: usize = 8192;
const STANDARD_HOOK_TIMEOUT: Duration = Duration::from_secs(2);
const MCP_TOOL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExternalContextFrameWire {
    id: String,
    #[serde(default)]
    priority: u16,
    #[serde(default, alias = "estimated_tokens")]
    estimated_tokens: Option<u32>,
    content: String,
    #[serde(default = "default_ttl", alias = "ttl_turns")]
    ttl_turns: u8,
    #[serde(default)]
    attributions: Vec<opensecond_api::chat::MemoryAttribution>,
}

const fn default_ttl() -> u8 {
    1
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExternalPluginEventWire {
    topic: String,
    #[serde(default)]
    payload: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BeforeTurnResponseWire {
    #[serde(default)]
    frames: Vec<ExternalContextFrameWire>,
    #[serde(default)]
    events: Vec<ExternalPluginEventWire>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExternalHealthWire {
    status: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    last_error: Option<String>,
}

#[derive(Debug)]
struct AdapterInner {
    id: String,
    manifest: PluginManifest,
    endpoint_url: Url,
    mcp_endpoint_url: Option<Url>,
    tools: Vec<ValidatedExternalTool>,
    config: Value,
    capabilities_approved: bool,
    enabled: bool,
    fast_client: Client,
    standard_client: Client,
    mcp_client: Client,
    events: OnceLock<KernelEventPublisher>,
    rpc_seq: AtomicU64,
}

/// Out-of-process microkernel plugin adapter implementing [`OpenSecondPlugin`] over loopback HTTP
/// and local MCP (`ADR 0042` Phase 3).
#[derive(Clone, Debug)]
pub struct ExternalPluginAdapter {
    inner: Arc<AdapterInner>,
}

impl ExternalPluginAdapter {
    /// Builds an [`ExternalPluginAdapter`] from a validated manifest, explicit approval state,
    /// approved capability wire list, and persisted configuration.
    ///
    /// # Errors
    ///
    /// [`ExternalPluginError`] when loopback HTTP clients cannot be initialized.
    pub(crate) fn new(
        validated: &ValidatedExternalManifest,
        endpoint_url: Url,
        approved_capabilities: &[String],
        capabilities_approved: bool,
        enabled: bool,
        config: Value,
        before_turn_timeout: Duration,
    ) -> Result<Self, ExternalPluginError> {
        let active_approved = if capabilities_approved {
            approved_capabilities
        } else {
            &[]
        };
        let sdk_manifest = validated.to_approved_sdk_manifest(active_approved);
        let tools = if sdk_manifest.has_capability(Capability::RegisterTools) {
            validated.tools.clone()
        } else {
            Vec::new()
        };
        let timeout = if before_turn_timeout.is_zero() {
            BEFORE_TURN_PER_PLUGIN_TIMEOUT
        } else {
            before_turn_timeout
        };
        Ok(Self {
            inner: Arc::new(AdapterInner {
                id: validated.id.clone(),
                manifest: sdk_manifest,
                endpoint_url,
                mcp_endpoint_url: validated.mcp_endpoint.clone(),
                tools,
                config,
                capabilities_approved,
                enabled,
                fast_client: build_loopback_client(timeout)?,
                standard_client: build_loopback_client(STANDARD_HOOK_TIMEOUT)?,
                mcp_client: build_loopback_client(MCP_TOOL_TIMEOUT)?,
                events: OnceLock::new(),
                rpc_seq: AtomicU64::new(1),
            }),
        })
    }

    /// Returns whether this external plugin currently holds explicit capability approval.
    #[must_use]
    pub fn capabilities_approved(&self) -> bool {
        self.inner.capabilities_approved
    }

    /// Returns whether this external plugin is enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.inner.enabled
    }

    /// Returns the validated loopback base URL.
    #[must_use]
    pub fn endpoint_url(&self) -> &Url {
        &self.inner.endpoint_url
    }
}

impl OpenSecondPlugin for ExternalPluginAdapter {
    fn manifest(&self) -> &PluginManifest {
        &self.inner.manifest
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            if !self.inner.capabilities_approved || !self.inner.enabled {
                return Ok(());
            }
            if self.inner.manifest.has_capability(Capability::EmitEvents) {
                let publisher = ctx.event_publisher()?.clone();
                drop(self.inner.events.set(publisher));
            }
            Ok(())
        })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        if !self.inner.capabilities_approved
            || !self.inner.enabled
            || !self
                .inner
                .manifest
                .has_capability(Capability::RegisterTools)
        {
            return Ok(());
        }
        let Some(mcp_url) = &self.inner.mcp_endpoint_url else {
            return Ok(());
        };
        for tool in &self.inner.tools {
            let bridge = Arc::new(ExternalMcpTool {
                inner: Arc::clone(&self.inner),
                mcp_url: mcp_url.clone(),
                tool: tool.clone(),
            });
            registry.register_dynamic(&tool.scopes, bridge)?;
        }
        Ok(())
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        if !self.inner.capabilities_approved || !self.inner.enabled {
            return Ok(());
        }
        let bridge = Arc::new(ExternalHookBridge {
            inner: Arc::clone(&self.inner),
        });
        for hook in self.inner.manifest.hooks.as_ref() {
            match hook {
                HookKind::BeforeTurnContext => {
                    hooks.on_before_turn_context(
                        Arc::clone(&bridge) as Arc<dyn BeforeTurnContextHook>
                    )?;
                }
                HookKind::AfterTurn => {
                    hooks.on_after_turn(Arc::clone(&bridge) as Arc<dyn AfterTurnHook>)?;
                }
                HookKind::OnTaskEvent => {
                    hooks.on_task_event(Arc::clone(&bridge) as Arc<dyn OnTaskEventHook>)?;
                }
                HookKind::OnSignalEvent => {
                    hooks.on_signal_event(Arc::clone(&bridge) as Arc<dyn OnSignalEventHook>)?;
                }
                // Gating wakes and compacting sessions need answers within milliseconds: built-in plugins only.
                HookKind::WakeGate
                | HookKind::BeforeTurnCompact
                | HookKind::OnRunEvent
                | HookKind::OnRoomDeleted
                | HookKind::OnSpaceDeleted => {}
            }
        }
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move {
            if !self.inner.enabled {
                return PluginHealth::disabled();
            }
            if !self.inner.capabilities_approved {
                return PluginHealth::degraded("Capabilities pending owner approval");
            }
            match probe_adapter_health(&self.inner.standard_client, &self.inner.endpoint_url).await
            {
                Ok(health) => health,
                Err(err) => PluginHealth::degraded(err.to_string()),
            }
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, Result<(), PluginError>> {
        Box::pin(async move {
            if let Ok(url) = join_endpoint_path(&self.inner.endpoint_url, "/hooks/shutdown") {
                let req = self
                    .inner
                    .fast_client
                    .post(url)
                    .header(CONTENT_TYPE, "application/json")
                    .body(b"{}".to_vec());
                drop(send_bounded(req, MAX_HOOK_BYTES).await);
            }
            Ok(())
        })
    }
}

pub(crate) async fn probe_adapter_health(
    client: &Client,
    endpoint_url: &Url,
) -> Result<PluginHealth, ExternalPluginError> {
    let url = join_endpoint_path(endpoint_url, "/health")?;
    let (status, body) = send_bounded(
        client.get(url).header(ACCEPT, "application/json"),
        MAX_MANIFEST_BYTES,
    )
    .await?;
    if !(200..300).contains(&status) {
        return Ok(PluginHealth::degraded(format!(
            "Health endpoint returned HTTP {status}"
        )));
    }
    let parsed: ExternalHealthWire =
        serde_json::from_slice(&body).map_err(|err| ExternalPluginError::UpstreamFailed {
            status,
            message: format!("invalid health payload: {err}"),
        })?;
    let health_status = match parsed.status.trim().to_ascii_lowercase().as_str() {
        "ok" | "healthy" => PluginHealthStatus::Healthy,
        "degraded" | "warn" => PluginHealthStatus::Degraded,
        "disabled" | "off" => PluginHealthStatus::Disabled,
        "failed" | "down" => PluginHealthStatus::Failed,
        other => {
            return Ok(PluginHealth::degraded(format!(
                "Unknown health status '{other}'"
            )));
        }
    };
    Ok(PluginHealth {
        status: health_status,
        message: parsed.message,
        consecutive_failures: 0,
        total_failures: 0,
        last_error: parsed.last_error,
        checked_at: None,
    })
}

#[derive(Debug)]
struct ExternalHookBridge {
    inner: Arc<AdapterInner>,
}

impl ExternalHookBridge {
    async fn post_hook(&self, path: &str, payload: &Value) -> Result<Vec<u8>, PluginError> {
        let client = if path == "/hooks/before_turn_context" {
            &self.inner.fast_client
        } else {
            &self.inner.standard_client
        };
        let url = join_endpoint_path(&self.inner.endpoint_url, path)
            .map_err(|err| PluginError::HookFailed(err.to_string()))?;
        let bytes =
            serde_json::to_vec(payload).map_err(|err| PluginError::HookFailed(err.to_string()))?;
        let req = client
            .post(url)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .body(bytes);
        let (status, resp_bytes) = send_bounded(req, MAX_HOOK_BYTES)
            .await
            .map_err(|err| PluginError::HookFailed(err.to_string()))?;
        if !(200..300).contains(&status) {
            let preview = String::from_utf8_lossy(&resp_bytes);
            return Err(PluginError::HookFailed(format!(
                "external hook {path} failed with HTTP {status}: {preview}"
            )));
        }
        Ok(resp_bytes)
    }

    fn emit_events(&self, events: Vec<ExternalPluginEventWire>) {
        if !self.inner.manifest.has_capability(Capability::EmitEvents) {
            return;
        }
        let Some(publisher) = self.inner.events.get() else {
            return;
        };
        for evt in events.into_iter().take(8) {
            if !evt.topic.trim().is_empty() {
                drop(publisher.publish(evt.topic, evt.payload));
            }
        }
    }
}

impl BeforeTurnContextHook for ExternalHookBridge {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move {
            let (frames, _) = self.before_turn_context_with_attributions(input).await?;
            Ok(frames)
        })
    }

    fn before_turn_context_with_attributions<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<opensecond_plugin_sdk::hooks::TurnContextOutput, PluginError>> {
        Box::pin(async move {
            let body = json!({
                "room": input.room.get(),
                "messageId": input.message_id.get(),
                "promptPreview": input.prompt_preview,
                "activeTaskId": input.active_task_id.map(opensecond_core::task::TaskId::get),
                "remainingTokenBudget": input.remaining_token_budget,
                "config": self.inner.config,
            });
            let resp_bytes = self.post_hook("/hooks/before_turn_context", &body).await?;
            if resp_bytes.is_empty() {
                return Ok((Vec::new(), Vec::new()));
            }
            let parsed: BeforeTurnResponseWire = serde_json::from_slice(&resp_bytes)
                .map_err(|err| PluginError::HookFailed(format!("invalid hook JSON: {err}")))?;
            self.emit_events(parsed.events);

            let mut frames = Vec::with_capacity(parsed.frames.len().min(MAX_CONTEXT_FRAMES));
            let mut attributions = Vec::new();
            for raw in parsed.frames.into_iter().take(MAX_CONTEXT_FRAMES) {
                let content = truncate_chars(raw.content.trim(), MAX_FRAME_CONTENT_CHARS);
                if content.is_empty() || raw.id.trim().is_empty() {
                    continue;
                }
                let est = raw
                    .estimated_tokens
                    .unwrap_or_else(|| estimate_tokens(&content))
                    .max(1);
                attributions.extend(raw.attributions);
                frames.push(ContextFrame {
                    id: raw.id,
                    source_plugin: Cow::Owned(self.inner.id.clone()),
                    priority: raw.priority,
                    estimated_tokens: est,
                    content,
                    ttl_turns: raw.ttl_turns.max(1),
                });
            }
            Ok((frames, attributions))
        })
    }
}

impl AfterTurnHook for ExternalHookBridge {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let body = json!({
                "room": event.room.get(),
                "promptMessageId": event.prompt_message_id.get(),
                "replyMessageId": event.reply_message_id.map(opensecond_core::MessageId::get),
                "outcome": event.outcome,
                "replyPreview": event.reply_preview,
                "toolCount": event.tool_count,
                "completedAt": timestamp_to_api(event.completed_at),
                "config": self.inner.config,
            });
            drop(self.post_hook("/hooks/after_turn", &body).await?);
            Ok(())
        })
    }
}

impl OnTaskEventHook for ExternalHookBridge {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let body = json!({
                "taskId": event.task_id.get(),
                "kind": event.kind,
                "status": event.status.map(opensecond_core::task::Status::as_str),
                "previousStatus": event.previous_status.map(opensecond_core::task::Status::as_str),
                "title": event.title,
                "summary": event.summary,
                "occurredAt": timestamp_to_api(event.occurred_at),
                "config": self.inner.config,
            });
            drop(self.post_hook("/hooks/on_task_event", &body).await?);
            Ok(())
        })
    }
}

impl OnSignalEventHook for ExternalHookBridge {
    fn on_signal_event<'a>(
        &'a self,
        event: &'a SignalEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let body = json!({
                "id": event.id,
                "source": event.source,
                "kind": event.kind,
                "room": event.room.map(opensecond_core::RoomId::get),
                "actor": event.actor,
                "timestamp": timestamp_to_api(event.timestamp),
                "urgency": event.urgency,
                "summary": event.summary,
                "payload": event.payload,
                "config": self.inner.config,
            });
            drop(self.post_hook("/hooks/on_signal_event", &body).await?);
            Ok(())
        })
    }
}

#[derive(Debug)]
struct ExternalMcpTool {
    inner: Arc<AdapterInner>,
    mcp_url: Url,
    tool: ValidatedExternalTool,
}

impl opensecond_plugin_sdk::AnyPluginTool for ExternalMcpTool {
    fn name(&self) -> &str {
        &self.tool.name
    }

    fn description(&self) -> &str {
        &self.tool.description
    }

    fn input_schema(&self) -> Value {
        self.tool.input_schema.clone()
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Value,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            if !self.inner.capabilities_approved
                || !self.inner.enabled
                || !self
                    .inner
                    .manifest
                    .has_capability(Capability::RegisterTools)
            {
                return Err(PluginError::CapabilityDenied {
                    plugin_id: self.inner.id.clone(),
                    capability: Capability::RegisterTools,
                });
            }
            let seq = self.inner.rpc_seq.fetch_add(1, Ordering::Relaxed);
            let arguments: Map<String, Value> = match args {
                Value::Object(obj) => obj,
                Value::Null => Map::new(),
                other => {
                    return Err(PluginError::ToolInvalid(format!(
                        "expected JSON object arguments, got {other}"
                    )));
                }
            };
            let rpc_req = RpcRequest {
                jsonrpc: JSONRPC.to_owned(),
                id: Some(Value::from(seq)),
                method: methods::TOOLS_CALL.to_owned(),
                params: Some(json!({
                    "name": self.tool.name,
                    "arguments": arguments,
                    "context": {
                        "room": ctx.room.get(),
                        "worker": ctx.worker.map(opensecond_core::task::TaskId::get),
                        "session": ctx.session,
                        "runner": ctx.runner,
                        "hut": ctx.hut,
                    }
                })),
            };
            let req_bytes = serde_json::to_vec(&rpc_req)
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            let req = self
                .inner
                .mcp_client
                .post(self.mcp_url.clone())
                .header(ACCEPT, "application/json")
                .header(CONTENT_TYPE, "application/json")
                .body(req_bytes);
            let (status, resp_bytes) = send_bounded(req, MAX_MCP_BYTES)
                .await
                .map_err(|err| PluginError::ToolFailed(err.to_string()))?;
            if !(200..300).contains(&status) {
                return Err(PluginError::ToolFailed(format!(
                    "MCP endpoint returned HTTP {status}"
                )));
            }
            let rpc_resp: RpcResponse = serde_json::from_slice(&resp_bytes)
                .map_err(|err| PluginError::ToolFailed(format!("invalid MCP response: {err}")))?;
            if let Some(err) = rpc_resp.error {
                return Ok(PluginToolOutput::error(err.message));
            }
            let Some(result_val) = rpc_resp.result else {
                return Err(PluginError::ToolFailed(
                    "MCP response missing result and error".to_owned(),
                ));
            };
            let call_res: CallToolResult = serde_json::from_value(result_val).map_err(|err| {
                PluginError::ToolFailed(format!("invalid MCP CallToolResult: {err}"))
            })?;
            let content = if call_res.content.is_empty() {
                vec![Content::text("")]
            } else {
                call_res.content
            };
            Ok(PluginToolOutput {
                content,
                is_error: call_res.is_error.unwrap_or(false),
            })
        })
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    text.chars().take(max_chars).collect()
}

fn estimate_tokens(text: &str) -> u32 {
    u32::try_from(text.len().div_ceil(4)).unwrap_or(u32::MAX)
}
