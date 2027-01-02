//! A room's chat: its messages, their files and references, and pages of history.
//!
//! The server keeps every room's chat and only adds to it; message ids grow with time. A client
//! holds what it has seen and joins each page it fetches into that ([`join`]).

use serde::{Deserialize, Serialize};

use crate::ids::{MessageId, RoomId, TaskId};
use crate::open_enum::open_enum;
use crate::serde_util::is_false;
use crate::time::Timestamp;

/// The most messages one page of history (and the state's `chat`) holds: the newest of the range
/// asked for.
pub const PAGE_SIZE: usize = 60;

open_enum! {
    /// What kind of file a chat file is, from its name.
    pub enum FileKind {
        /// A picture: shown in the bubble.
        Image = "image",
        /// A video: plays in place.
        Video = "video",
        /// An HTML report (files the assistant sends).
        Html = "html",
        /// Anything else.
        File = "file",
    }
}

/// A file in the chat: one the person attached (stored by `POST /api/uploads`) or one sent to
/// them. Send it back whole with a `TalkRequest`: the server only takes files whose
/// `path` is in its uploads folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ChatFile {
    /// Its name, as shown.
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::not_blank)))]
    pub name: String,
    /// Where to fetch it, relative to the server (`/uploads/...`); behind the same sign-in.
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::not_blank)))]
    pub url: String,
    /// Picture, video or other.
    #[cfg_attr(feature = "validate", garde(skip))]
    pub kind: FileKind,
    /// Where it is on the server. Required when sent back, and never with `..` in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(required, custom(crate::rules::no_parent_segments))
    )]
    pub path: Option<String>,
    /// Optional intrinsic image width in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub width: Option<u32>,
    /// Optional intrinsic image height in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub height: Option<u32>,
    /// Optional base64-encoded `ThumbHash` placeholder for instant frame-0 image layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub thumbhash: Option<String>,
}

impl ChatFile {
    /// Whether it is an HTML report: by its kind, or by its name for files stored as plain files.
    #[must_use]
    pub fn is_html(&self) -> bool {
        let name = self.name.to_ascii_lowercase();
        self.kind == FileKind::Html
            || std::path::Path::new(&name)
                .extension()
                .is_some_and(|ext| ext == "html" || ext == "htm")
    }
}

open_enum! {
    /// What a chip under an answer points at.
    pub enum RefKind {
        /// A task.
        Task = "task",
        /// A pull request.
        Pr = "pr",
        /// A report (an HTML file or page).
        Report = "report",
        /// A card on a board.
        Card = "card",
        /// A ticket in a tracker.
        Ticket = "ticket",
        /// A file.
        File = "file",
        /// A task thread (from a parent roll-up message).
        Thread = "thread",
    }
}

/// What an answer is about, as a chip under it: a task, a pull request, a report, a card, a
/// ticket, or a task thread. Only the fields of its kind are sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MessageRef {
    /// What it points at.
    pub kind: RefKind,
    /// The chip's text: a task's key, `PR #3` or `Report`.
    pub label: String,
    /// The task it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// A longer name (the task's title, the repository).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Where it opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A file's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Target thread room id (set on `thread` chips).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomId>,
    /// Roll-up trigger for a `thread` chip (`done`, `blocked`, `ask`, `plan_step`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<crate::node::RollupTrigger>,
}

/// The message a reply quotes, as its bubble shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Quote {
    /// The quoted message.
    pub id: MessageId,
    /// Whether the person wrote it.
    pub mine: bool,
    /// When it was said.
    pub at: Option<Timestamp>,
    /// Its first 160 characters or so, or the exact quoted excerpt when `quoted` is true.
    pub text: String,
    /// Its first picture or video.
    pub file: Option<ChatFile>,
    /// True when `text` is a user-selected excerpt rather than an auto-truncated preview of the
    /// whole message. Omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub quoted: bool,
    /// What the person said about this quote in particular. Omitted for a bare quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// Structured provenance showing where a recalled memory originated (`"Remembered from <label>"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MemoryAttribution {
    /// Source room or thread id where the recalled memory originated, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_id: Option<RoomId>,
    /// Concise display label shown in `"Remembered from <label>"`.
    pub label: String,
    /// Optional recalled memory or episode identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_id: Option<String>,
    /// Optional short excerpt shown when inspecting the attribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

/// One chat message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "wire DTO carrying independent boolean message flags"
)]
pub struct ChatMessage {
    /// Its id: it keeps it whatever happens around it.
    pub id: MessageId,
    /// The person wrote it (otherwise the assistant did, or it is an event).
    pub mine: bool,
    /// The server's own line (an event, a check-in), not a conversation turn. Sent only when
    /// true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub event: bool,
    /// The text (Markdown).
    pub text: String,
    /// How long ago, short (`4m`, `3h`), as of when the server answered.
    pub time: String,
    /// When it was said.
    pub at: Timestamp,
    /// What the person attached.
    #[serde(default)]
    pub files: Vec<ChatFile>,
    /// The message this one replies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Quote>,
    /// All messages and excerpts this reply quotes, in order. Sent only when non-empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<Quote>,
    /// What an answer is about. Sent only when there are some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<MessageRef>,
    /// An answer's trace in numbers, when its turn used tools: the collapsed line under it.
    /// `GET /api/messages/{id}/trace` gives the steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<crate::trace::TraceSummary>,
    /// Task threads branched from this message (`↳ Title · state · done/total · N replies`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<crate::task_thread::AnchorThread>,
    /// Structured metadata when this message is a child thread roll-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollup: Option<crate::node::RollupMeta>,
    /// Whether this message is pinned in its room. Sent only when true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// Tasks the assistant proposed with this answer, each a card the person starts or sets
    /// aside. Sent only when there are some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<crate::proposals::TaskProposal>,
    /// One-tap answers the assistant offered with this answer. The apps show them only while
    /// it is the room's latest message, and the server drops them once the person writes again.
    /// Sent only when there are some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_replies: Vec<SuggestedReply>,
    /// The Agent principal that authored this message, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Structured interactive cards attached to this message. Sent only when there are some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<MessageBlock>,
    /// Structured memory provenance shown as a subtle tappable `"Remembered from <label>"` line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recalled_from: Vec<MemoryAttribution>,
    /// Whether this message is queued waiting for the agent to finish its current turn
    /// (or held unread after a stop). Omitted when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub queued: bool,
}

