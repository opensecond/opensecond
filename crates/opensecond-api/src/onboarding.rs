//! Onboarding First Steps contract (`/api/onboarding/*`), `MessageBlock` payloads, and
//! `onboarding_changed` SSE frames.

use serde::{Deserialize, Serialize};

use crate::chat::{ChatMessage, MessageBlock, SuggestedReply};
use crate::ids::TaskId;
use crate::time::Timestamp;

/// Named SSE event emitted on `GET /api/live` whenever onboarding progress, step states,
/// stage, completion, or dismissal changes.
pub const ONBOARDING_CHANGED_EVENT: &str = "onboarding_changed";

/// Coarse workspace onboarding stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum OnboardingStage {
    /// Owner has not completed both an AI connection and a first task yet.
    New,
    /// Workspace is active (AI + first task ready, completed, or dismissed).
    Active,
}

/// Canonical identifier for each of the 9 First Steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum OnboardingStepId {
    /// Connect an AI provider, account, or subscription.
    ConnectAi,
    /// Connect an external app or `MCP` server (`>= 1` non-AI connection).
    ConnectApps,
    /// Create the first task (`>= 1` task).
    FirstTask,
    /// Learn how specialized agents work or create a custom agent.
    MeetAgents,
    /// Review how memory works or add a personal fact/rule.
    Memory,
    /// Understand hosting modes (`local`, `self_hosted`, optional `hosted`) or pair another
    /// device/machine.
    HostingDevices,
    /// Pair a mobile client (`iOS` or `Android`).
    PhoneApp,
    /// Optional: organize work across dedicated Spaces (`>= 2` spaces).
    Spaces,
    /// Optional: set a ranked goal (`>= 1` goal).
    Goals,
}

impl OnboardingStepId {
    /// Every First Step in canonical display order (always 9 steps).
    pub const ALL: [Self; 9] = [
        Self::ConnectAi,
        Self::ConnectApps,
        Self::FirstTask,
        Self::MeetAgents,
        Self::Memory,
        Self::HostingDevices,
        Self::PhoneApp,
        Self::Spaces,
        Self::Goals,
    ];

    /// Total number of First Steps.
    pub const TOTAL_COUNT: u32 = 9;

    /// Number of required (non-optional) First Steps.
    pub const REQUIRED_COUNT: u32 = 7;

    /// Canonical `snake_case` step identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ConnectAi => "connect_ai",
            Self::ConnectApps => "connect_apps",
            Self::FirstTask => "first_task",
            Self::MeetAgents => "meet_agents",
            Self::Memory => "memory",
            Self::HostingDevices => "hosting_devices",
            Self::PhoneApp => "phone_app",
            Self::Spaces => "spaces",
            Self::Goals => "goals",
        }
    }

    /// Parses a `snake_case` step identifier.
    #[must_use]
    pub fn from_str_id(value: &str) -> Option<Self> {
        match value {
            "connect_ai" => Some(Self::ConnectAi),
            "connect_apps" => Some(Self::ConnectApps),
            "first_task" => Some(Self::FirstTask),
            "meet_agents" => Some(Self::MeetAgents),
            "memory" => Some(Self::Memory),
            "hosting_devices" => Some(Self::HostingDevices),
            "phone_app" => Some(Self::PhoneApp),
            "spaces" => Some(Self::Spaces),
            "goals" => Some(Self::Goals),
            _ => None,
        }
    }

    /// Whether this step is optional for overall onboarding completion.
    #[must_use]
    pub const fn is_optional(self) -> bool {
        matches!(self, Self::Spaces | Self::Goals)
    }

    /// Whether this step supports explicit user acknowledgement (`ack`).
    #[must_use]
    pub const fn can_ack(self) -> bool {
        matches!(self, Self::MeetAgents | Self::Memory | Self::HostingDevices)
    }

    /// Short display title for the checklist.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::ConnectAi => "Connect AI",
            Self::ConnectApps => "Connect your apps",
            Self::FirstTask => "Run your first task",
            Self::MeetAgents => "Meet your agents",
            Self::Memory => "Teach your memory",
            Self::HostingDevices => "Hosting & devices",
            Self::PhoneApp => "Get the phone app",
            Self::Spaces => "Create a Space",
            Self::Goals => "Set a goal",
        }
    }

    /// Concise description of what completes the step.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::ConnectAi => {
                "Choose an AI provider, account, or subscription for your assistant."
            }
            Self::ConnectApps => "Link Gmail, Calendar, Slack, Notion, or another tool.",
            Self::FirstTask => "Delegate a concrete task so the assistant works it in a thread.",
            Self::MeetAgents => "See how focused agents handle specialized work or add your own.",
            Self::Memory => "Review how facts and rules stay personal, or save your first one.",
            Self::HostingDevices => {
                "Keep running locally, move to self-hosted, or pair another machine."
            }
            Self::PhoneApp => "Pair an iOS or Android device for alerts and approvals on the go.",
            Self::Spaces => "Optional: separate work, projects, or household contexts into Spaces.",
            Self::Goals => "Optional: track high-level goals on the Goals Compass.",
        }
    }
}

