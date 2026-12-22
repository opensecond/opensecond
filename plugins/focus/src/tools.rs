//! Dynamic Focus MCP tools registered in `ToolRegistry` (distinct from legacy `focus_set`
//! and `focus_drop` watch-list tools).

use futures_util::future::BoxFuture;
use garde::Validate;
use opensecond_core::RoomId;
use opensecond_plugin_sdk::{
    PluginError, PluginTool, PluginToolContext, PluginToolOutput, PluginToolRegistrar, ToolScope,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::dto::{FocusEdgeCreateRequest, FocusFrameActionRequest, FocusStepMutationRequest};
use crate::service::{FocusOpError, FocusService};

const FOCUS_TOOL_SCOPES: &[ToolScope] = &[ToolScope::Room, ToolScope::Worker];

pub(crate) fn register(
    registry: &mut PluginToolRegistrar<'_>,
    service: &FocusService,
) -> Result<(), PluginError> {
    registry.register(FOCUS_TOOL_SCOPES, FocusStackStatusTool(service.clone()))?;
    registry.register(FOCUS_TOOL_SCOPES, FocusStackPushTool(service.clone()))?;
    registry.register(FOCUS_TOOL_SCOPES, FocusStackPopTool(service.clone()))?;
    registry.register(FOCUS_TOOL_SCOPES, FocusFrameCreateTool(service.clone()))?;
    registry.register(FOCUS_TOOL_SCOPES, FocusStepUpdateTool(service.clone()))?;
    registry.register(FOCUS_TOOL_SCOPES, FocusDagLinkTool(service.clone()))?;
    Ok(())
}

fn map_tool_err(err: FocusOpError) -> PluginError {
    match err {
        FocusOpError::NotFound(msg) | FocusOpError::BadRequest(msg) => {
            PluginError::ToolRefused(msg)
        }
        FocusOpError::Internal(inner) => inner,
    }
}

fn resolve_room(ctx: &PluginToolContext, explicit: Option<i64>) -> RoomId {
    explicit.map_or(ctx.room, RoomId::new)
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FocusStackStatusArgs {
    /// Optional room ID override (defaults to the caller's current room).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
}

#[derive(Debug)]
struct FocusStackStatusTool(FocusService);

impl PluginTool for FocusStackStatusTool {
    type Args = FocusStackStatusArgs;

    fn name(&self) -> &'static str {
        "focus_stack_status"
    }

    fn description(&self) -> &'static str {
        "Inspect the room's active Grosz & Sidner Focus stack, suspended return stack, DAG \
         steps, ready/blocked frontier, provisional candidates, and recent scored signals."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let state = self
                .0
                .room_state(resolve_room(ctx, args.room_id))
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&state)
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FocusStackPushArgs {
    /// Frame ID to push or resume onto the top of the room's focus stack.
    #[garde(length(min = 1, max = 128))]
    frame_id: String,
    /// Optional room ID override (defaults to the caller's current room).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
}

#[derive(Debug)]
struct FocusStackPushTool(FocusService);

impl PluginTool for FocusStackPushTool {
    type Args = FocusStackPushArgs;

    fn name(&self) -> &'static str {
        "focus_stack_push"
    }

    fn description(&self) -> &'static str {
        "Push or resume an existing Focus frame onto the top of the room's attention stack, \
         suspending the previous active frame cleanly onto the return stack."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let state = self
                .0
                .apply_frame_action(FocusFrameActionRequest {
                    room_id: Some(resolve_room(ctx, args.room_id).get()),
                    action: "activate".to_owned(),
                    frame_id: Some(args.frame_id),
                    candidate_id: None,
                    title: None,
                    summary: None,
                    pinned: None,
                    push: None,
                    target_status: None,
                    keywords: None,
                    constraints: None,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&state)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FocusStackPopArgs {
    /// Target status for the popped top frame: `completed` (default), `suspended`, or `archived`.
    #[garde(length(min = 1, max = 32))]
    target_status: Option<String>,
    /// Optional room ID override (defaults to the caller's current room).
    #[garde(range(min = 1))]
    room_id: Option<i64>,
}

#[derive(Debug)]
struct FocusStackPopTool(FocusService);

impl PluginTool for FocusStackPopTool {
    type Args = FocusStackPopArgs;

    fn name(&self) -> &'static str {
        "focus_stack_pop"
    }

    fn description(&self) -> &'static str {
        "Pop the current top frame off the Focus stack and automatically resume the suspended \
         frame beneath it."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let state = self
                .0
                .apply_frame_action(FocusFrameActionRequest {
                    room_id: Some(resolve_room(ctx, args.room_id).get()),
                    action: "pop".to_owned(),
                    frame_id: None,
                    candidate_id: None,
                    title: None,
                    summary: None,
                    pinned: None,
                    push: None,
                    target_status: args.target_status,
                    keywords: None,
                    constraints: None,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&state)
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FocusFrameCreateArgs {
    /// Short human-readable title for the new Focus frame.
    #[garde(length(min = 1, max = 200))]
    title: String,
    /// Optional explicit frame identifier (auto-generated if omitted).
    #[garde(length(min = 1, max = 128))]
    frame_id: Option<String>,
    /// Concise summary of the goal and current state.
    #[garde(length(max = 2000))]
    summary: Option<String>,
    /// Whether this frame receives a floor guarantee during context packing.
    #[garde(skip)]
    pinned: Option<bool>,
    /// Whether to push immediately onto the top of the focus stack (defaults to `true`).
    #[garde(skip)]
    push: Option<bool>,
    /// Routing keywords.
    #[garde(skip)]
    keywords: Option<Vec<String>>,
    /// Guardrail constraints.
    #[garde(skip)]
    constraints: Option<Vec<String>>,
    /// Optional room ID override.
    #[garde(range(min = 1))]
    room_id: Option<i64>,
}

#[derive(Debug)]
struct FocusFrameCreateTool(FocusService);

impl PluginTool for FocusFrameCreateTool {
    type Args = FocusFrameCreateArgs;

    fn name(&self) -> &'static str {
        "focus_frame_create"
    }

    fn description(&self) -> &'static str {
        "Create a new discourse Focus frame (task, interruption, or workstream) and optionally \
         push it onto the room's active Focus stack."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let state = self
                .0
                .apply_frame_action(FocusFrameActionRequest {
                    room_id: Some(resolve_room(ctx, args.room_id).get()),
                    action: "create".to_owned(),
                    frame_id: args.frame_id,
                    candidate_id: None,
                    title: Some(args.title),
                    summary: args.summary,
                    pinned: args.pinned,
                    push: args.push,
                    target_status: None,
                    keywords: args.keywords,
                    constraints: args.constraints,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&state)
        })
    }
}