/// Extensible structured card attached to a [`ChatMessage`].
///
/// Unknown `kind` values deserialize into [`Self::Unknown`] so older clients ignore newer cards
/// without dropping the message, and unknown blocks round-trip losslessly.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MessageBlock {
    /// Live 9-step First Steps checklist.
    FirstSteps(crate::onboarding::FirstStepsBlock),
    /// Live connector catalog overview and quick-connect cards.
    ConnectApps(crate::onboarding::ConnectAppsBlock),
    /// Overview of specialized agents and examples.
    AgentsIntro(crate::onboarding::AgentsIntroBlock),
    /// Overview of personal memory layers, facts, and rules.
    MemoryIntro(crate::onboarding::MemoryIntroBlock),
    /// Open-core hosting mode choices (`local`, `self_hosted`, optional `hosted`).
    HostingChoices(crate::onboarding::HostingChoicesBlock),
    /// Fresh mobile pairing code and link payload for QR rendering.
    PhonePairQr(crate::onboarding::PhonePairQrBlock),
    /// One-time guide explaining how task threads, plans, and asks work.
    HowTasksWork(crate::onboarding::HowTasksWorkBlock),
    /// Inline `Needs you` card asking which connected account to use.
    AccountPicker(Box<crate::connections::AccountPickerBlock>),
    /// Inline decision or question card rendered inside a Thread timeline.
    Decision(Box<DecisionCardBlock>),
    /// Inline delegation fan-out rollup card rendered inside a parent Thread timeline.
    DelegationGroup(Box<crate::delegation::DelegationGroupBlock>),
    /// Inline 1-hour Needs You channel digest rollup card.
    NeedsYouDigest(Box<crate::needs_you::NeedsYouDigestBlock>),
    /// Centered in-chat system event pill for group membership and participation updates.
    GroupEvent(Box<GroupEventBlock>),
    /// Structured incident report card posted into the `#ops` channel.
    IncidentReport(Box<crate::ops::IncidentReportBlock>),
    /// Quiet receipt pill attached to a message that was reported to `#ops`.
    OpsReportReceipt(Box<crate::ops::OpsReportReceiptBlock>),
    /// Inline issue card rendered in `# issues` and source chats.
    IssueCard(Box<crate::issues::IssueCardBlock>),
    /// Inline issue list rendered in `# issues`.
    IssueList(Box<crate::issues::IssueListBlock>),
    /// Inline duplicate-check prompt rendered in `# issues`.
    IssueDuplicate(Box<crate::issues::IssueDuplicateBlock>),
    /// Lightweight inline prompt card offering one or more tappable actions.
    ActionPrompt(Box<ActionPromptBlock>),
    /// Lightweight inline card pointing to a thread spawned from the conversation.
    SpawnedThread(Box<SpawnedThreadBlock>),
    /// Lightweight inline card confirming a newly hatched bot.
    BotHatched(Box<BotHatchedBlock>),
    /// Forward-compatible fallback for block kinds unknown to this client version.
    Unknown {
        /// Wire kind discriminator.
        kind: String,
        /// Uninterpreted JSON payload.
        payload: serde_json::Value,
    },
}

impl MessageBlock {
    /// Wire kind discriminator (`"first_steps"`, `"connect_apps"`, ...).
    #[must_use]
    pub fn kind(&self) -> &str {
        match self {
            Self::FirstSteps(_) => "first_steps",
            Self::ConnectApps(_) => "connect_apps",
            Self::AgentsIntro(_) => "agents_intro",
            Self::MemoryIntro(_) => "memory_intro",
            Self::HostingChoices(_) => "hosting_choices",
            Self::PhonePairQr(_) => "phone_pair_qr",
            Self::HowTasksWork(_) => "how_tasks_work",
            Self::AccountPicker(_) => "account_picker",
            Self::Decision(_) => "decision",
            Self::DelegationGroup(_) => "delegation_group",
            Self::NeedsYouDigest(_) => "needs_you_digest",
            Self::GroupEvent(_) => "group_event",
            Self::IncidentReport(_) => "incident_report",
            Self::OpsReportReceipt(_) => "ops_report_receipt",
            Self::IssueCard(_) => "issue_card",
            Self::IssueList(_) => "issue_list",
            Self::IssueDuplicate(_) => "issue_duplicate",
            Self::ActionPrompt(_) => "action_prompt",
            Self::SpawnedThread(_) => "spawned_thread",
            Self::BotHatched(_) => "bot_hatched",
            Self::Unknown { kind, .. } => kind.as_str(),
        }
    }