/// Effective status of a First Step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum OnboardingStepStatus {
    /// Not completed or skipped yet.
    Todo,
    /// Completed via live workspace readiness or allowed acknowledgement.
    Done,
    /// Explicitly skipped while live readiness is still false.
    Skipped,
}

/// Mutation requested on `POST /api/onboarding/steps/{step_id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum OnboardingStepAction {
    /// Acknowledge an informational step (`meet_agents`, `memory`, `hosting_devices`).
    Ack,
    /// Temporarily skip this step (overridden automatically if live readiness becomes true).
    Skip,
    /// Clear any persisted `ack` or `skip` override.
    Reset,
}

/// Request body for `POST /api/onboarding/steps/{step_id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct OnboardingStepActionRequest {
    /// Action to apply to the target step.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub action: OnboardingStepAction,
}

/// How `POST /api/onboarding/steps/{step_id}/open` answered in `# Main`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum OnboardingStepOpenMode {
    /// Deterministic zero-LLM assistant reply carrying a live `MessageBlock`.
    InstantBlock,
    /// Deterministic guided prompt with `suggestedReplies` for interactive setup.
    GuidedPrompt,
}

/// Workspace hosting mode surfaced on `hosting_choices`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum HostingMode {
    /// Runs directly on the owner's local computer.
    Local,
    /// Runs on an owner-managed server or promoted primary machine.
    SelfHosted,
    /// Runs on an optional distribution-configured hosted provider.
    Hosted,
}

/// Live evaluation of a single First Step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingStepState {
    /// Canonical step identifier.
    pub id: OnboardingStepId,
    /// Display title.
    pub title: String,
    /// Short explanation of the step.
    pub summary: String,
    /// Whether this step is optional.
    pub optional: bool,
    /// Current effective status (live truth wins over `skip`).
    pub status: OnboardingStepStatus,
    /// Whether live workspace state satisfies this step independently of overrides.
    pub live_done: bool,
    /// Live human-readable detail explaining current readiness.
    pub detail: String,
    /// Whether `action: "ack"` is allowed for this step.
    pub can_ack: bool,
}