#[derive(Debug, Default, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FocusStepUpdateArgs {
    /// Owning frame ID (required when adding a new step).
    #[garde(length(min = 1, max = 128))]
    frame_id: Option<String>,
    /// Step ID (required when updating an existing step; optional when adding with `title`).
    #[garde(length(min = 1, max = 128))]
    step_id: Option<String>,
    /// Step title (provide when adding a new step).
    #[garde(length(min = 1, max = 200))]
    title: Option<String>,
    /// Step status (`todo`, `doing`, `done`, `blocked`, `skipped`).
    #[garde(length(min = 1, max = 32))]
    status: Option<String>,
    /// Optional status note or blocker explanation.
    #[garde(length(max = 1000))]
    notes: Option<String>,
    /// Optional positive progress weight (`> 0.0`) when adding a step.
    #[garde(skip)]
    weight: Option<f64>,
    /// Optional room ID override.
    #[garde(range(min = 1))]
    room_id: Option<i64>,
}

#[derive(Debug)]
struct FocusStepUpdateTool(FocusService);

impl PluginTool for FocusStepUpdateTool {
    type Args = FocusStepUpdateArgs;

    fn name(&self) -> &'static str {
        "focus_step_update"
    }

    fn description(&self) -> &'static str {
        "Add a new DAG plan step to a Focus frame (when `frameId` and `title` are given) or \
         update an existing step's status and notes (`stepId` + `status`)."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let action = if args.frame_id.is_some() && args.title.is_some() {
                "add"
            } else {
                "update"
            };
            let state = self
                .0
                .apply_step_mutation(FocusStepMutationRequest {
                    room_id: Some(resolve_room(ctx, args.room_id).get()),
                    action: action.to_owned(),
                    frame_id: args.frame_id,
                    step_id: args.step_id,
                    title: args.title,
                    status: args.status,
                    notes: args.notes,
                    weight: args.weight,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&state)
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FocusDagLinkArgs {
    /// Edge relation: `precedence` (blocking -> blocked) or `dominance` (parent frame -> child frame).
    #[garde(length(min = 1, max = 32))]
    kind: String,
    /// Source node kind (`frame` or `step`; defaults based on `kind`).
    #[garde(length(min = 1, max = 16))]
    from_kind: Option<String>,
    /// Source node identifier.
    #[garde(length(min = 1, max = 128))]
    from_id: String,
    /// Target node kind (`frame` or `step`; defaults based on `kind`).
    #[garde(length(min = 1, max = 16))]
    to_kind: Option<String>,
    /// Target node identifier.
    #[garde(length(min = 1, max = 128))]
    to_id: String,
    /// Optional positive weight (`> 0.0`).
    #[garde(skip)]
    weight: Option<f64>,
    /// Optional room ID override.
    #[garde(range(min = 1))]
    room_id: Option<i64>,
}

#[derive(Debug)]
struct FocusDagLinkTool(FocusService);

impl PluginTool for FocusDagLinkTool {
    type Args = FocusDagLinkArgs;

    fn name(&self) -> &'static str {
        "focus_dag_link"
    }

    fn description(&self) -> &'static str {
        "Link two Focus frames or steps with a `precedence` or `dominance` DAG edge while \
         deterministically rejecting dependency cycles."
    }

    fn call<'a>(
        &'a self,
        ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            let state = self
                .0
                .add_edge(FocusEdgeCreateRequest {
                    room_id: Some(resolve_room(ctx, args.room_id).get()),
                    kind: args.kind,
                    from_kind: args.from_kind,
                    from_id: args.from_id,
                    to_kind: args.to_kind,
                    to_id: args.to_id,
                    weight: args.weight,
                })
                .await
                .map_err(map_tool_err)?;
            PluginToolOutput::json(&state)
        })
    }
}