    /// Serializes only the block's `payload` value as JSON text for database persistence.
    ///
    /// # Errors
    ///
    /// Returns [`serde_json::Error`] if the payload cannot be serialized.
    pub fn payload_json(&self) -> Result<String, serde_json::Error> {
        match self {
            Self::FirstSteps(payload) => serde_json::to_string(payload),
            Self::ConnectApps(payload) => serde_json::to_string(payload),
            Self::AgentsIntro(payload) => serde_json::to_string(payload),
            Self::MemoryIntro(payload) => serde_json::to_string(payload),
            Self::HostingChoices(payload) => serde_json::to_string(payload),
            Self::PhonePairQr(payload) => serde_json::to_string(payload),
            Self::HowTasksWork(payload) => serde_json::to_string(payload),
            Self::AccountPicker(payload) => serde_json::to_string(payload),
            Self::Decision(payload) => serde_json::to_string(payload),
            Self::DelegationGroup(payload) => serde_json::to_string(payload),
            Self::NeedsYouDigest(payload) => serde_json::to_string(payload),
            Self::GroupEvent(payload) => serde_json::to_string(payload),
            Self::IncidentReport(payload) => serde_json::to_string(payload),
            Self::OpsReportReceipt(payload) => serde_json::to_string(payload),
            Self::IssueCard(payload) => serde_json::to_string(payload),
            Self::IssueList(payload) => serde_json::to_string(payload),
            Self::IssueDuplicate(payload) => serde_json::to_string(payload),
            Self::ActionPrompt(payload) => serde_json::to_string(payload),
            Self::SpawnedThread(payload) => serde_json::to_string(payload),
            Self::BotHatched(payload) => serde_json::to_string(payload),
            Self::Unknown { payload, .. } => serde_json::to_string(payload),
        }
    }

    /// Reconstructs a [`MessageBlock`] from a stored `(kind, payload_json)` pair.
    ///
    /// Unknown `kind` strings return [`Self::Unknown`] rather than failing.
    ///
    /// # Errors
    ///
    /// Returns [`serde_json::Error`] if `payload_json` is invalid JSON or does not match the
    /// expected schema of a known `kind`.
    pub fn from_stored(kind: &str, payload_json: &str) -> Result<Self, serde_json::Error> {
        let value: serde_json::Value = serde_json::from_str(payload_json)?;
        Self::from_kind_and_value(kind.to_owned(), value)
    }

    /// Reconstructs a [`MessageBlock`] from a `(kind, payload)` pair.
    ///
    /// # Errors
    ///
    /// Returns [`serde_json::Error`] if `payload` does not match a known `kind`'s schema.
    pub fn from_kind_and_value(
        kind: String,
        payload: serde_json::Value,
    ) -> Result<Self, serde_json::Error> {
        match kind.as_str() {
            "first_steps" => Ok(Self::FirstSteps(serde_json::from_value(payload)?)),
            "connect_apps" => Ok(Self::ConnectApps(serde_json::from_value(payload)?)),
            "agents_intro" => Ok(Self::AgentsIntro(serde_json::from_value(payload)?)),
            "memory_intro" => Ok(Self::MemoryIntro(serde_json::from_value(payload)?)),
            "hosting_choices" => Ok(Self::HostingChoices(serde_json::from_value(payload)?)),
            "phone_pair_qr" => Ok(Self::PhonePairQr(serde_json::from_value(payload)?)),
            "how_tasks_work" => Ok(Self::HowTasksWork(serde_json::from_value(payload)?)),
            "account_picker" => Ok(Self::AccountPicker(serde_json::from_value(payload)?)),
            "decision" => Ok(Self::Decision(serde_json::from_value(payload)?)),
            "delegation_group" => Ok(Self::DelegationGroup(serde_json::from_value(payload)?)),
            "needs_you_digest" => Ok(Self::NeedsYouDigest(serde_json::from_value(payload)?)),
            "group_event" => Ok(Self::GroupEvent(serde_json::from_value(payload)?)),
            "incident_report" => Ok(Self::IncidentReport(serde_json::from_value(payload)?)),
            "ops_report_receipt" => Ok(Self::OpsReportReceipt(serde_json::from_value(payload)?)),
            "issue_card" => Ok(Self::IssueCard(serde_json::from_value(payload)?)),
            "issue_list" => Ok(Self::IssueList(serde_json::from_value(payload)?)),
            "issue_duplicate" => Ok(Self::IssueDuplicate(serde_json::from_value(payload)?)),
            "action_prompt" => Ok(Self::ActionPrompt(serde_json::from_value(payload)?)),
            "spawned_thread" => Ok(Self::SpawnedThread(serde_json::from_value(payload)?)),
            "bot_hatched" => Ok(Self::BotHatched(serde_json::from_value(payload)?)),
            _ => Ok(Self::Unknown { kind, payload }),
        }
    }
}