/// Full onboarding state returned by `GET /api/onboarding` and mutation routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingStateResponse {
    /// Workspace stage (`new` or `active`).
    pub stage: OnboardingStage,
    /// Number of steps currently in `done` status (out of 9).
    pub done_count: u32,
    /// Total number of First Steps (always 9).
    pub total_count: u32,
    /// Number of required steps currently in `done` status (out of 7).
    pub required_done_count: u32,
    /// Total number of required First Steps (always 7).
    pub required_total_count: u32,
    /// Next `todo` step in canonical order, if not dismissed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step_id: Option<OnboardingStepId>,
    /// Whether the checklist was explicitly dismissed.
    pub dismissed: bool,
    /// Whether all required First Steps are settled (`done` or `skipped`).
    pub completed: bool,
    /// Timestamp when the checklist was dismissed, if dismissed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_at: Option<Timestamp>,
    /// Timestamp when required steps first became completed, if completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<Timestamp>,
    /// Timestamp when `# Main` was seeded with the initial onboarding greeting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_chat_seeded_at: Option<Timestamp>,
    /// Timestamp when the one-time `how_tasks_work` block was shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how_tasks_work_shown_at: Option<Timestamp>,
    /// All 9 steps in canonical order.
    pub steps: Vec<OnboardingStepState>,
}

/// Response returned by `POST /api/onboarding/seed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingSeedResponse {
    /// `true` when this call inserted the initial greeting into an empty `# Main`.
    pub seeded: bool,
    /// The newly seeded assistant message in `# Main`, when `seeded` is `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<ChatMessage>,
    /// Current onboarding checklist state.
    pub state: OnboardingStateResponse,
}

/// Response returned by `POST /api/onboarding/steps/{step_id}/open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingOpenStepResponse {
    /// Opened step identifier.
    pub step_id: OnboardingStepId,
    /// Whether the step returned an instant structured block or a guided prompt.
    pub mode: OnboardingStepOpenMode,
    /// User turn bubble appended to `# Main`, if one was created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_message: Option<ChatMessage>,
    /// Assistant reply appended to `# Main`.
    pub assistant_message: ChatMessage,
    /// Structured blocks attached to `assistant_message`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<MessageBlock>,
    /// One-tap follow-up chips attached to `assistant_message`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_replies: Vec<SuggestedReply>,
    /// Current onboarding checklist state after opening the step.
    pub state: OnboardingStateResponse,
}

/// Live `onboarding_changed` SSE payload emitted on `GET /api/live`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingChangedEvent {
    /// Current workspace stage.
    pub stage: OnboardingStage,
    /// Number of steps currently `done` (out of 9).
    pub done_count: u32,
    /// Total number of First Steps (9).
    pub total_count: u32,
    /// Number of required steps currently `done` (out of 7).
    pub required_done_count: u32,
    /// Total number of required steps (7).
    pub required_total_count: u32,
    /// Next `todo` step, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step_id: Option<OnboardingStepId>,
    /// Whether onboarding is dismissed.
    pub dismissed: bool,
    /// Whether required onboarding steps are completed.
    pub completed: bool,
    /// Step identifiers whose status changed since the previous emission, if any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_steps: Vec<OnboardingStepId>,
    /// UTC timestamp when the change was observed.
    pub emitted_at: Timestamp,
}

/// Live 9-step checklist payload for [`MessageBlock::FirstSteps`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FirstStepsBlock {
    /// Current workspace stage.
    pub stage: OnboardingStage,
    /// Number of steps currently `done` (out of 9).
    pub done_count: u32,
    /// Total number of steps (9).
    pub total_count: u32,
    /// Number of required steps currently `done` (out of 7).
    pub required_done_count: u32,
    /// Total number of required steps (7).
    pub required_total_count: u32,
    /// Next `todo` step, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step_id: Option<OnboardingStepId>,
    /// Whether onboarding is dismissed.
    pub dismissed: bool,
    /// Whether required steps are completed.
    pub completed: bool,
    /// All 9 steps with live status and detail.
    pub steps: Vec<OnboardingStepState>,
}

/// Summary of one featured connector inside [`ConnectAppsBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingConnectorCard {
    /// Catalog identifier (`gmail`, `google-calendar`, `slack`, `notion`).
    pub id: String,
    /// Display name.
    pub title: String,
    /// Concise summary of capabilities.
    pub description: String,
    /// Whether at least one usable connection exists.
    pub connected: bool,
    /// Active connection identifiers matching this connector.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connection_ids: Vec<String>,
}

