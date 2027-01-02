//! The schemas (the `openapi` feature) name the fields as the wire does.

use opensecond_api::agent_permissions::{AgentPermissions, AgentPermissionsRequest};
use opensecond_api::agent_provider::{ClaudeCliStatus, ClaudeStatusQuery};
use opensecond_api::agents::{
    Agent as ApiAgent, AgentChange, AgentPage, AgentPrincipalKind, AgentRow, AgentSpaceRelation,
    AgentsPage, AgentsQuery, NewAgent,
};
use opensecond_api::chat::{ChatMessage, HistoryQuery, MessageBlock};
use opensecond_api::chrome::{ChromeAction, ChromeReply};
use opensecond_api::cloud_vm::{
    CloudVmActionResponse, CloudVmActivityRequest, CloudVmSleepRequest, CloudVmSnapshot,
    CloudVmStateSummary, CloudVmWakeRequest, CloudVmsPage, CreateCloudVmRequest,
    DeleteCloudVmResponse,
};
use opensecond_api::compute::{
    ActorKindDto, AgentBrainView, AgentBrainWrite, AgentPreferredAccountDto, ComputeDirectiveDto,
    ComputePoliciesPage, ComputePolicyView, ComputePolicyWrite, ComputePreviewRequest,
    ComputePreviewResponse, ComputeTargetDto, CostClassDto, DowngradeReasonDto, DriverKindDto,
    GitWorktreeSnapshotDto, HandoffPayloadDto, PolicyTierDto, QuotaHitDto, SpaceComputeGrantDto,
    SpaceComputeView, SpaceComputeWrite, SwarmBudgetDto, SwarmDecisionDto, SwarmDemandDto,
    SwarmModeDto, WorkerProfileDto,
};
use opensecond_api::connections::{
    AccountPickerBlock, AccountPickerOption, ConnectorRoutingPatch, ConnectorRoutingView,
    ConnectorRoutingWrite, StarterRulePreset, WhenUnsurePolicy,
};
use opensecond_api::error::ErrorBody;
use opensecond_api::execution::{ThreadPhase, ThreadPhaseKind, ThreadPhaseProgress};
use opensecond_api::facts::FactsPage;
use opensecond_api::health::{Health, LoopReport};
use opensecond_api::live::{
    LiveDeliveryMode, LiveEvent, LivePlanEvent, LiveSubagentEvent, LiveTypingEvent, LiveTypingPlan,
    LiveTypingState, ThinkingStep, ThinkingStepState,
};
use opensecond_api::live_screen::{
    CloseScreenSessionResponse, CreateScreenSessionRequest, CreateScreenSessionResponse,
    LiveScreenStateSummary, ScreenAccessMode, ScreenControlActionRequest,
    ScreenControlActionResponse, ScreenPrincipalDto, ScreenPrincipalKind, ScreenSessionSnapshot,
    ScreenSessionsPage, ScreenSignalRequest, ScreenSignalResponse, ScreenViewerTokenClaimsDto,
    SignedViewerTokenDto,
};
use opensecond_api::machines::MachinesPage;
use opensecond_api::needs_you::{NeedsYouDigestBlock, NeedsYouDigestItem, UrgencyTier};
use opensecond_api::node::{
    DropNodeLinkReply, NodeCard, NodeCardResponse, NodeLink, NodeLinksResponse, RollupMeta,
    SetNodeCardRequest, SetNodeLinkReply, SetNodeLinkRequest,
};
use opensecond_api::onboarding::{
    OnboardingChangedEvent, OnboardingOpenStepResponse, OnboardingSeedResponse,
    OnboardingStateResponse, OnboardingStepActionRequest,
};
use opensecond_api::plugins::{
    ApproveExternalPluginRequest, DeleteExternalPluginResponse, ExternalPluginProxyRequest,
    ExternalPluginProxyResponse, ExternalPluginRecord, ExternalPluginToolInfo, ExternalPluginsPage,
    ExternalSlotPayload, InstallExternalPluginRequest, InstallExternalPluginResponse,
    PluginDescriptor, PluginHealthInfo, PluginLiveEvent, PluginSource, PluginUiSlot, PluginsPage,
    ProbeExternalPluginResponse, UpdateExternalPluginRequest,
};
use opensecond_api::pools::{
    FailoverEventView, FailoverHistoryPage, FailoverHistoryQuery, PoolMemberView, PoolMemberWrite,
    PoolView, PoolWrite, PoolsPage,
};
use opensecond_api::providers::picker::{
    PickerChange, PickerPage, PickerPool, ProviderPreferences,
};
use opensecond_api::providers::{ProviderInstance, ProviderPatch, ProviderWrite};
use opensecond_api::provisioning::{
    CreateProvisionRunRequest, DeleteProvisionRunResponse, DestroyProvisionRunRequest,
    DestroyProvisionRunResponse, MintedJoinTransfer, ProvisionProgressEvent,
    ProvisionProvidersResponse, ProvisionRunSnapshot, ProvisionRunsPage, RenderProvisionRequest,
    RenderProvisionResponse,
};
use opensecond_api::releases::ReleaseFeed;
use opensecond_api::room_context::{RoomContextEvent, RoomContextUsage};
use opensecond_api::room_notifications::{
    RoomNotificationIcon, RoomNotificationPage, RoomNotificationPatch, RoomNotificationPrefs,
    RoomNotificationsEvent,
};
use opensecond_api::rooms::{RoomUpdateRequest, RoomUpdateResponse, RoomsEvent};
use opensecond_api::runner::pairing::{NewRunnerCode, PairRunner, RunnerCode, RunnersPage};
use opensecond_api::scopes::{
    NewChannel, NewThreadGuest, RosterAgent, RosterChange, ScopeAgent, ScopeView,
};
use opensecond_api::settings::SettingsRequest;
use opensecond_api::state::State;
use opensecond_api::switches::{SwitchAction, SwitchPage};
use opensecond_api::task_live::{TaskIdle, TaskLiveEvent};
use opensecond_api::task_thread::{
    AnchorThread, BranchTaskReply, BranchTaskRequest, ThreadMeta, ThreadSteerReply,
    ThreadSteerRequest, TrackSessionReply, TrackSessionRequest,
};
use opensecond_api::tasks::TaskStatus;
use opensecond_api::theme::{ThemeChange, ThemeSetReply};
use opensecond_api::uploads::{UploadQuery, UploadReply};
use serde_json::Value;
use utoipa::openapi::path::ParameterIn;
use utoipa::openapi::{ComponentsBuilder, OpenApiBuilder};
use utoipa::{IntoParams, PartialSchema, ToSchema};