impl Serialize for MessageBlock {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Envelope<'a, T: Serialize + ?Sized> {
            kind: &'a str,
            payload: &'a T,
        }

        fn env<'a, S: serde::Serializer, T: Serialize + ?Sized>(
            kind: &'a str,
            payload: &'a T,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            Envelope { kind, payload }.serialize(serializer)
        }

        match self {
            Self::FirstSteps(p) => env("first_steps", p, serializer),
            Self::ConnectApps(p) => env("connect_apps", p, serializer),
            Self::AgentsIntro(p) => env("agents_intro", p, serializer),
            Self::MemoryIntro(p) => env("memory_intro", p, serializer),
            Self::HostingChoices(p) => env("hosting_choices", p, serializer),
            Self::PhonePairQr(p) => env("phone_pair_qr", p, serializer),
            Self::HowTasksWork(p) => env("how_tasks_work", p, serializer),
            Self::AccountPicker(p) => env("account_picker", p, serializer),
            Self::Decision(p) => env("decision", p, serializer),
            Self::DelegationGroup(p) => env("delegation_group", p, serializer),
            Self::NeedsYouDigest(p) => env("needs_you_digest", p, serializer),
            Self::GroupEvent(p) => env("group_event", p, serializer),
            Self::IncidentReport(p) => env("incident_report", p, serializer),
            Self::OpsReportReceipt(p) => env("ops_report_receipt", p, serializer),
            Self::IssueCard(p) => env("issue_card", p, serializer),
            Self::IssueList(p) => env("issue_list", p, serializer),
            Self::IssueDuplicate(p) => env("issue_duplicate", p, serializer),
            Self::ActionPrompt(p) => env("action_prompt", p, serializer),
            Self::SpawnedThread(p) => env("spawned_thread", p, serializer),
            Self::BotHatched(p) => env("bot_hatched", p, serializer),
            Self::Unknown { kind, payload } => env(kind, payload, serializer),
        }
    }
}

impl<'de> Deserialize<'de> for MessageBlock {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct RawEnvelope {
            kind: String,
            #[serde(default)]
            payload: serde_json::Value,
        }

        let raw = RawEnvelope::deserialize(deserializer)?;
        Self::from_kind_and_value(raw.kind, raw.payload).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "openapi")]
impl utoipa::PartialSchema for MessageBlock {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        use utoipa::openapi::Ref;
        use utoipa::openapi::schema::{AnyOfBuilder, ObjectBuilder, Schema, Type};

        let typed_variant = |kind_name: &str, payload_schema: &str| {
            ObjectBuilder::new()
                .schema_type(Type::Object)
                .property(
                    "kind",
                    ObjectBuilder::new()
                        .schema_type(Type::String)
                        .enum_values(Some([kind_name])),
                )
                .required("kind")
                .property("payload", Ref::from_schema_name(payload_schema))
                .required("payload")
                .build()
        };

        let unknown_variant = ObjectBuilder::new()
            .schema_type(Type::Object)
            .property("kind", ObjectBuilder::new().schema_type(Type::String))
            .required("kind")
            .property(
                "payload",
                <serde_json::Value as utoipa::PartialSchema>::schema(),
            )
            .required("payload")
            .build();

        utoipa::openapi::RefOr::T(Schema::AnyOf(
            AnyOfBuilder::new()
                .item(typed_variant("first_steps", "FirstStepsBlock"))
                .item(typed_variant("connect_apps", "ConnectAppsBlock"))
                .item(typed_variant("agents_intro", "AgentsIntroBlock"))
                .item(typed_variant("memory_intro", "MemoryIntroBlock"))
                .item(typed_variant("hosting_choices", "HostingChoicesBlock"))
                .item(typed_variant("phone_pair_qr", "PhonePairQrBlock"))
                .item(typed_variant("how_tasks_work", "HowTasksWorkBlock"))
                .item(typed_variant("account_picker", "AccountPickerBlock"))
                .item(typed_variant("decision", "DecisionCardBlock"))
                .item(typed_variant("delegation_group", "DelegationGroupBlock"))
                .item(typed_variant("needs_you_digest", "NeedsYouDigestBlock"))
                .item(typed_variant("group_event", "GroupEventBlock"))
                .item(typed_variant("incident_report", "IncidentReportBlock"))
                .item(typed_variant("ops_report_receipt", "OpsReportReceiptBlock"))
                .item(typed_variant("issue_card", "IssueCardBlock"))
                .item(typed_variant("issue_list", "IssueListBlock"))
                .item(typed_variant("issue_duplicate", "IssueDuplicateBlock"))
                .item(typed_variant("action_prompt", "ActionPromptBlock"))
                .item(typed_variant("spawned_thread", "SpawnedThreadBlock"))
                .item(typed_variant("bot_hatched", "BotHatchedBlock"))
                .item(unknown_variant)
                .description(Some(
                    "Typed interactive card attached to a chat message (plus unknown fallback)",
                ))
                .build(),
        ))
    }
}

