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

        match self {
            Self::FirstSteps(payload) => Envelope {
                kind: "first_steps",
                payload,
            }
            .serialize(serializer),
            Self::ConnectApps(payload) => Envelope {
                kind: "connect_apps",
                payload,
            }
            .serialize(serializer),
            Self::AgentsIntro(payload) => Envelope {
                kind: "agents_intro",
                payload,
            }
            .serialize(serializer),
            Self::MemoryIntro(payload) => Envelope {
                kind: "memory_intro",
                payload,
            }
            .serialize(serializer),
            Self::HostingChoices(payload) => Envelope {
                kind: "hosting_choices",
                payload,
            }
            .serialize(serializer),
            Self::PhonePairQr(payload) => Envelope {
                kind: "phone_pair_qr",
                payload,
            }
            .serialize(serializer),
            Self::HowTasksWork(payload) => Envelope {
                kind: "how_tasks_work",
                payload,
            }
            .serialize(serializer),
            Self::AccountPicker(payload) => Envelope {
                kind: "account_picker",
                payload,
            }
            .serialize(serializer),
            Self::Decision(payload) => Envelope {
                kind: "decision",
                payload,
            }
            .serialize(serializer),
            Self::DelegationGroup(payload) => Envelope {
                kind: "delegation_group",
                payload,
            }
            .serialize(serializer),
            Self::NeedsYouDigest(payload) => Envelope {
                kind: "needs_you_digest",
                payload,
            }
            .serialize(serializer),
            Self::GroupEvent(payload) => Envelope {
                kind: "group_event",
                payload,
            }
            .serialize(serializer),
            Self::IncidentReport(payload) => Envelope {
                kind: "incident_report",
                payload,
            }
            .serialize(serializer),
            Self::OpsReportReceipt(payload) => Envelope {
                kind: "ops_report_receipt",
                payload,
            }
            .serialize(serializer),
            Self::IssueCard(payload) => Envelope {
                kind: "issue_card",
                payload,
            }
            .serialize(serializer),
            Self::IssueList(payload) => Envelope {
                kind: "issue_list",
                payload,
            }
            .serialize(serializer),
            Self::IssueDuplicate(payload) => Envelope {
                kind: "issue_duplicate",
                payload,
            }
            .serialize(serializer),
            Self::Unknown { kind, payload } => Envelope { kind, payload }.serialize(serializer),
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
    }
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
}