fn add_connector_routing_schemas(components: ComponentsBuilder) -> ComponentsBuilder {
    fn with<T: ToSchema>(components: ComponentsBuilder) -> ComponentsBuilder {
        let mut used = Vec::new();
        T::schemas(&mut used);
        components
            .schema(T::name(), T::schema())
            .schemas_from_iter(used)
    }
    let components = with::<WhenUnsurePolicy>(components);
    let components = with::<StarterRulePreset>(components);
    let components = with::<ConnectorRoutingView>(components);
    let components = with::<ConnectorRoutingWrite>(components);
    let components = with::<ConnectorRoutingPatch>(components);
    let components = with::<AccountPickerOption>(components);
    with::<AccountPickerBlock>(components)
}

fn add_typing_urgency_phase_schemas(components: ComponentsBuilder) -> ComponentsBuilder {
    fn with<T: ToSchema>(components: ComponentsBuilder) -> ComponentsBuilder {
        let mut used = Vec::new();
        T::schemas(&mut used);
        components
            .schema(T::name(), T::schema())
            .schemas_from_iter(used)
    }
    let components = with::<LiveDeliveryMode>(components);
    let components = with::<LiveTypingState>(components);
    let components = with::<LiveTypingPlan>(components);
    let components = with::<ThinkingStepState>(components);
    let components = with::<ThinkingStep>(components);
    let components = with::<LiveTypingEvent>(components);
    let components = with::<UrgencyTier>(components);
    let components = with::<NeedsYouDigestItem>(components);
    let components = with::<NeedsYouDigestBlock>(components);
    let components = with::<ThreadPhaseKind>(components);
    let components = with::<ThreadPhaseProgress>(components);
    with::<ThreadPhase>(components)
}