#[cfg(feature = "openapi")]
impl utoipa::ToSchema for MessageBlock {
    fn schemas(
        schemas: &mut Vec<(
            String,
            utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
        )>,
    ) {
        fn push<T: utoipa::ToSchema>(
            schemas: &mut Vec<(
                String,
                utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
            )>,
        ) {
            schemas.push((T::name().into_owned(), T::schema()));
            T::schemas(schemas);
        }

        push::<crate::onboarding::FirstStepsBlock>(schemas);
        push::<crate::onboarding::ConnectAppsBlock>(schemas);
        push::<crate::onboarding::AgentsIntroBlock>(schemas);
        push::<crate::onboarding::MemoryIntroBlock>(schemas);
        push::<crate::onboarding::HostingChoicesBlock>(schemas);
        push::<crate::onboarding::PhonePairQrBlock>(schemas);
        push::<crate::onboarding::HowTasksWorkBlock>(schemas);
        push::<crate::connections::AccountPickerBlock>(schemas);
        push::<DecisionCardState>(schemas);
        push::<DecisionCardBlock>(schemas);
        push::<crate::delegation::DelegationGroupBlock>(schemas);
        push::<crate::needs_you::NeedsYouDigestBlock>(schemas);
        push::<GroupEventBlock>(schemas);
        push::<crate::ops::OpsReportStatus>(schemas);
        push::<crate::ops::OpsClientTelemetry>(schemas);
        push::<crate::ops::IncidentSourceMeta>(schemas);
        push::<crate::ops::IncidentRuntimeMeta>(schemas);
        push::<crate::ops::IncidentLinkedWork>(schemas);
        push::<crate::ops::IncidentContextMessage>(schemas);
        push::<crate::ops::IncidentReportBlock>(schemas);
        push::<crate::ops::OpsReportReceiptBlock>(schemas);
        push::<crate::issues::IssueCardBlock>(schemas);
        push::<crate::issues::IssueListItem>(schemas);
        push::<crate::issues::IssueListBlock>(schemas);
        push::<crate::issues::IssueDuplicateBlock>(schemas);
        push::<ActionPromptButton>(schemas);
        push::<ActionPromptBlock>(schemas);
        push::<SpawnedThreadBlock>(schemas);
        push::<BotHatchedBlock>(schemas);
    }
}

/// One tappable button inside an inline [`ActionPromptBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ActionPromptButton {
    /// Stable action identifier sent to `POST /api/messages/{id}/actions/{action_id}`.
    pub id: String,
    /// Short button label shown in chat.
    pub label: String,
    /// Optional visual emphasis (`"primary"`, `"secondary"`, or `"danger"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Optional reply text posted back into the room when tapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_text: Option<String>,
}

/// Lightweight inline prompt card offering one or more tappable actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ActionPromptBlock {
    /// Concise prompt sentence shown above the buttons.
    pub prompt: String,
    /// Tappable action buttons.
    #[serde(default)]
    pub actions: Vec<ActionPromptButton>,
    /// Action id chosen once resolved, when answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_action_id: Option<String>,
    /// Display label of the chosen action once resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_label: Option<String>,
}

/// Lightweight inline card pointing to a thread spawned from the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SpawnedThreadBlock {
    /// The spawned bounded thread's room id.
    pub thread_id: RoomId,
    /// Short display title of the spawned thread.
    pub title: String,
    /// Concise live status word (`"running"`, `"done"`, `"blocked"`, etc.).
    pub status: String,
    /// Optional assigned bot id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Optional assigned bot display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Optional single-line summary shown under the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// Lightweight inline card confirming a newly hatched bot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BotHatchedBlock {
    /// Newly created bot's agent id.
    pub agent_id: String,
    /// Display name of the new bot.
    pub name: String,
    /// Optional avatar slug or emoji.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Optional accent color token or hex string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Concise one-line description of what the bot does.
    pub purpose: String,
    /// Optional 1:1 DM room id for the newly hatched bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_room_id: Option<RoomId>,
    /// Optional connector id suggested to connect next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_connector: Option<String>,
}

/// `POST /api/messages/{id}/actions/{action_id}`: resolves an inline [`ActionPromptBlock`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct ResolveActionPromptRequest {
    /// Optional resolved button label override echoed onto the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 120)))]
    pub label: Option<String>,
    /// Optional short user note captured when resolving the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 2_000)))]
    pub note: Option<String>,
}

/// Response body for `POST /api/messages/{id}/actions/{action_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ResolveActionPromptResponse {
    /// The message holding the resolved action prompt block.
    pub message_id: MessageId,
    /// The action button identifier that was resolved.
    pub action_id: String,
    /// The updated action prompt block payload.
    pub block: ActionPromptBlock,
}

/// Kind of centered in-chat system event pill emitted on group channel changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum GroupEventKind {
    /// A member (or cross-Space Guest) was added to the group.
    MemberAdded,
    /// A member was removed from the group.
    MemberRemoved,
    /// A member's canonical turn-taking mode changed (`active`, `listen`, or `mention`).
    ModeChanged,
    /// The group's designated Lead changed.
    LeadChanged,
    /// A member's past-history sharing toggle changed.
    HistorySharingChanged,
    /// The group brief was updated or cleared.
    BriefUpdated,
}

/// Structured payload for a centered in-chat group system event pill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupEventBlock {
    /// Discriminator describing the group mutation.
    pub kind: GroupEventKind,
    /// Pre-formatted single-line display text for the centered pill.
    pub text: String,
    /// Affected agent id, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Affected agent display name, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    /// Whether the affected agent is a cross-Space Guest.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_guest: bool,
    /// New canonical mode, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::scopes::AgentMode>,
    /// Previous canonical mode, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_mode: Option<crate::scopes::AgentMode>,
    /// Updated Lead flag, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_lead: Option<bool>,
    /// Updated past-history sharing setting, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_past_messages: Option<bool>,
    /// New group brief version, when `kind` is `brief_updated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_version: Option<u32>,
    /// Author id of the change (e.g., `"owner"`), when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

open_enum! {
    /// Live state of a [`DecisionCardBlock`] hydrated from its linked ask record.
    pub enum DecisionCardState {
        /// Still waiting on the owner's decision.
        Open = "open",
        /// The owner answered the ask (see `answeredChoice`).
        Answered = "answered",
        /// The ask was withdrawn, superseded, or the thread moved on without a choice.
        Resolved = "resolved",
    }
}