/// Live app/connector onboarding block for [`MessageBlock::ConnectApps`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectAppsBlock {
    /// Number of currently connected non-AI apps/MCP servers.
    pub connected_count: u32,
    /// Total entries available in `/api/connections/catalog`.
    pub catalog_total_count: u32,
    /// Featured connectors (`gmail`, `google-calendar`, `slack`, `notion`) with live state.
    pub featured: Vec<OnboardingConnectorCard>,
    /// Relative route to browse the full catalog.
    pub browse_route: String,
}

/// Example specialized agent shown inside [`AgentsIntroBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingAgentExample {
    /// Example agent name.
    pub name: String,
    /// Role summary.
    pub role: String,
    /// What this agent focuses on.
    pub summary: String,
}

/// Agents overview block for [`MessageBlock::AgentsIntro`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentsIntroBlock {
    /// Number of configured custom agents beyond `main`.
    pub custom_agents_count: u32,
    /// Whether `meet_agents` is currently acknowledged or done.
    pub acknowledged: bool,
    /// Key architectural properties of OpenSecond agents.
    pub highlights: Vec<String>,
    /// Concrete starter agent patterns.
    pub examples: Vec<OnboardingAgentExample>,
}

/// One memory layer described inside [`MemoryIntroBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingMemoryLayer {
    /// Layer title.
    pub title: String,
    /// What it stores and how the owner edits or forgets it.
    pub summary: String,
}

/// Memory overview block for [`MessageBlock::MemoryIntro`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MemoryIntroBlock {
    /// Stored user facts count.
    pub facts_count: u32,
    /// Standing rules/lessons count.
    pub rules_count: u32,
    /// Whether `memory` is currently acknowledged or done.
    pub acknowledged: bool,
    /// Overview of the workspace memory layers.
    pub layers: Vec<OnboardingMemoryLayer>,
}

/// One hosting choice inside [`HostingChoicesBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HostingChoiceOption {
    /// Hosting mode identifier.
    pub mode: HostingMode,
    /// Display title.
    pub title: String,
    /// Concise operational description.
    pub summary: String,
    /// Whether this option matches the server's active hosting mode.
    pub current: bool,
    /// Whether this option is available in the current server distribution.
    pub available: bool,
    /// Optional provider setup/info URL from distribution configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Live hosting and devices block for [`MessageBlock::HostingChoices`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HostingChoicesBlock {
    /// Effective current hosting mode.
    pub current_mode: HostingMode,
    /// Active workspace handover role (`primary` or `runner`).
    pub workspace_role: String,
    /// Number of signed-in devices.
    pub paired_devices_count: u32,
    /// Number of configured/paired runner machines.
    pub paired_machines_count: u32,
    /// Whether a public URL or relay uplink is configured.
    pub remote_reachable: bool,
    /// Available hosting options driven by server/distribution configuration.
    pub options: Vec<HostingChoiceOption>,
}

/// Live phone pairing block for [`MessageBlock::PhonePairQr`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PhonePairQrBlock {
    /// Whether a mobile device (`iOS`/`Android`) is currently paired.
    pub mobile_paired: bool,
    /// Fresh single-use pairing code (`ABCD-EFGH`), if minted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Pairing deep link encoded for `QR` rendering, when machine identity is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// When the freshly minted code expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    /// Helpful pairing hint when a link could not be generated or a phone is already paired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One pillar explained inside [`HowTasksWorkBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OnboardingTaskPillar {
    /// Pillar heading.
    pub title: String,
    /// Explanation of how tasks behave in OpenSecond.
    pub summary: String,
}

/// One-time task explanation block for [`MessageBlock::HowTasksWork`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct HowTasksWorkBlock {
    /// First task's id, when triggered by task creation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// First task's title, when triggered by task creation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_title: Option<String>,
    /// Core pillars of task threads, plans, and asks.
    pub pillars: Vec<OnboardingTaskPillar>,
}