/// A document with these types' schemas and every schema they use.
fn document() -> Value {
    fn with<T: ToSchema>(components: ComponentsBuilder) -> ComponentsBuilder {
        let mut used = Vec::new();
        T::schemas(&mut used);
        components
            .schema(T::name(), T::schema())
            .schemas_from_iter(used)
    }
    let mut components = ComponentsBuilder::new();
    components = with::<AgentPermissions>(components);
    components = with::<AgentPermissionsRequest>(components);
    components = with::<State>(components);
    components = with::<ErrorBody>(components);
    components = with::<ThemeChange>(components);
    components = with::<ThemeSetReply>(components);
    components = with::<MachinesPage>(components);
    components = with::<LiveEvent>(components);
    components = with::<LivePlanEvent>(components);
    components = with::<LiveSubagentEvent>(components);
    components = add_typing_urgency_phase_schemas(components);
    components = with::<UploadReply>(components);
    components = with::<Health>(components);
    components = with::<LoopReport>(components);
    components = with::<SettingsRequest>(components);
    components = with::<SwitchPage>(components);
    components = with::<SwitchAction>(components);
    components = with::<FactsPage>(components);
    components = with::<ChromeAction>(components);
    components = with::<ChromeReply>(components);
    components = with::<ReleaseFeed>(components);
    components = with::<NewRunnerCode>(components);
    components = with::<PairRunner>(components);
    components = with::<RunnerCode>(components);
    components = with::<RunnersPage>(components);
    components = with::<AnchorThread>(components);
    components = with::<ThreadMeta>(components);
    components = with::<BranchTaskRequest>(components);
    components = with::<BranchTaskReply>(components);
    components = with::<TrackSessionRequest>(components);
    components = with::<TrackSessionReply>(components);
    components = with::<ThreadSteerRequest>(components);
    components = with::<ThreadSteerReply>(components);
    components = with::<NodeCard>(components);
    components = with::<NodeCardResponse>(components);
    components = with::<SetNodeCardRequest>(components);
    components = with::<NodeLink>(components);
    components = with::<NodeLinksResponse>(components);
    components = with::<SetNodeLinkRequest>(components);
    components = with::<SetNodeLinkReply>(components);
    components = with::<DropNodeLinkReply>(components);
    components = with::<RollupMeta>(components);
    components = add_pool_schemas(components);
    components = with::<RoomContextUsage>(components);
    components = with::<RoomContextEvent>(components);
    components = with::<RoomNotificationIcon>(components);
    components = with::<RoomNotificationPrefs>(components);
    components = with::<RoomNotificationPatch>(components);
    components = with::<RoomNotificationPage>(components);
    components = with::<RoomNotificationsEvent>(components);
    components = with::<RoomsEvent>(components);
    components = with::<ClaudeCliStatus>(components);
    components = with::<TaskIdle>(components);
    components = with::<PluginHealthInfo>(components);
    components = with::<PluginSource>(components);
    components = with::<PluginUiSlot>(components);
    components = with::<PluginDescriptor>(components);
    components = with::<PluginsPage>(components);
    components = with::<PluginLiveEvent>(components);
    components = with::<ExternalPluginToolInfo>(components);
    components = with::<ExternalPluginRecord>(components);
    components = with::<ExternalPluginsPage>(components);
    components = with::<InstallExternalPluginRequest>(components);
    components = with::<InstallExternalPluginResponse>(components);
    components = with::<ApproveExternalPluginRequest>(components);
    components = with::<UpdateExternalPluginRequest>(components);
    components = with::<ProbeExternalPluginResponse>(components);
    components = with::<DeleteExternalPluginResponse>(components);
    components = add_connector_routing_schemas(components);
    components = with::<ExternalPluginProxyRequest>(components);
    components = with::<ExternalSlotPayload>(components);
    components = with::<ExternalPluginProxyResponse>(components);
    components = with::<TaskLiveEvent>(components);
    components = with::<ChatMessage>(components);
    components = with::<MessageBlock>(components);
    components = with::<OnboardingStateResponse>(components);
    components = with::<OnboardingSeedResponse>(components);
    components = with::<OnboardingOpenStepResponse>(components);
    components = with::<OnboardingStepActionRequest>(components);
    components = with::<OnboardingChangedEvent>(components);
    components = add_provisioning_schemas(components);
    components = add_compute_schemas(components);
    components = add_space_agent_schemas(components);
    components = with::<RoomUpdateRequest>(components);
    components = with::<RoomUpdateResponse>(components);
    let json = OpenApiBuilder::new()
        .components(Some(components.build()))
        .build()
        .to_json()
        .unwrap();
    serde_json::from_str(&json).unwrap()
}

fn add_pool_schemas(mut components: ComponentsBuilder) -> ComponentsBuilder {
    fn with<T: ToSchema>(components: ComponentsBuilder) -> ComponentsBuilder {
        let mut used = Vec::new();
        T::schemas(&mut used);
        components
            .schema(T::name(), T::schema())
            .schemas_from_iter(used)
    }
    components = with::<PoolsPage>(components);
    components = with::<PoolView>(components);
    components = with::<PoolMemberView>(components);
    components = with::<PoolWrite>(components);
    components = with::<PoolMemberWrite>(components);
    components = with::<FailoverHistoryPage>(components);
    components = with::<FailoverEventView>(components);
    components = with::<ProviderPreferences>(components);
    components = with::<PickerPool>(components);
    components = with::<PickerPage>(components);
    components = with::<PickerChange>(components);
    components = with::<ProviderInstance>(components);
    components = with::<ProviderPatch>(components);
    with::<ProviderWrite>(components)
}

fn add_provisioning_schemas(mut components: ComponentsBuilder) -> ComponentsBuilder {
    fn with<T: ToSchema>(components: ComponentsBuilder) -> ComponentsBuilder {
        let mut used = Vec::new();
        T::schemas(&mut used);
        components
            .schema(T::name(), T::schema())
            .schemas_from_iter(used)
    }
    components = with::<ProvisionProvidersResponse>(components);
    components = with::<RenderProvisionRequest>(components);
    components = with::<RenderProvisionResponse>(components);
    components = with::<MintedJoinTransfer>(components);
    components = with::<CreateProvisionRunRequest>(components);
    components = with::<ProvisionProgressEvent>(components);
    components = with::<ProvisionRunSnapshot>(components);
    components = with::<CloudVmStateSummary>(components);
    components = with::<CloudVmSnapshot>(components);
    components = with::<CloudVmsPage>(components);
    components = with::<CreateCloudVmRequest>(components);
    components = with::<CloudVmWakeRequest>(components);
    components = with::<CloudVmSleepRequest>(components);
    components = with::<CloudVmActivityRequest>(components);
    components = with::<CloudVmActionResponse>(components);
    components = with::<DeleteCloudVmResponse>(components);
    components = with::<LiveScreenStateSummary>(components);
    components = with::<ScreenSessionSnapshot>(components);
    components = with::<ScreenSessionsPage>(components);
    components = with::<CreateScreenSessionRequest>(components);
    components = with::<CreateScreenSessionResponse>(components);
    components = with::<ScreenSignalRequest>(components);
    components = with::<ScreenSignalResponse>(components);
    components = with::<ScreenControlActionRequest>(components);
    components = with::<ScreenControlActionResponse>(components);
    components = with::<CloseScreenSessionResponse>(components);
    components = with::<ProvisionRunsPage>(components);
    components = with::<DestroyProvisionRunRequest>(components);
    components = with::<DestroyProvisionRunResponse>(components);
    with::<DeleteProvisionRunResponse>(components)
}