/// Interactive decision, approval, or runner question card attached inline to a Thread message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DecisionCardBlock {
    /// Authoritative ask record id (`messages.id` == `thread_work.last_ask`) when ask-linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_id: Option<MessageId>,
    /// Legacy linked task id, when backed by an `issues` row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// Linked Thread room id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<RoomId>,
    /// Linked coding-runner session id, when raised by a runner question event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Short bold headline telling the owner what to decide or do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Full question text shown on the card.
    pub question: String,
    /// Short selectable option labels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// Rich option cards hydrated live from the linked ask record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<crate::choices::Choice>>,
    /// Per-option descriptions hydrated live from the linked ask record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
    /// One-line context explaining why this decision is asked now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Optional 2-4 concise context bullets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<Vec<String>>,
    /// Index of the recommended option, when one is advised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommend: Option<i32>,
    /// Exact plain-text draft for one-tap sending as the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// Destination chat id for `draft`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// Cost/shape of the ask (`approve`, `choose`, `do`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::tasks::AskKind>,
    /// Whether multiple options may be picked together.
    #[serde(default, skip_serializing_if = "is_false")]
    pub multi_select: bool,
    /// Calm urgency tier (`quiet`, `soon`, `now`). Left out by older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urgency: Option<crate::needs_you::UrgencyTier>,
    /// When the ask was first created, hydrated live from the ask record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<Timestamp>,
    /// When the ask was last re-checked without replacing the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<Timestamp>,
    /// Live state (`open`, `answered`, `resolved`), hydrated from the ask record on read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<DecisionCardState>,
    /// Option chosen by the owner once answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_choice: Option<String>,
    /// When the ask was answered or resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<Timestamp>,
}

/// A one-tap answer the assistant offers under its reply: a short chip that sends a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SuggestedReply {
    /// What the chip says, a few words.
    pub label: String,
    /// What tapping it sends, when not the label itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// A pinned message in a room, as the pinned bar and drawer show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PinnedMessage {
    /// The pinned message.
    pub id: MessageId,
    /// Whether the person wrote it.
    pub mine: bool,
    /// When it was said.
    pub at: Timestamp,
    /// When it was pinned.
    pub pinned_at: Timestamp,
    /// Its first 160 characters or so, on one line.
    pub text: String,
    /// Its first attached file (preferring a picture or video), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<ChatFile>,
}

/// `POST /api/messages/{id}/pin` and `DELETE /api/messages/{id}/pin`'s answer: the room's
/// pinned messages after the change, newest-pinned first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PinMessageReply {
    /// Always true when the change succeeded.
    pub ok: bool,
    /// The room whose pinned list changed.
    pub room: RoomId,
    /// Every pinned message in that room, newest-pinned first.
    #[serde(default)]
    pub pinned: Vec<PinnedMessage>,
}

/// `GET /api/history`'s answer: up to 60 messages (`PAGE_SIZE`), oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ChatPage {
    /// The messages, oldest first.
    pub chat: Vec<ChatMessage>,
}

impl ChatPage {
    /// Whether the page is full: there may be more messages beyond it.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.chat.len() >= PAGE_SIZE
    }
}

/// `GET /api/history`'s query: a page of a room's chat.
///
/// With neither bound it is the newest page. `before` gives the page before that message
/// (older ones, for "Show earlier"); `after` the newest page of what came after it (to catch
/// up). A full page after `after` can leave a gap behind it: `chat::join` handles that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema, utoipa::IntoParams), into_params(parameter_in = Query))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct HistoryQuery {
    /// The room; none: Main.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub room: Option<RoomId>,
    /// Only messages older than this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub before: Option<MessageId>,
    /// Only messages newer than this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub after: Option<MessageId>,
}

impl HistoryQuery {
    /// The newest page of a room.
    #[must_use]
    pub fn latest(room: RoomId) -> Self {
        Self {
            room: Some(room),
            before: None,
            after: None,
        }
    }

    /// The page before a message.
    #[must_use]
    pub fn before(room: RoomId, message: MessageId) -> Self {
        Self {
            room: Some(room),
            before: Some(message),
            after: None,
        }
    }

    /// The newest page of what came after a message.
    #[must_use]
    pub fn after(room: RoomId, message: MessageId) -> Self {
        Self {
            room: Some(room),
            before: None,
            after: Some(message),
        }
    }

    /// The query string, without the `?`: `room=2&before=40`.
    #[must_use]
    pub fn to_query(&self) -> String {
        [
            ("room", self.room.map(RoomId::get)),
            ("before", self.before.map(MessageId::get)),
            ("after", self.after.map(MessageId::get)),
        ]
        .into_iter()
        .filter_map(|(key, value)| value.map(|value| format!("{key}={value}")))
        .collect::<Vec<_>>()
        .join("&")
    }
}

