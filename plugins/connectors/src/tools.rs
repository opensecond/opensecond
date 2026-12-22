//! Dynamic MCP tools registered by `JisrPlugin` (`jisr_status`, `jisr_recent`, `jisr_sync`).

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_plugin_sdk::{
    NoPluginArgs, PluginError, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::dto::{JisrEventsQuery, JisrSyncRequest};
use crate::service::{JisrOpError, JisrService};

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &JisrService,
) -> Result<(), PluginError> {
    registry.register(&[ToolScope::Room], JisrStatusTool(service.clone()))?;
    registry.register(&[ToolScope::Room], JisrRecentTool(service.clone()))?;
    registry.register(&[ToolScope::Room], JisrSyncTool(service.clone()))?;
    Ok(())
}

fn map_tool_err(err: JisrOpError) -> PluginError {
    match err {
        JisrOpError::NotFound(msg) | JisrOpError::ServiceUnavailable(msg) => {
            PluginError::ToolRefused(msg)
        }
        JisrOpError::BadRequest(msg) | JisrOpError::Unauthorized(msg) => {
            PluginError::ToolInvalid(msg)
        }
        JisrOpError::Internal(inner) => inner,
    }
}

#[derive(Debug)]
struct JisrStatusTool(JisrService);

impl PluginTool for JisrStatusTool {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        "jisr_status"
    }

    fn description(&self) -> &'static str {
        "Inspect Jisr inbound connector bridge status, configured GitHub connections, storage \
         mode, and ingestion telemetry."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        _args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let status = self.0.status().await.map_err(map_tool_err)?;
            PluginToolOutput::json(&status)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JisrRecentArgs {
    /// Optional connection identifier filter.
    #[garde(length(min = 1, max = 64))]
    connection_id: Option<String>,
    /// Optional canonical `source` filter (for example `"github"`).
    #[garde(length(min = 1, max = 32))]
    source: Option<String>,
    /// Maximum events to return (`1..=100`, defaults to `10`).
    #[garde(range(min = 1, max = 100))]
    limit: Option<usize>,
}

#[derive(Debug)]
struct JisrRecentTool(JisrService);

impl PluginTool for JisrRecentTool {
    type Args = JisrRecentArgs;

    fn name(&self) -> &'static str {
        "jisr_recent"
    }

    fn description(&self) -> &'static str {
        "List recent canonical inbound signals persisted by Jisr (newest first, read-only)."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let resp = self
                .0
                .list_events(&JisrEventsQuery {
                    connection_id: args.connection_id,
                    source: args.source,
                    limit: Some(args.limit.unwrap_or(10)),
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&resp)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JisrSyncArgs {
    /// Optional target connection identifier; when omitted, syncs all enabled connections.
    #[garde(length(min = 1, max = 64))]
    connection_id: Option<String>,
}

#[derive(Debug)]
struct JisrSyncTool(JisrService);

impl PluginTool for JisrSyncTool {
    type Args = JisrSyncArgs;

    fn name(&self) -> &'static str {
        "jisr_sync"
    }

    fn description(&self) -> &'static str {
        "Run an incremental inbound cursor-pull cycle for Jisr connectors (strictly read-only)."
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let resp = self
                .0
                .sync(JisrSyncRequest {
                    connection_id: args.connection_id,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&resp)
        })
    }
}