fn add_compute_schemas(mut components: ComponentsBuilder) -> ComponentsBuilder {
    fn with<T: ToSchema>(components: ComponentsBuilder) -> ComponentsBuilder {
        let mut used = Vec::new();
        T::schemas(&mut used);
        components
            .schema(T::name(), T::schema())
            .schemas_from_iter(used)
    }
    components = with::<WorkerProfileDto>(components);
    components = with::<DriverKindDto>(components);
    components = with::<CostClassDto>(components);
    components = with::<DowngradeReasonDto>(components);
    components = with::<ComputeTargetDto>(components);
    components = with::<PolicyTierDto>(components);
    components = with::<ComputePolicyView>(components);
    components = with::<ComputePolicyWrite>(components);
    components = with::<ComputePoliciesPage>(components);
    components = with::<SpaceComputeGrantDto>(components);
    components = with::<SpaceComputeView>(components);
    components = with::<SpaceComputeWrite>(components);
    components = with::<AgentPreferredAccountDto>(components);
    components = with::<AgentBrainView>(components);
    components = with::<AgentBrainWrite>(components);
    components = with::<ActorKindDto>(components);
    components = with::<SwarmDemandDto>(components);
    components = with::<SwarmModeDto>(components);
    components = with::<SwarmDecisionDto>(components);
    components = with::<SwarmBudgetDto>(components);
    components = with::<GitWorktreeSnapshotDto>(components);
    components = with::<QuotaHitDto>(components);
    components = with::<HandoffPayloadDto>(components);
    components = with::<ComputeDirectiveDto>(components);
    components = with::<ComputePreviewRequest>(components);
    with::<ComputePreviewResponse>(components)
}

fn add_space_agent_schemas(mut components: ComponentsBuilder) -> ComponentsBuilder {
    fn with<T: ToSchema>(components: ComponentsBuilder) -> ComponentsBuilder {
        let mut used = Vec::new();
        T::schemas(&mut used);
        components
            .schema(T::name(), T::schema())
            .schemas_from_iter(used)
    }
    components = with::<AgentPrincipalKind>(components);
    components = with::<AgentSpaceRelation>(components);
    components = with::<AgentsQuery>(components);
    components = with::<ApiAgent>(components);
    components = with::<AgentsPage>(components);
    components = with::<AgentPage>(components);
    components = with::<NewAgent>(components);
    components = with::<AgentChange>(components);
    components = with::<AgentRow>(components);
    components = with::<ScopeAgent>(components);
    components = with::<ScopeView>(components);
    components = with::<RosterAgent>(components);
    components = with::<NewChannel>(components);
    components = with::<RosterChange>(components);
    components = with::<NewThreadGuest>(components);
    components = with::<opensecond_api::canonical_threads::ThreadSummary>(components);
    with::<opensecond_api::canonical_threads::ThreadDetail>(components)
}

fn properties<'a>(document: &'a Value, schema: &str) -> &'a serde_json::Map<String, Value> {
    document["components"]["schemas"][schema]["properties"]
        .as_object()
        .unwrap_or_else(|| panic!("{schema} has properties"))
}