/// A page of a room's chat joined into what a client holds of it, oldest first.
///
/// The page's copies win. What is held before the page stays only when nothing can be missing
/// between the two: they overlap, or the page isn't full (so it reaches back to what is held).
/// After a full page with a gap, the page stands alone. What is held after the page stays: the
/// server's chat only grows, so those came since.
///
/// ```
/// use opensecond_api::chat::{join, ChatMessage};
/// # use opensecond_api::ids::MessageId;
/// # fn message(id: i64) -> ChatMessage {
/// #     serde_json::from_value(serde_json::json!({
/// #         "id": id, "mine": false, "text": "", "time": "now", "at": "2026-11-24T10:00:00.000Z", "files": []
/// #     })).unwrap()
/// # }
/// let held = vec![message(1), message(2), message(3)];
/// let page = vec![message(3), message(4)];
/// let ids: Vec<i64> = join(&held, &page).iter().map(|m| m.id.get()).collect();
/// assert_eq!(ids, [1, 2, 3, 4]);
/// ```
#[must_use]
pub fn join(held: &[ChatMessage], page: &[ChatMessage]) -> Vec<ChatMessage> {
    let (Some(first), Some(last)) = (page.first().map(|m| m.id), page.last().map(|m| m.id)) else {
        return held.to_vec();
    };
    let touches = page.len() < PAGE_SIZE || held.iter().any(|m| m.id >= first);
    let before = held.iter().filter(|m| touches && m.id < first);
    let after = held.iter().filter(|m| m.id > last);
    before.chain(page).chain(after).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: i64) -> ChatMessage {
        ChatMessage {
            id: MessageId::new(id),
            mine: false,
            event: false,
            text: format!("message {id}"),
            time: "now".to_owned(),
            at: Timestamp::new("2026-11-24T10:00:00.000Z"),
            files: Vec::new(),
            reply: None,
            quotes: Vec::new(),
            refs: Vec::new(),
            trace: None,
            threads: Vec::new(),
            rollup: None,
            pinned: false,
            proposals: Vec::new(),
            author_agent_id: None,
            suggested_replies: Vec::new(),
            blocks: Vec::new(),
            recalled_from: Vec::new(),
            queued: false,
        }
    }

    fn ids(messages: &[ChatMessage]) -> Vec<i64> {
        messages.iter().map(|m| m.id.get()).collect()
    }

    fn messages(ids: impl IntoIterator<Item = i64>) -> Vec<ChatMessage> {
        ids.into_iter().map(message).collect()
    }

    #[test]
    fn an_empty_page_leaves_what_is_held() {
        assert_eq!(ids(&join(&messages([1, 2]), &[])), [1, 2]);
    }

    #[test]
    fn the_page_wins_where_they_overlap() {
        let held = messages([1, 2, 3]);
        let mut page = messages([2, 3, 4]);
        page[0].text = "edited".to_owned();
        let joined = join(&held, &page);
        assert_eq!(ids(&joined), [1, 2, 3, 4]);
        assert_eq!(joined[1].text, "edited");
    }

    #[test]
    fn a_short_page_reaches_back_to_what_is_held() {
        assert_eq!(
            ids(&join(&messages([1, 2]), &messages([5, 6]))),
            [1, 2, 5, 6]
        );
    }

    #[test]
    fn a_full_page_after_a_gap_stands_alone() {
        let page = messages(100..100 + 60);
        assert_eq!(ids(&join(&messages([1, 2]), &page)), ids(&page));
    }

    #[test]
    fn what_came_after_the_page_stays() {
        assert_eq!(
            ids(&join(&messages([5, 6, 9]), &messages([1, 2, 5]))),
            [1, 2, 5, 6, 9]
        );
    }

    #[test]
    fn html_files_by_kind_or_name() {
        let file = |name: &str, kind: &str| ChatFile {
            name: name.to_owned(),
            url: "/uploads/x".to_owned(),
            kind: FileKind::from(kind),
            path: None,
            width: None,
            height: None,
            thumbhash: None,
        };
        assert!(file("report.HTML", "file").is_html());
        assert!(file("notes.htm", "file").is_html());
        assert!(file("anything", "html").is_html());
        assert!(!file("photo.jpg", "image").is_html());
    }

    #[test]
    fn history_queries() {
        let room = RoomId::new(2);
        assert_eq!(HistoryQuery::latest(room).to_query(), "room=2");
        assert_eq!(
            HistoryQuery::before(room, MessageId::new(40)).to_query(),
            "room=2&before=40"
        );
        assert_eq!(
            HistoryQuery::after(room, MessageId::new(7)).to_query(),
            "room=2&after=7"
        );
        assert_eq!(HistoryQuery::default().to_query(), "");
    }

    #[test]
    fn page_fullness() {
        assert!(
            !ChatPage {
                chat: messages([1])
            }
            .is_full()
        );
        assert!(
            ChatPage {
                chat: messages(1..=60)
            }
            .is_full()
        );
    }

    #[test]
    fn quote_quoted_omits_false_and_preserves_true() {
        let plain = Quote {
            id: MessageId::new(1),
            mine: false,
            at: None,
            text: "preview".to_owned(),
            file: None,
            quoted: false,
            comment: None,
        };
        let plain_json = serde_json::to_value(&plain).unwrap();
        assert!(plain_json.get("quoted").is_none());
        let decoded_plain: Quote = serde_json::from_value(plain_json).unwrap();
        assert!(!decoded_plain.quoted);

        let excerpt = Quote {
            quoted: true,
            ..plain
        };
        let excerpt_json = serde_json::to_value(&excerpt).unwrap();
        assert_eq!(excerpt_json.get("quoted"), Some(&serde_json::json!(true)));
        let decoded_excerpt: Quote = serde_json::from_value(excerpt_json).unwrap();
        assert!(decoded_excerpt.quoted);
    }

    #[test]
    fn quote_comment_is_sent_only_when_present() {
        let bare = Quote {
            id: MessageId::new(4),
            mine: false,
            at: None,
            text: "an excerpt".to_owned(),
            file: None,
            quoted: true,
            comment: None,
        };
        let bare_json = serde_json::to_value(&bare).unwrap();
        assert!(bare_json.get("comment").is_none());

        let commented = Quote {
            comment: Some("expand on this".to_owned()),
            ..bare
        };
        let json = serde_json::to_value(&commented).unwrap();
        assert_eq!(json["comment"], "expand on this");
        assert_eq!(serde_json::from_value::<Quote>(json).unwrap(), commented);

        let old_client = serde_json::json!({
            "id": 4, "mine": false, "at": null, "text": "an excerpt", "file": null, "quoted": true
        });
        let decoded: Quote = serde_json::from_value(old_client).unwrap();
        assert_eq!(decoded.comment, None);
    }

    #[test]
    fn memory_attribution_omits_when_empty_and_round_trips() {
        let bare = message(10);
        let bare_json = serde_json::to_value(&bare).unwrap();
        assert!(bare_json.get("recalledFrom").is_none());

        let mut attributed = bare;
        attributed.recalled_from.push(MemoryAttribution {
            room_id: Some(RoomId::new(7)),
            label: "Launch thread".to_owned(),
            memory_id: Some("mem-42".to_owned()),
            snippet: Some("Ship on Friday.".to_owned()),
        });
        let json = serde_json::to_value(&attributed).unwrap();
        assert_eq!(json["recalledFrom"][0]["roomId"], 7);
        assert_eq!(json["recalledFrom"][0]["label"], "Launch thread");
        assert_eq!(json["recalledFrom"][0]["memoryId"], "mem-42");
        assert_eq!(json["recalledFrom"][0]["snippet"], "Ship on Friday.");
        assert_eq!(
            serde_json::from_value::<ChatMessage>(json).unwrap(),
            attributed
        );
    }

    #[test]
    fn inline_phase3a_message_blocks_round_trip() {
        let action_block = MessageBlock::ActionPrompt(Box::new(ActionPromptBlock {
            prompt: "Run the deploy check?".to_owned(),
            actions: vec![ActionPromptButton {
                id: "approve".to_owned(),
                label: "Run it".to_owned(),
                style: Some("primary".to_owned()),
                reply_text: Some("Go ahead and run it".to_owned()),
            }],
            resolved_action_id: None,
            resolved_label: None,
        }));
        let spawned_block = MessageBlock::SpawnedThread(Box::new(SpawnedThreadBlock {
            thread_id: RoomId::new(55),
            title: "Audit CI flakes".to_owned(),
            status: "running".to_owned(),
            agent_id: Some("ci-bot".to_owned()),
            agent_name: Some("CI Bot".to_owned()),
            summary: Some("Scanning recent runs".to_owned()),
        }));
        let hatched_block = MessageBlock::BotHatched(Box::new(BotHatchedBlock {
            agent_id: "release-bot".to_owned(),
            name: "Release".to_owned(),
            avatar: Some("rocket".to_owned()),
            accent: Some("#4f46e5".to_owned()),
            purpose: "Handles release notes and tags".to_owned(),
            dm_room_id: Some(RoomId::new(88)),
            suggested_connector: Some("github".to_owned()),
        }));

        for (block, expected_kind) in [
            (&action_block, "action_prompt"),
            (&spawned_block, "spawned_thread"),
            (&hatched_block, "bot_hatched"),
        ] {
            assert_eq!(block.kind(), expected_kind);
            let stored = block.payload_json().unwrap();
            let restored = MessageBlock::from_stored(expected_kind, &stored).unwrap();
            assert_eq!(&restored, block);
            let encoded = serde_json::to_value(block).unwrap();
            assert_eq!(encoded["kind"], expected_kind);
            assert_eq!(
                serde_json::from_value::<MessageBlock>(encoded).unwrap(),
                *block
            );
        }

        let resp = ResolveActionPromptResponse {
            message_id: MessageId::new(12),
            action_id: "approve".to_owned(),
            block: ActionPromptBlock {
                prompt: "Run the deploy check?".to_owned(),
                actions: Vec::new(),
                resolved_action_id: Some("approve".to_owned()),
                resolved_label: Some("Run it".to_owned()),
            },
        };
        let encoded = serde_json::to_value(&resp).unwrap();
        assert_eq!(encoded["messageId"], 12);
        assert_eq!(encoded["actionId"], "approve");
        assert_eq!(
            serde_json::from_value::<ResolveActionPromptResponse>(encoded).unwrap(),
            resp
        );
    }

    #[cfg(feature = "validate")]
    #[test]
    fn resolve_action_prompt_request_validates_bounds() {
        use garde::Validate as _;

        let empty = ResolveActionPromptRequest::default();
        assert!(empty.validate().is_ok());
        assert_eq!(
            serde_json::from_str::<ResolveActionPromptRequest>("{}").unwrap(),
            empty
        );

        let valid = ResolveActionPromptRequest {
            label: Some("Approve".to_owned()),
            note: Some("Looks good".to_owned()),
        };
        assert!(valid.validate().is_ok());

        let too_long_label = ResolveActionPromptRequest {
            label: Some("x".repeat(121)),
            note: None,
        };
        assert!(too_long_label.validate().is_err());

        let too_long_note = ResolveActionPromptRequest {
            label: None,
            note: Some("n".repeat(2_001)),
        };
        assert!(too_long_note.validate().is_err());
    }
}