#[expect(
    clippy::too_many_lines,
    reason = "single wire-name contract checklist across public OpenAPI schemas"
)]
#[test]
fn schemas_use_the_wire_names() {
    let document = document();
    assert!(properties(&document, "RoomRow").contains_key("lastMine"));
    assert!(properties(&document, "RoomRow").contains_key("lastId"));
    assert!(properties(&document, "RoomRow").contains_key("notifications"));
    assert!(properties(&document, "State").contains_key("roomNotifications"));
    assert!(properties(&document, "State").contains_key("roomContext"));
    assert!(properties(&document, "State").contains_key("showContextIndicator"));
    assert!(properties(&document, "SettingsRequest").contains_key("showContextIndicator"));
    for key in [
        "usedTokens",
        "maxTokens",
        "percent",
        "inputTokens",
        "cacheReadTokens",
        "cacheWriteTokens",
        "model",
        "estimated",
        "compactedAt",
        "updatedAt",
    ] {
        assert!(
            properties(&document, "RoomContextUsage").contains_key(key),
            "{key}"
        );
    }
    assert!(properties(&document, "RoomContextEvent").contains_key("room"));
    assert!(properties(&document, "RoomContextEvent").contains_key("context"));
    for key in ["room", "kind", "name", "project", "archived", "at"] {
        assert!(
            properties(&document, "RoomsEvent").contains_key(key),
            "{key}"
        );
    }
    assert!(properties(&document, "ErrorBody").contains_key("signIn"));
    assert!(properties(&document, "Issue").contains_key("hardDeadline"));
    let reply = &document["components"]["schemas"]["ThemeSetReply"]["allOf"];
    assert_eq!(
        reply[0]["$ref"], "#/components/schemas/ThemePage",
        "the page is flattened in"
    );
    assert!(properties(&document, "ThemeChange").contains_key("accent"));
    for key in ["density", "radius", "font", "contrast", "chatStyle"] {
        assert!(
            properties(&document, "ThemeChange").contains_key(key),
            "{key}"
        );
        assert!(
            properties(&document, "ThemeChoice").contains_key(key),
            "{key}"
        );
    }
    for key in ["tagline", "group"] {
        assert!(properties(&document, "Preset").contains_key(key), "{key}");
    }
    assert!(properties(&document, "UploadReply").contains_key("file"));
    assert!(properties(&document, "LoopLag").contains_key("p95_1m"));
    assert!(properties(&document, "SlowWork").contains_key("max"));
    assert!(properties(&document, "SettingsRequest").contains_key("factSet"));
    assert!(properties(&document, "SettingsRequest").contains_key("trialKeep"));
    assert!(properties(&document, "Trial").contains_key("lesson"));
    assert!(properties(&document, "ChromeProfile").contains_key("oldCopy"));
    assert!(properties(&document, "RunnerCode").contains_key("expiresAt"));
    assert!(properties(&document, "RunnerInstall").contains_key("powershell"));
    assert!(properties(&document, "RunnerRow").contains_key("source"));
    assert!(properties(&document, "Fact").contains_key("nowAt"));
    for key in [
        "confidence",
        "valid",
        "supersededBy",
        "authority",
        "groundingStatus",
        "groundingReceiptId",
        "spaceId",
        "shared",
        "scopeId",
        "retentionHealth",
        "belowThreshold",
    ] {
        assert!(properties(&document, "Fact").contains_key(key), "{key}");
    }
    assert!(properties(&document, "Release").contains_key("minimumOs"));
    assert!(properties(&document, "AnchorThread").contains_key("planDone"));
    assert!(properties(&document, "ThreadMeta").contains_key("parentName"));
    assert!(properties(&document, "BranchTaskReply").contains_key("anchor"));
    assert!(properties(&document, "TrackSessionReply").contains_key("session"));
    assert!(properties(&document, "ThreadSteerReply").contains_key("queued"));
    assert!(properties(&document, "NodeCard").contains_key("updatedAt"));
    assert!(properties(&document, "NodeLink").contains_key("peerName"));
    assert!(properties(&document, "NodeLink").contains_key("peerTask"));
    assert!(properties(&document, "RollupMeta").contains_key("trigger"));
    assert!(properties(&document, "RoomNotificationPrefs").contains_key("mutedUntil"));
    assert!(properties(&document, "RoomNotificationPrefs").contains_key("customTitle"));
    assert!(properties(&document, "RoomNotificationPatch").contains_key("mutedUntil"));
    assert!(properties(&document, "RoomNotificationPage").contains_key("effectiveMode"));
    assert!(properties(&document, "RoomNotificationPage").contains_key("updatedAt"));
    assert!(properties(&document, "RoomNotificationsEvent").contains_key("effectiveMode"));
    for key in [
        "mode",
        "cliPermissionMode",
        "allowedTools",
        "overrideMode",
        "updatedAt",
    ] {
        assert!(
            properties(&document, "AgentPermissions").contains_key(key),
            "{key}"
        );
    }
    assert!(properties(&document, "AgentPermissionsRequest").contains_key("mode"));
}

#[test]
fn pool_schemas_use_the_wire_names() {
    let document = document();
    assert!(properties(&document, "PoolsPage").contains_key("pools"));
    assert!(properties(&document, "PoolView").contains_key("continuationFamily"));
    assert!(properties(&document, "PoolView").contains_key("relinkOnFailover"));
    assert!(properties(&document, "PoolMemberView").contains_key("used5h"));
    assert!(properties(&document, "PoolMemberView").contains_key("used7d"));
    assert!(properties(&document, "FailoverHistoryPage").contains_key("hasMore"));
    assert!(properties(&document, "FailoverEventView").contains_key("outcome"));
    assert!(properties(&document, "ProviderPreferences").contains_key("modelOrder"));
    assert!(properties(&document, "ProviderPreferences").contains_key("hiddenModels"));
    assert!(properties(&document, "PickerChange").contains_key("startAfresh"));
    assert!(properties(&document, "ProviderInstance").contains_key("continuationFamily"));
    assert!(properties(&document, "ProviderInstance").contains_key("models"));
    assert!(properties(&document, "ProviderInstance").contains_key("available"));
    assert!(properties(&document, "ProviderInstance").contains_key("modeChoices"));
}

#[test]
fn plugin_schemas_use_the_wire_names() {
    let document = document();
    assert!(properties(&document, "PluginsPage").contains_key("plugins"));
    for key in [
        "id",
        "name",
        "version",
        "description",
        "source",
        "enabled",
        "defaultEnabled",
        "capabilities",
        "hooks",
        "migrations",
        "uiSlots",
        "routePrefix",
        "health",
    ] {
        assert!(
            properties(&document, "PluginDescriptor").contains_key(key),
            "{key}"
        );
    }
    for key in ["pluginId", "topic", "payload", "emittedAt"] {
        assert!(
            properties(&document, "PluginLiveEvent").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "endpointUrl",
        "mcpEndpointUrl",
        "declaredCapabilities",
        "approvedCapabilities",
        "capabilitiesApproved",
        "enabled",
        "uiSlots",
        "tools",
        "installedAt",
        "approvedAt",
        "updatedAt",
        "lastProbedAt",
    ] {
        assert!(
            properties(&document, "ExternalPluginRecord").contains_key(key),
            "{key}"
        );
    }
    for key in ["installed", "plugin"] {
        assert!(
            properties(&document, "InstallExternalPluginResponse").contains_key(key),
            "{key}"
        );
    }
    for key in ["plugin", "capabilitiesChanged", "reachable", "latencyMs"] {
        assert!(
            properties(&document, "ProbeExternalPluginResponse").contains_key(key),
            "{key}"
        );
    }
    for key in ["status", "body", "slotPayload"] {
        assert!(
            properties(&document, "ExternalPluginProxyResponse").contains_key(key),
            "{key}"
        );
    }
}

#[test]
fn task_live_schemas_use_the_wire_names() {
    let document = document();
    assert!(properties(&document, "SettingsRequest").contains_key("taskStart"));
    for key in ["owner", "body", "size", "deadline", "ultra"] {
        assert!(
            properties(&document, "SettingsRequest").contains_key(key),
            "{key}"
        );
    }
    assert!(properties(&document, "TaskChange").contains_key("owner"));
    assert!(properties(&document, "TaskLive").contains_key("doing"));
    assert!(properties(&document, "TaskLive").contains_key("idle"));
    for key in [
        "taskId",
        "status",
        "state",
        "doing",
        "idle",
        "planStep",
        "updatedAt",
    ] {
        assert!(
            properties(&document, "TaskLiveEvent").contains_key(key),
            "{key}"
        );
    }
    for key in ["code", "message"] {
        assert!(properties(&document, "TaskIdle").contains_key(key), "{key}");
    }
}

#[test]
fn defaulted_fields_are_not_required() {
    let document = document();
    let required = document["components"]["schemas"]["State"]["required"]
        .as_array()
        .unwrap();
    let required: Vec<&str> = required.iter().filter_map(Value::as_str).collect();
    for field in ["room", "rooms", "chat", "earlier"] {
        assert!(required.contains(&field), "{field}");
    }
    assert!(!required.contains(&"issues"));
}

#[test]
fn a_live_event_is_live_or_null() {
    let document = document();
    assert!(properties(&document, "Live").contains_key("doing"));
    assert!(properties(&document, "Live").contains_key("context"));
    assert!(properties(&document, "Live").contains_key("thinkingHeading"));
    assert!(properties(&document, "Live").contains_key("plan"));
    assert!(properties(&document, "Live").contains_key("groups"));
    assert!(properties(&document, "Live").contains_key("subagents"));
    assert!(properties(&document, "LivePlanItem").contains_key("activeLabel"));
    assert!(properties(&document, "LiveActivityGroup").contains_key("stepIds"));
    assert!(properties(&document, "LiveSubagent").contains_key("conversationId"));
    assert!(properties(&document, "LiveSubagent").contains_key("currentStep"));
    assert!(properties(&document, "LiveSubagent").contains_key("toolCount"));
    let schema = serde_json::to_value(LiveEvent::schema()).unwrap();
    let kinds = schema["oneOf"].as_array().unwrap();
    assert!(kinds.iter().any(|kind| kind["type"] == "null"), "{schema}");
}

#[test]
fn open_vocabularies_are_strings() {
    let schema = serde_json::to_value(TaskStatus::schema()).unwrap();
    assert_eq!(schema["type"], "string");
    assert!(
        schema["description"]
            .as_str()
            .unwrap()
            .contains("todo, working, waiting, done, canceled")
    );
}

#[test]
fn queries_are_query_parameters() {
    let names: Vec<String> = HistoryQuery::into_params(|| Some(ParameterIn::Query))
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["room", "before", "after"]);
    let names: Vec<String> = UploadQuery::into_params(|| Some(ParameterIn::Query))
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["name"]);
    let names: Vec<String> = ClaudeStatusQuery::into_params(|| Some(ParameterIn::Query))
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["binaryPath", "configDir"]);
    let names: Vec<String> = FailoverHistoryQuery::into_params(|| Some(ParameterIn::Query))
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(
        names,
        ["pool", "instance", "device", "room", "limit", "before"]
    );
}

#[test]
fn onboarding_and_message_block_schemas_use_the_wire_names() {
    let document = document();
    assert!(properties(&document, "ChatMessage").contains_key("blocks"));
    let block_any_of = document["components"]["schemas"]["MessageBlock"]["anyOf"]
        .as_array()
        .unwrap();
    assert_eq!(block_any_of.len(), 21);
    for key in [
        "stage",
        "doneCount",
        "totalCount",
        "requiredDoneCount",
        "requiredTotalCount",
        "nextStepId",
        "dismissed",
        "completed",
        "steps",
    ] {
        assert!(
            properties(&document, "OnboardingStateResponse").contains_key(key),
            "{key}"
        );
        assert!(
            properties(&document, "FirstStepsBlock").contains_key(key),
            "{key}"
        );
    }
    for schema_name in [
        "ConnectAppsBlock",
        "AgentsIntroBlock",
        "MemoryIntroBlock",
        "HostingChoicesBlock",
        "PhonePairQrBlock",
        "HowTasksWorkBlock",
    ] {
        assert!(
            document["components"]["schemas"].get(schema_name).is_some(),
            "{schema_name}"
        );
    }
}

#[test]
fn provisioning_schemas_use_the_wire_names() {
    let document = document();
    for key in [
        "providers",
        "openTcpPorts",
        "maxUserDataBytes",
        "supportedSshKeyTypes",
    ] {
        assert!(
            properties(&document, "ProvisionProvidersResponse").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "provider",
        "apiToken",
        "region",
        "size",
        "hostname",
        "sshPublicKeys",
        "joinPrimary",
        "joinPrimaryCode",
        "joinPrimaryTtlSeconds",
        "includeMachineKey",
        "enableEncryptedDataVolume",
        "enableBackups",
        "opensecondVersion",
        "autoDeleteOnFailure",
    ] {
        assert!(
            properties(&document, "CreateProvisionRunRequest").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "runId",
        "sequence",
        "stage",
        "elapsedMs",
        "serverId",
        "ipv4",
        "event",
        "timestamp",
    ] {
        assert!(
            properties(&document, "ProvisionProgressEvent").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "id",
        "spec",
        "stage",
        "serverId",
        "ipv4",
        "destroyed",
        "startedAt",
        "updatedAt",
        "finishedAt",
        "destroyedAt",
        "error",
        "rollback",
        "joinTransfer",
        "events",
    ] {
        assert!(
            properties(&document, "ProvisionRunSnapshot").contains_key(key),
            "{key}"
        );
    }
}

#[test]
fn compute_schemas_use_the_wire_names() {
    let document = document();
    for key in [
        "directiveId",
        "spaceId",
        "actor",
        "target",
        "fenceToken",
        "swarmBudget",
        "handoff",
        "strictDirective",
    ] {
        assert!(
            properties(&document, "ComputeDirectiveDto").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "spaceId",
        "grants",
        "effectiveGrants",
        "explicitGrants",
        "defaultChatPolicyId",
        "workerPolicies",
        "updatedAt",
    ] {
        assert!(
            properties(&document, "SpaceComputeView").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "agentId",
        "primary",
        "policyId",
        "options",
        "preferredAccounts",
        "mode",
        "updatedAt",
    ] {
        assert!(
            properties(&document, "AgentBrainView").contains_key(key),
            "{key}"
        );
    }
    assert!(properties(&document, "ErrorBody").contains_key("code"));
}

#[test]
fn space_scoped_agent_and_roster_schemas_use_the_wire_names() {
    let document = document();
    for key in ["homeSpace", "principalKind", "relation", "brain"] {
        assert!(properties(&document, "Agent").contains_key(key), "{key}");
    }
    for key in ["homeSpace", "principalKind", "brain"] {
        assert!(properties(&document, "NewAgent").contains_key(key), "{key}");
    }
    assert!(properties(&document, "AgentChange").contains_key("principalKind"));
    for key in ["homeSpace", "principalKind"] {
        assert!(properties(&document, "AgentRow").contains_key(key), "{key}");
        assert!(
            properties(&document, "ScopeAgent").contains_key(key),
            "{key}"
        );
    }
    assert!(properties(&document, "RosterAgent").contains_key("role"));
    assert!(properties(&document, "NewChannel").contains_key("spaceId"));
    for key in ["agent", "mode"] {
        assert!(
            properties(&document, "NewThreadGuest").contains_key(key),
            "{key}"
        );
    }
    assert_eq!(
        document["components"]["schemas"]["AgentPrincipalKind"]["enum"],
        serde_json::json!(["internal_specialist", "external_principal"])
    );
    assert_eq!(
        document["components"]["schemas"]["AgentSpaceRelation"]["enum"],
        serde_json::json!(["home", "guest"])
    );
    let params = AgentsQuery::into_params(|| Some(ParameterIn::Query));
    let param_names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
    for expected in ["space", "principalKind", "includeGuests", "includeDisabled"] {
        assert!(param_names.contains(&expected), "{param_names:?}");
    }
}

#[test]
fn multi_account_routing_and_account_picker_schemas_use_the_wire_names() {
    let document = document();
    for key in [
        "connector",
        "priorityOrder",
        "replyUsesOriginal",
        "projectDefaults",
        "whenUnsure",
        "updatedAt",
    ] {
        assert!(
            properties(&document, "ConnectorRoutingView").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "priorityOrder",
        "replyUsesOriginal",
        "projectDefaults",
        "whenUnsure",
    ] {
        assert!(
            properties(&document, "ConnectorRoutingWrite").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "priorityOrder",
        "replyUsesOriginal",
        "setProjectDefaults",
        "clearProjectDefaults",
        "whenUnsure",
    ] {
        assert!(
            properties(&document, "ConnectorRoutingPatch").contains_key(key),
            "{key}"
        );
    }
    assert_eq!(
        document["components"]["schemas"]["WhenUnsurePolicy"]["enum"],
        serde_json::json!(["ask", "default"])
    );
    assert_eq!(
        document["components"]["schemas"]["StarterRulePreset"]["enum"],
        serde_json::json!(["read_only", "copy_from"])
    );
    for key in ["connectionId", "label", "account", "reason", "recommended"] {
        assert!(
            properties(&document, "AccountPickerOption").contains_key(key),
            "{key}"
        );
    }
    for key in [
        "requestId",
        "connector",
        "connectorLabel",
        "question",
        "summary",
        "actionVerb",
        "previewLabel",
        "previewBody",
        "projectKey",
        "projectLabel",
        "approvalId",
        "approvalPayloadHash",
        "taskId",
        "options",
        "resolvedConnectionId",
    ] {
        assert!(
            properties(&document, "AccountPickerBlock").contains_key(key),
            "{key}"
        );
    }
}

#[test]
fn cloud_vm_and_live_screen_schemas_use_camel_case_and_redact_token_mac() {
    let document = document();
    for key in [
        "id",
        "hostname",
        "state",
        "openInboundPorts",
        "zeroOpenPorts",
        "sshDisabled",
        "relayEndpoint",
        "encryptionMode",
        "hasDisplay",
        "activeTasks",
        "activeViewers",
        "isBilledCompute",
        "canHibernate",
        "cloudInitBytes",
    ] {
        assert!(
            properties(&document, "CloudVmSnapshot").contains_key(key),
            "CloudVmSnapshot missing {key}"
        );
    }
    for key in [
        "id",
        "vmId",
        "owner",
        "sidecarState",
        "displayBind",
        "width",
        "height",
        "maxFps",
        "enableWebrtc",
        "controlState",
        "activeViewerCount",
        "maxConcurrentViewers",
        "viewers",
    ] {
        assert!(
            properties(&document, "ScreenSessionSnapshot").contains_key(key),
            "ScreenSessionSnapshot missing {key}"
        );
    }
    let token = SignedViewerTokenDto {
        claims: ScreenViewerTokenClaimsDto {
            token_id: "tok-1".to_owned(),
            vm_id: "vm-1".to_owned(),
            session_id: "sess-1".to_owned(),
            viewer_id: "viewer-1".to_owned(),
            principal: ScreenPrincipalDto {
                kind: ScreenPrincipalKind::Human,
                id: "owner".to_owned(),
            },
            mode: ScreenAccessMode::Interactive,
            issued_at: 1_000,
            expires_at: 1_120,
        },
        mac: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
    };
    let debug = format!("{token:?}");
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains("0123456789abcdef"));
}

#[test]
fn canonical_thread_schemas_use_camel_case() {
    let document = document();
    for key in [
        "id",
        "handle",
        "title",
        "spaceId",
        "channelId",
        "status",
        "activity",
        "threadGroup",
        "threadState",
        "surface",
        "statusLabel",
        "statusSummary",
        "createdAt",
        "updatedAt",
    ] {
        assert!(
            properties(&document, "ThreadSummary").contains_key(key),
            "ThreadSummary missing {key}"
        );
    }
    let detail_all_of = document["components"]["schemas"]["ThreadDetail"]["allOf"]
        .as_array()
        .expect("ThreadDetail uses allOf");
    assert_eq!(
        detail_all_of[0]["$ref"].as_str(),
        Some("#/components/schemas/ThreadSummary")
    );
    let detail_props = detail_all_of[1]["properties"]
        .as_object()
        .expect("ThreadDetail flattened properties");
    for key in [
        "messages",
        "earlier",
        "live",
        "plan",
        "approvals",
        "artifacts",
        "links",
        "runs",
        "subThreads",
        "history",
    ] {
        assert!(detail_props.contains_key(key), "ThreadDetail missing {key}");
    }
}

#[test]
fn room_update_and_event_schemas_use_camel_case() {
    let document = document();
    for key in ["name", "description", "projectId", "spaceId", "archived"] {
        assert!(
            properties(&document, "RoomUpdateRequest").contains_key(key),
            "RoomUpdateRequest missing {key}"
        );
    }
    for key in [
        "id",
        "name",
        "spaceId",
        "visibility",
        "kind",
        "description",
        "projectId",
        "projectName",
        "archived",
    ] {
        assert!(
            properties(&document, "RoomUpdateResponse").contains_key(key),
            "RoomUpdateResponse missing {key}"
        );
    }
    for key in [
        "room", "kind", "name", "project", "spaceId", "archived", "at",
    ] {
        assert!(
            properties(&document, "RoomsEvent").contains_key(key),
            "RoomsEvent missing {key}"
        );
    }
}

#[test]
fn typing_urgency_and_thread_phase_schemas_use_camel_case() {
    let document = document();
    for key in [
        "turn",
        "seq",
        "agentId",
        "agentName",
        "state",
        "hint",
        "startedAt",
        "plan",
        "thinkingSteps",
    ] {
        assert!(
            properties(&document, "LiveTypingEvent").contains_key(key),
            "LiveTypingEvent missing {key}"
        );
    }
    for key in ["id", "label", "state"] {
        assert!(
            properties(&document, "ThinkingStep").contains_key(key),
            "ThinkingStep missing {key}"
        );
    }
    assert!(properties(&document, "Live").contains_key("thinkingSteps"));
    assert!(properties(&document, "LivePlanEvent").contains_key("thinkingSteps"));
    for key in ["title", "generatedAt", "items"] {
        assert!(
            properties(&document, "NeedsYouDigestBlock").contains_key(key),
            "NeedsYouDigestBlock missing {key}"
        );
    }
    for key in ["kind", "label", "progress"] {
        assert!(
            properties(&document, "ThreadPhase").contains_key(key),
            "ThreadPhase missing {key}"
        );
    }
    assert!(properties(&document, "Approval").contains_key("urgency"));
    assert!(properties(&document, "ThreadSummary").contains_key("phase"));
    assert!(properties(&document, "Execution").contains_key("phase"));
    assert!(properties(&document, "TaskLive").contains_key("phase"));
    assert!(properties(&document, "TaskLiveEvent").contains_key("phase"));
}
